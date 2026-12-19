//! `ovv`: the OvishaViewer developer tool.
//!
//! * `ovv capture` grabs the screen (or a test pattern), encodes it to H.264, writes a raw
//!   `.h264` file and prints how long each stage took (sprint 1).
//! * `ovv host` shares this screen on the local network, and `ovv view` shows it on another
//!   computer, straight over QUIC with no server (sprint 2). `ovv discover` lists hosts.
//! * `ovv server` runs a tiny ID server; `ovv host --server` and `ovv view <ID> --server`
//!   then connect over the internet by 9-digit ID, still directly (sprint 4).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use ov_capture::{FrameSource, TestPattern};
use ov_codec::{EncoderSettings, H264Encoder};

mod by_id;
mod clock;
mod host;
mod remote_input;
mod view;

#[derive(Parser)]
#[command(name = "ovv", version, about = "OvishaViewer developer tool")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Capture, encode to H.264 and save to a file, with timing stats.
    Capture {
        /// What to capture.
        #[arg(long, value_enum, default_value_t = Source::Screen)]
        source: Source,
        /// How long to record, in seconds.
        #[arg(long, default_value_t = 5.0)]
        seconds: f32,
        /// Target frames per second.
        #[arg(long, default_value_t = 30)]
        fps: u32,
        /// Target bitrate in kbit/s.
        #[arg(long, default_value_t = 6000)]
        kbps: u32,
        /// Output file (raw H.264 Annex-B).
        #[arg(long, default_value = "capture.h264")]
        out: PathBuf,
        /// Test pattern width and height.
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
    },
    /// Share this screen with a viewer on the same network. No server needed.
    Host {
        /// What to share.
        #[arg(long, value_enum, default_value_t = Source::Screen)]
        source: Source,
        /// Name viewers see. Defaults to this computer's name.
        #[arg(long)]
        name: Option<String>,
        /// UDP port to listen on.
        #[arg(long, default_value_t = ov_net::DEFAULT_PORT)]
        port: u16,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = 6000)]
        kbps: u32,
        /// Do not announce on the local network (viewers must type the address).
        #[arg(long)]
        no_announce: bool,
        /// Exit after the first viewer leaves.
        #[arg(long)]
        once: bool,
        /// Use this password instead of a new random one.
        #[arg(long)]
        password: Option<String>,
        /// Let viewers watch but not control the mouse and keyboard.
        #[arg(long)]
        view_only: bool,
        /// Test pattern width and height.
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
        /// Also be reachable over the internet by ID through this ID server (host[:port]).
        #[arg(long)]
        server: Option<String>,
        /// Device key file (the ID comes from it). Defaults to the per-user config folder.
        #[arg(long)]
        key: Option<PathBuf>,
    },
    /// Show a host's screen: give its 9-digit ID (with --server), IP address, IP:port,
    /// or the name it announces on the local network.
    View {
        target: String,
        /// Name the host sees. Defaults to this computer's name.
        #[arg(long)]
        name: Option<String>,
        /// Leave after this many seconds and print a summary.
        #[arg(long)]
        seconds: Option<f32>,
        /// Decode without a window (benchmarks, CI).
        #[arg(long)]
        headless: bool,
        /// The password shown on the host (asked for if not given).
        #[arg(long)]
        password: Option<String>,
        /// Watch only; never send mouse or keyboard input.
        #[arg(long)]
        view_only: bool,
        /// ID server for connecting by ID (host[:port]).
        #[arg(long)]
        server: Option<String>,
    },
    /// Run an ID server, so hosts and viewers can find each other over the internet by ID.
    /// It keeps only each device's ID and public key, and its address while it is online.
    Server {
        #[arg(long, default_value_t = ov_net::rendezvous::DEFAULT_SERVER_PORT)]
        port: u16,
        /// File that keeps IDs and public keys across restarts.
        #[arg(long)]
        data: Option<PathBuf>,
    },
    /// List OvishaViewer hosts on this network.
    Discover {
        #[arg(long, default_value_t = 3.0)]
        seconds: f32,
    },
}

#[derive(Copy, Clone, ValueEnum)]
enum Source {
    /// The primary screen.
    Screen,
    /// A moving test image (no screen needed).
    Test,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Capture { source, seconds, fps, kbps, out, width, height } => {
            let mut src: Box<dyn FrameSource> = match source {
                Source::Screen => ov_capture::primary_screen().context("opening the screen")?,
                Source::Test => Box::new(TestPattern::new(width, height)),
            };
            capture(src.as_mut(), seconds, fps, kbps, &out)
        }
        Command::Host {
            source,
            name,
            port,
            fps,
            kbps,
            no_announce,
            once,
            password,
            view_only,
            width,
            height,
            server,
            key,
        } => {
            let src: Box<dyn FrameSource> = match source {
                Source::Screen => ov_capture::primary_screen().context("opening the screen")?,
                Source::Test => Box::new(TestPattern::new(width, height)),
            };
            let name = name.unwrap_or_else(device_name);
            let password = password.unwrap_or_else(ov_net::generate_password);
            host::run(
                src,
                host::HostArgs {
                    name,
                    port,
                    fps,
                    kbps,
                    announce: !no_announce,
                    once,
                    password,
                    control: !view_only,
                    server: server.as_deref().map(by_id::server_addr).transpose()?,
                    key: key.unwrap_or_else(ov_net::identity::default_key_path),
                },
            )
        }
        Command::View { target, name, seconds, headless, password, view_only, server } => {
            view::run(view::ViewArgs {
                target,
                name: name.unwrap_or_else(device_name),
                seconds,
                headless,
                password,
                view_only,
                server,
            })
        }
        Command::Server { port, data } => by_id::run_server(port, data),
        Command::Discover { seconds } => {
            let peers = ov_net::discover(Duration::from_secs_f32(seconds))?;
            if peers.is_empty() {
                println!("No OvishaViewer hosts found on this network.");
            }
            for p in peers {
                let addrs: Vec<String> = p.addrs.iter().map(ToString::to_string).collect();
                println!("{:<24} {}", p.name, addrs.join("  "));
            }
            Ok(())
        }
    }
}

/// This computer's name, from the usual environment variables.
fn device_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "OvishaViewer host".into())
}

fn capture(src: &mut dyn FrameSource, seconds: f32, fps: u32, kbps: u32, out: &PathBuf) -> Result<()> {
    println!("Source: {}", src.name());
    let first = src.next_frame().context("capturing the first frame")?;
    let settings = EncoderSettings { fps: fps as f32, bitrate_bps: kbps * 1000, ..Default::default() };
    let mut encoder = H264Encoder::new(first.width, first.height, settings)?;
    let mut file = BufWriter::new(File::create(out).with_context(|| format!("creating {}", out.display()))?);

    let frame_time = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
    let start = Instant::now();
    let mut capture_ms = Vec::new();
    let mut encode_ms = Vec::new();
    let mut bytes = 0usize;
    let mut next = Some(first);

    while start.elapsed().as_secs_f32() < seconds {
        let tick = Instant::now();
        let frame = match next.take() {
            Some(f) => f,
            None => src.next_frame()?,
        };
        capture_ms.push(ms(tick.elapsed()));

        let t = Instant::now();
        let packet = encoder.encode(&frame)?;
        encode_ms.push(ms(t.elapsed()));
        bytes += packet.len();
        file.write_all(&packet)?;

        if let Some(rest) = frame_time.checked_sub(tick.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    file.flush()?;

    let secs = start.elapsed().as_secs_f64();
    let frames = encode_ms.len();
    println!(
        "Wrote {} ({frames} frames, {:.1} fps, {:.0} kbit/s)",
        out.display(),
        frames as f64 / secs,
        bytes as f64 * 8.0 / secs / 1000.0
    );
    println!("Capture ms  median {:6.2}  p95 {:6.2}", pct(&mut capture_ms, 50), pct(&mut capture_ms, 95));
    println!("Encode  ms  median {:6.2}  p95 {:6.2}", pct(&mut encode_ms, 50), pct(&mut encode_ms, 95));
    Ok(())
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

use view::pct;

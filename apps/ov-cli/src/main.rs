//! `ovv`: the OvishaViewer developer tool for sprint 1.
//!
//! `ovv capture` grabs the screen (or a test pattern), encodes it to H.264 and writes
//! a raw `.h264` file you can play with VLC or `ffplay`, then prints how long each
//! stage took. These numbers are the baseline every later sprint must beat.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use ov_capture::{FrameSource, TestPattern};
use ov_codec::{EncoderSettings, H264Encoder};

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
    }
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

fn pct(v: &mut [f64], p: usize) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[(v.len() - 1) * p / 100]
}

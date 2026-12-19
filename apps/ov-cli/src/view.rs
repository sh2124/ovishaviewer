//! `ovv view`: connect to a host on the LAN and show its screen in a window.

use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use minifb::{ScaleMode, Window, WindowOptions};
use ov_codec::H264Decoder;
use ov_net::{Bytes, DEFAULT_PORT, Message};
use tokio::sync::mpsc;

use crate::clock::{self, ClockSync};
use crate::remote_input::InputCapture;

pub struct ViewArgs {
    pub target: String,
    pub name: String,
    /// Leave after this long (for tests and benchmarks).
    pub seconds: Option<f32>,
    /// Decode without opening a window.
    pub headless: bool,
    /// Password shown on the host. Asked for if missing.
    pub password: Option<String>,
    /// Never send mouse or keyboard input, even if the host allows it.
    pub view_only: bool,
    /// ID server, for a 9-digit ID target.
    pub server: Option<String>,
}

struct Incoming {
    captured_us: u64,
    keyframe: bool,
    data: Bytes,
    bytes: usize,
}

pub fn run(args: ViewArgs) -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let by_id = ov_net::parse_id(&args.target);
    let addr = if by_id.is_some() { None } else { Some(resolve(&args.target)?) };
    let server = match (by_id, &args.server) {
        (Some(_), Some(s)) => Some(crate::by_id::server_addr(s)?),
        (Some(_), None) => bail!("connecting by ID needs an ID server: add --server host:port"),
        _ => None,
    };
    let password = match args.password {
        Some(p) => p,
        None => ask_password()?,
    };
    let session = match (by_id, server, addr) {
        (Some(id), Some(server), _) => {
            rt.block_on(crate::by_id::connect(id, server, &args.name, &password))?
        }
        (_, _, Some(addr)) => {
            println!("Connecting to {addr} directly (no server)...");
            rt.block_on(ov_net::connect(addr, &args.name, &password))
                .with_context(|| format!("connecting to {addr}"))?
        }
        _ => unreachable!("either an ID with a server, or an address"),
    };
    let (host_name, width, height) = (session.peer_name.clone(), session.width, session.height);
    let control = session.control && !args.view_only && !args.headless;
    println!(
        "Connected to \"{host_name}\" ({width}x{height}), QUIC rtt {:.2} ms, password verified both ways",
        ms_f(session.rtt())
    );
    println!(
        "{}",
        if control {
            "You can use the host's mouse and keyboard in the window."
        } else if session.control {
            "View only (your choice)."
        } else {
            "View only: the host does not allow control."
        }
    );

    let ov_net::Session { mut writer, mut reader, conn, .. } = session;
    let sync = Arc::new(Mutex::new(ClockSync::default()));
    let (frame_tx, frame_rx) = std_mpsc::channel::<Incoming>();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();

    // Network reader: frames go to the window loop, pongs update the clock estimate.
    let reader_sync = sync.clone();
    let pong_tx = out_tx.clone();
    rt.spawn(async move {
        while let Ok(msg) = reader.recv().await {
            match msg {
                Message::Frame { captured_us, keyframe, data, .. } => {
                    let bytes = data.len();
                    if frame_tx.send(Incoming { captured_us, keyframe, data, bytes }).is_err() {
                        break;
                    }
                }
                Message::Pong { t_us, peer_us } => {
                    reader_sync.lock().expect("clock lock").add(t_us, peer_us, clock::now_us())
                }
                Message::Ping { t_us } => {
                    let _ = pong_tx.send(Message::Pong { t_us, peer_us: clock::now_us() });
                }
                _ => {}
            }
        }
    });
    // Network writer, plus a ping every 250 ms to keep the clock estimate fresh.
    rt.spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if writer.send(&m).await.is_err() {
                break;
            }
        }
    });
    let ping_tx = out_tx.clone();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tick.tick().await;
            if ping_tx.send(Message::Ping { t_us: clock::now_us() }).is_err() {
                break;
            }
        }
    });

    let mut window = if args.headless {
        None
    } else {
        let (w, h) = fit(width, height, 1440, 900);
        let opts =
            WindowOptions { resize: true, scale_mode: ScaleMode::AspectRatioStretch, ..Default::default() };
        let mut win = Window::new(&format!("OvishaViewer - {host_name}"), w, h, opts)
            .context("opening the viewer window")?;
        win.set_target_fps(0); // we pace on incoming frames instead
        Some(win)
    };

    let input_capture = InputCapture::default();
    if control && let Some(win) = window.as_mut() {
        input_capture.attach(win);
    }
    let mut input = input_capture;
    let mut decoder = H264Decoder::new()?;
    let mut pixels: Vec<u32> = Vec::new();
    let mut pic_size = (0usize, 0usize);
    let mut waiting_for_key = false;
    let mut stats = Stats::default();
    let mut total = Stats::default();
    let started = Instant::now();
    let mut last_report = Instant::now();

    loop {
        if args.seconds.is_some_and(|s| started.elapsed().as_secs_f32() >= s) {
            break;
        }
        if window.as_ref().is_some_and(|w| !w.is_open()) {
            break;
        }

        // Wait briefly for a frame, then take everything that is queued.
        let mut batch = Vec::new();
        match frame_rx.recv_timeout(Duration::from_millis(15)) {
            Ok(f) => batch.push(f),
            Err(std_mpsc::RecvTimeoutError::Timeout) => {}
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                println!("Host closed the session");
                break;
            }
        }
        batch.extend(frame_rx.try_iter());

        let mut newest: Option<u64> = None;
        for f in batch {
            stats.bytes += f.bytes;
            if waiting_for_key && !f.keyframe {
                continue;
            }
            waiting_for_key = false;
            let t = Instant::now();
            match decoder.decode(&f.data) {
                Ok(Some(pic)) => {
                    stats.decode_ms.push(ms_f(t.elapsed()));
                    to_0rgb(&pic.rgba, &mut pixels);
                    pic_size = (pic.width as usize, pic.height as usize);
                    newest = Some(f.captured_us);
                    stats.frames += 1;
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("Decode error ({e}); asking the host for a keyframe");
                    waiting_for_key = true;
                    let _ = out_tx.send(Message::KeyframeRequest);
                }
            }
        }

        if let Some(win) = window.as_mut() {
            if newest.is_some() {
                win.update_with_buffer(&pixels, pic_size.0, pic_size.1).context("drawing the frame")?;
            } else {
                win.update();
            }
            if control {
                for ev in input.poll(win, pic_size) {
                    let _ = out_tx.send(Message::Input(ev));
                }
            }
        }
        // Capture-to-screen time: host capture instant, mapped to our clock, until now.
        if let (Some(captured), Some(offset)) = (newest, sync.lock().expect("clock lock").offset_us()) {
            let on_our_clock = captured as i64 - offset;
            stats.latency_ms.push((clock::now_us() as i64 - on_our_clock) as f64 / 1000.0);
        }

        if last_report.elapsed() >= Duration::from_secs(1) {
            let secs = last_report.elapsed().as_secs_f64();
            let rtt = sync.lock().expect("clock lock").last_rtt_us as f64 / 1000.0;
            let line = stats.line(secs, rtt);
            println!("{line}");
            if let Some(win) = window.as_mut() {
                win.set_title(&format!(
                    "OvishaViewer - {host_name} - {} - {line}",
                    if control { "control" } else { "view only" }
                ));
            }
            total.absorb(&mut stats);
            last_report = Instant::now();
        }
    }
    total.absorb(&mut stats);
    for ev in input.release_all() {
        let _ = out_tx.send(Message::Input(ev));
    }
    std::thread::sleep(Duration::from_millis(50)); // let the release go out
    conn.close(0u32.into(), b"viewer closed");

    let secs = started.elapsed().as_secs_f64();
    println!("--- summary ({secs:.1} s) ---");
    println!(
        "Frames shown {}  ({:.1} fps, {:.2} Mbit/s)",
        total.frames,
        total.frames as f64 / secs,
        total.bytes as f64 * 8.0 / secs / 1e6
    );
    println!(
        "Capture to screen ms  median {:6.2}  p95 {:6.2}",
        pct(&mut total.latency_ms, 50),
        pct(&mut total.latency_ms, 95)
    );
    println!(
        "Decode ms             median {:6.2}  p95 {:6.2}",
        pct(&mut total.decode_ms, 50),
        pct(&mut total.decode_ms, 95)
    );
    Ok(())
}

#[derive(Default)]
struct Stats {
    frames: u64,
    bytes: usize,
    latency_ms: Vec<f64>,
    decode_ms: Vec<f64>,
}

impl Stats {
    fn line(&mut self, secs: f64, rtt_ms: f64) -> String {
        format!(
            "{:.0} fps | {:.0} ms latency | {:.1} Mbit/s | rtt {:.1} ms",
            self.frames as f64 / secs,
            pct(&mut self.latency_ms, 50),
            self.bytes as f64 * 8.0 / secs / 1e6,
            rtt_ms
        )
    }

    fn absorb(&mut self, other: &mut Stats) {
        self.frames += other.frames;
        self.bytes += other.bytes;
        self.latency_ms.append(&mut other.latency_ms);
        self.decode_ms.append(&mut other.decode_ms);
        *other = Stats::default();
    }
}

fn ask_password() -> Result<String> {
    use std::io::Write;
    print!("Password shown on the host: ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let p = line.trim().to_string();
    if p.is_empty() {
        bail!("no password given");
    }
    Ok(p)
}

/// `192.168.1.20`, `192.168.1.20:21118`, `[fe80::1]:21118`, or a host name seen on the LAN.
fn resolve(target: &str) -> Result<SocketAddr> {
    if let Ok(addr) = target.parse::<SocketAddr>() {
        return Ok(addr);
    }
    if let Ok(ip) = target.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, DEFAULT_PORT));
    }
    println!("Looking for \"{target}\" on the local network...");
    let peers = ov_net::discover(Duration::from_secs(3))?;
    let wanted = target.to_lowercase();
    let found = peers
        .iter()
        .find(|p| p.name.to_lowercase() == wanted)
        .or_else(|| peers.iter().find(|p| p.name.to_lowercase().contains(&wanted)));
    match found.and_then(|p| p.addrs.first()) {
        Some(addr) => Ok(*addr),
        None if peers.is_empty() => bail!("no OvishaViewer hosts found on this network"),
        None => bail!(
            "no host called \"{target}\". Found: {}",
            peers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
        ),
    }
}

fn to_0rgb(rgba: &[u8], out: &mut Vec<u32>) {
    out.clear();
    let (pixels, _) = rgba.as_chunks::<4>();
    out.extend(pixels.iter().map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]])));
}

/// Largest size with the same aspect ratio that fits in max_w × max_h.
fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (usize, usize) {
    let s = (max_w as f64 / w.max(1) as f64).min(max_h as f64 / h.max(1) as f64).min(1.0);
    ((w as f64 * s).round() as usize, (h as f64 * s).round() as usize)
}

fn ms_f(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

pub fn pct(v: &mut [f64], p: usize) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[(v.len() - 1) * p / 100]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse() {
        assert_eq!(resolve("10.0.0.5").unwrap(), "10.0.0.5:21118".parse().unwrap());
        assert_eq!(resolve("10.0.0.5:4000").unwrap(), "10.0.0.5:4000".parse().unwrap());
    }

    #[test]
    fn big_screens_are_shrunk_to_fit() {
        assert_eq!(fit(3840, 2160, 1440, 900), (1440, 810));
        assert_eq!(fit(800, 600, 1440, 900), (800, 600));
    }
}

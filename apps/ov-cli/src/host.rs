//! `ovv host`: share this screen with one viewer at a time over the LAN.

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ov_capture::FrameSource;
use ov_codec::{EncoderSettings, H264Encoder};
use ov_net::{Announcer, Host, Message, Session};
use tokio::sync::mpsc;

use crate::clock;

pub struct HostArgs {
    pub name: String,
    pub port: u16,
    pub fps: u32,
    pub kbps: u32,
    pub announce: bool,
    /// Stop after the first viewer leaves (used by tests).
    pub once: bool,
    /// One-time password viewers must know.
    pub password: String,
    /// Let the viewer use this computer's mouse and keyboard.
    pub control: bool,
    /// ID server to register with, to be reachable by ID over the internet.
    pub server: Option<std::net::SocketAddr>,
    /// Device key file.
    pub key: std::path::PathBuf,
}

pub fn run(mut src: Box<dyn FrameSource>, args: HostArgs) -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let _rt = rt.enter();

    let first = src.next_frame().context("capturing the first frame")?;
    let (width, height) = (first.width, first.height);
    let host =
        Arc::new(Host::bind(args.port).with_context(|| format!("listening on UDP port {}", args.port))?);
    let port = host.local_port()?;
    let _announcer = if args.announce {
        Some(Announcer::start(&args.name, port).context("announcing on the local network")?)
    } else {
        None
    };

    println!("Sharing {} as \"{}\"", src.name(), args.name);
    match lan_ip() {
        Some(ip) => println!("Waiting for a viewer on {ip}:{port} (UDP). No server involved."),
        None => println!("Waiting for a viewer on UDP port {port}. No server involved."),
    }
    if args.announce {
        println!("Viewers on this network can run:  ovv view \"{}\"", args.name);
    }
    println!();
    println!("    Password:  {}", args.password);
    println!();
    println!(
        "Only someone with this password can connect. {}",
        if args.control {
            "They can use your mouse and keyboard."
        } else {
            "View only: they cannot control anything."
        }
    );

    if let Some(server) = args.server {
        crate::by_id::spawn_presence(&rt, host.endpoint(), server, args.key.clone());
    }

    loop {
        let session = match rt.block_on(host.accept(&args.name, width, height, &args.password, args.control))
        {
            Ok(s) => s,
            Err(e) => {
                eprintln!("A viewer failed to connect: {e}");
                continue;
            }
        };
        println!(
            "Viewer \"{}\" connected from {}{}",
            session.peer_name,
            session.remote_address(),
            if session.control { " and can control this computer" } else { " (view only)" }
        );
        // While this viewer is connected, anyone else gets a clear "busy" instead of a timeout.
        let busy = rt.spawn({
            let host = host.clone();
            async move {
                loop {
                    if host.refuse_next("another viewer is already connected").await.is_err() {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }
            }
        });
        let (back, result) = rt.block_on(serve(session, src, args.fps, args.kbps));
        busy.abort();
        src = back;
        match result {
            Ok(frames) => println!("Viewer left after {frames} frames"),
            Err(e) => println!("Viewer left: {e:#}"),
        }
        if args.once {
            return Ok(());
        }
    }
}

/// Streams to one viewer until it leaves. Gives the frame source back for the next viewer.
async fn serve(
    session: Session,
    mut src: Box<dyn FrameSource>,
    fps: u32,
    kbps: u32,
) -> (Box<dyn FrameSource>, Result<u64>) {
    let Session { mut writer, mut reader, control, .. } = session;
    // Input is performed on its own thread: the platform input APIs are blocking and some
    // are not Send. Dropping the sender ends the thread, which releases held keys.
    let input_tx = if control { start_injector() } else { None };
    // Two frames of queue at most: when the network is slower than the encoder, capture
    // waits, so the viewer always gets a recent picture instead of a growing backlog.
    let (frame_tx, mut frame_rx) = mpsc::channel::<Message>(2);
    let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<Message>();
    let need_key = Arc::new(AtomicBool::new(false));

    let key = need_key.clone();
    let encoder = tokio::task::spawn_blocking(move || {
        let r = encode_loop(src.as_mut(), fps, kbps, &frame_tx, &key);
        (src, r)
    });

    let key = need_key.clone();
    let read = tokio::spawn(async move {
        while let Ok(msg) = reader.recv().await {
            match msg {
                Message::Ping { t_us } => {
                    let _ = ctl_tx.send(Message::Pong { t_us, peer_us: clock::now_us() });
                }
                Message::KeyframeRequest => key.store(true, Ordering::Relaxed),
                // Input from a view-only session is ignored, not just hidden in the viewer.
                Message::Input(ev) => {
                    if let Some(tx) = &input_tx {
                        let _ = tx.send(ev);
                    }
                }
                _ => {}
            }
        }
    });

    let mut sent = 0u64;
    loop {
        tokio::select! {
            biased;
            ctl = ctl_rx.recv() => match ctl {
                Some(m) => if writer.send(&m).await.is_err() { break },
                None => break, // the viewer's side of the stream ended
            },
            frame = frame_rx.recv() => match frame {
                Some(m) => {
                    if writer.send(&m).await.is_err() { break }
                    sent += 1;
                }
                None => break, // the encoder stopped
            },
        }
    }
    drop(frame_rx); // unblocks and stops the encoder thread
    read.abort();
    match encoder.await {
        Ok((src, Ok(()))) => (src, Ok(sent)),
        Ok((src, Err(e))) => (src, Err(e)),
        Err(e) => panic!("encoder thread panicked: {e}"),
    }
}

fn encode_loop(
    src: &mut dyn FrameSource,
    fps: u32,
    kbps: u32,
    tx: &mpsc::Sender<Message>,
    need_key: &AtomicBool,
) -> Result<()> {
    let settings = EncoderSettings { fps: fps as f32, bitrate_bps: kbps * 1000, ..Default::default() };
    let frame_time = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
    let mut encoder: Option<(u32, u32, H264Encoder)> = None;
    let mut seq = 0u64;

    loop {
        let tick = Instant::now();
        let frame = src.next_frame()?;
        // A new encoder for a new size (screen resolution changed); it starts with a keyframe.
        if !matches!(&encoder, Some((w, h, _)) if *w == frame.width && *h == frame.height) {
            encoder =
                Some((frame.width, frame.height, H264Encoder::new(frame.width, frame.height, settings)?));
        }
        let enc = &mut encoder.as_mut().expect("just set").2;
        if need_key.swap(false, Ordering::Relaxed) {
            enc.force_keyframe();
        }
        let data = enc.encode(&frame)?;
        if !data.is_empty() {
            let msg = Message::Frame {
                seq,
                captured_us: clock::us_at(frame.captured_at),
                keyframe: has_idr(&data),
                data: data.into(),
            };
            if tx.blocking_send(msg).is_err() {
                return Ok(()); // viewer gone
            }
            seq += 1;
        }
        if let Some(rest) = frame_time.checked_sub(tick.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

fn start_injector() -> Option<std::sync::mpsc::Sender<ov_net::InputEvent>> {
    let (tx, rx) = std::sync::mpsc::channel::<ov_net::InputEvent>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut injector = match ov_input::Injector::new() {
            Ok(i) => {
                let _ = ready_tx.send(Ok(i.display()));
                i
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e.to_string()));
                return;
            }
        };
        let mut warned = false;
        for ev in rx {
            if let Err(e) = injector.apply(ev)
                && !warned
            {
                eprintln!("Remote input failed: {e}");
                warned = true;
            }
        }
        injector.release_all();
    });
    match ready_rx.recv() {
        Ok(Ok((w, h))) => {
            println!("Remote control ready on a {w}x{h} display");
            Some(tx)
        }
        Ok(Err(e)) => {
            eprintln!("{e}. Continuing view only.");
            None
        }
        Err(_) => None,
    }
}

/// True if the Annex-B packet holds an IDR slice (NAL type 5).
fn has_idr(data: &[u8]) -> bool {
    data.windows(4).any(|w| w[0] == 0 && w[1] == 0 && w[2] == 1 && w[3] & 0x1f == 5)
}

/// The address other machines on the LAN would use to reach us. Connecting a UDP socket
/// only picks a route; no packet is sent.
fn lan_ip() -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect(("192.0.2.1", 9)).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

#[cfg(test)]
mod tests {
    use super::has_idr;

    #[test]
    fn finds_idr_slices() {
        assert!(has_idr(&[0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x65, 9]));
        assert!(!has_idr(&[0, 0, 0, 1, 0x41, 1, 2, 3]));
    }
}

# OvishaViewer

**Fast, peer-to-peer, open-source remote desktop app built in Rust. No account needed.**

Share a 9-digit ID and a one-time password, and someone can help you on your computer in seconds.
Your screen, keyboard and files go straight between the two computers, end-to-end encrypted.
On the same Wi-Fi or office network it works with no server and no internet at all.

> Status: **early development (sprint 2 of 10).** You can watch another computer's screen live on the same network. Not ready for everyday use yet.

![Sprint 2: one computer showing another computer's screen live over the LAN, no server](docs/screenshots/sprint2-how-it-works.png)

## Why OvishaViewer

- **Fast and smooth:** Rust end to end, GPU capture and encoding, direct peer-to-peer links. Target: under 50 ms and 60 fps on a normal connection.
- **Peer to peer:** a tiny, self-hostable ID server only introduces the two computers. It stores just the device ID, public key and current address while online.
- **Safe by design:** privacy masks for WhatsApp and bank apps, Scam Shield, a panic key, time-limited access and a session receipt after every session.
- **For everyone:** English, मराठी and हिंदी from day one.

## What works today (sprint 2)

| Part | Status |
| --- | --- |
| Screen capture on Windows (Windows Graphics Capture) | Done, needs testing on real PCs |
| Screen capture on Linux and macOS (xcap) | Done |
| H.264 software encoding and decoding (OpenH264) | Done, with round-trip tests |
| Live view over the LAN: QUIC link, no server | Done (sprint 2) |
| Find computers by name on the LAN (mDNS) | Done (sprint 2) |
| Live latency and fps readout | Done (sprint 2) |
| Encryption with device keys, password, remote control, the app UI | Coming in sprints 3 to 8 |

> The sprint 2 link uses QUIC's TLS with a self-signed certificate and does not check who is on
> the other end yet. Use it only on a network you trust. Sprint 3 adds device keys and the password.

## Try it

On the computer to share (the host):

```sh
cargo run --release -p ov-cli -- host                    # shares the screen as this computer's name
cargo run --release -p ov-cli -- host --name "Office PC" # or choose the name
```

On the other computer on the same network (the viewer):

```sh
cargo run --release -p ov-cli -- discover               # lists hosts nearby
cargo run --release -p ov-cli -- view "Office PC"       # by name...
cargo run --release -p ov-cli -- view 192.168.1.20      # ...or by IP address
```

The window title shows fps, capture-to-screen latency, bitrate and round-trip time. Allow UDP port
21118 through the host's firewall. `--source test` shares a moving test image instead of the screen,
and `view --headless --seconds 10` prints a benchmark summary without opening a window.

Sprint 1's recorder still works: `ovv capture --seconds 5` writes `capture.h264` and prints capture
and encode times.

### Measured (one 4-core test machine, host and viewer on loopback, software H.264)

| Screen | Target | Got | Capture to screen (median / p95) |
| --- | --- | --- | --- |
| Real 1280×800 screen | 60 fps | 59 fps | 16 ms |
| 1280×720 test image | 60 fps | 59 fps | 11 / 13 ms |
| 1920×1080 test image | 60 fps | 42 fps | 25 / 31 ms |

1080p at 60 fps needs the hardware encoder (NVENC, Quick Sync, AMF), which is next on the list.

## Layout

```text
crates/ov-capture   screen capture: one FrameSource trait, a backend per OS, plus a test pattern
crates/ov-codec     H.264 encoder and decoder
crates/ov-net       QUIC link, message protocol, LAN discovery (mDNS)
apps/ov-cli         `ovv`, the developer tool: capture, host, view, discover
```

More crates (crypto, input, session, files) and the desktop app arrive sprint by sprint.

## Building

Rust 1.85 or newer. On Linux, install the capture libraries first:

```sh
sudo apt install libpipewire-0.3-dev libgbm-dev libdbus-1-dev libxcb1-dev libxrandr-dev libegl-dev libwayland-dev clang
```

## Licence

MIT © Ovisha Technologies. All code here is written for OvishaViewer; nothing is copied from other remote desktop projects.

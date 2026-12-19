# OvishaViewer

**Fast, peer-to-peer, open-source remote desktop app built in Rust. No account needed.**

Share a 9-digit ID and a one-time password, and someone can help you on your computer in seconds.
Your screen, keyboard and files go straight between the two computers, end-to-end encrypted.
On the same Wi-Fi or office network it works with no server and no internet at all.

> Status: **early development (sprint 1 of 10).** Not ready for everyday use yet.

![Sprint 1: OvishaViewer capturing and encoding a screen](docs/screenshots/sprint1-how-it-works.png)

## Why OvishaViewer

- **Fast and smooth:** Rust end to end, GPU capture and encoding, direct peer-to-peer links. Target: under 50 ms and 60 fps on a normal connection.
- **Peer to peer:** a tiny, self-hostable ID server only introduces the two computers. It stores just the device ID, public key and current address while online.
- **Safe by design:** privacy masks for WhatsApp and bank apps, Scam Shield, a panic key, time-limited access and a session receipt after every session.
- **For everyone:** English, मराठी and हिंदी from day one.

## What works today (sprint 1)

| Part | Status |
| --- | --- |
| Screen capture on Windows (Windows Graphics Capture) | Done, needs testing on real PCs |
| Screen capture on Linux and macOS (xcap) | Done |
| H.264 software encoding and decoding (OpenH264) | Done, with round-trip tests |
| `ovv` command line tool: capture, encode, save, measure | Done |
| Connecting two computers, remote control, the app UI | Coming in sprints 2 to 8 |

## Try it

```sh
cargo run --release -p ov-cli -- capture --seconds 5 --fps 30   # your screen -> capture.h264
cargo run --release -p ov-cli -- capture --source test           # a moving test image
```

Play `capture.h264` with VLC or `ffplay`. The tool prints the median and 95th-percentile capture and encode times.

## Layout

```text
crates/ov-capture   screen capture: one FrameSource trait, a backend per OS, plus a test pattern
crates/ov-codec     H.264 encoder and decoder
apps/ov-cli         `ovv`, the developer tool
```

More crates (network, crypto, input, session, files) and the desktop app arrive sprint by sprint.

## Building

Rust 1.85 or newer. On Linux, install the capture libraries first:

```sh
sudo apt install libpipewire-0.3-dev libgbm-dev libdbus-1-dev libxcb1-dev libxrandr-dev libegl-dev libwayland-dev clang
```

## Licence

MIT © Ovisha Technologies. All code here is written for OvishaViewer; nothing is copied from other remote desktop projects.

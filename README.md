# OvishaViewer

![OvishaViewer: remote help that feels local](docs/promo/hero.png)

**Fast, peer-to-peer, open-source remote desktop app built in Rust. No account needed.**

Share a 9-digit ID and a one-time password, and someone can help you on your computer in seconds.
Your screen, keyboard and files go straight between the two computers, end-to-end encrypted.
On the same Wi-Fi or office network it works with no server and no internet at all.

> Status: **early development (sprint 4 of 10).** You can see and control another computer (mouse and keyboard), protected by a one-time password: on the same network with no server, or over the internet by 9-digit ID through a tiny ID server you run yourself. It's a command line tool for now; the app with buttons comes later. See [what's done and what's missing](docs/STATUS.md).


## Performance

![How fast is it: measured latency and frame rate](docs/promo/performance.png)

| Screen | Target | Frame rate | Capture to screen, typical | 95th percentile |
| --- | --- | --- | --- | --- |
| Real 1280×800 desktop | 60 fps | 59 fps | 16 ms | n/a (single run) |
| 1280×720 test image | 30 fps | 29.8 fps (99%) | 15 ms | 19 ms |
| 1280×720 test image | 60 fps | 58.4 fps (97%) | 13 ms | 18 ms |
| 1920×1080 test image | 30 fps | 28.8 fps (96%) | 30 ms | 39 ms |
| 1920×1080 test image | 60 fps | 32.6 fps (54%) | 29 ms | 40 ms |

How we measure: the sprint 2 build, median of 3 runs of 10 seconds each, on a 4-core cloud machine
with host and viewer on the same machine, software H.264, and a moving test image. The viewer syncs
its clock with the host by ping, then times each frame from capture on the host to drawing on screen.
A real network adds its own delay on top. Anyone can repeat it:

```sh
ovv host --source test --fps 60 --no-announce --once &
ovv view 127.0.0.1 --headless --seconds 10
```

Other numbers: colour conversion went from 31 ms to 1.3 ms per 1080p frame in sprint 2. An ordinary
desktop uses 0.1 to 0.2 Mbit/s (more when video plays). 1080p at 60 fps needs the GPU encoder, which
is the next performance step.

## What you can do with it

Seeing and controlling a computer works today, on the same network or over the internet by ID. The other screens are the
planned app, shown as design previews while it is being built.

| | |
| --- | --- |
| ![Works on the office Wi-Fi with no internet](docs/promo/usecase-lan.png) **Working today:** no server, no internet | ![Help your parents from anywhere](docs/promo/usecase-family.png) **Family:** help your parents |
| ![Fix the shop PC in minutes](docs/promo/usecase-support.png) **IT support:** fix a PC in minutes | ![Send files both ways](docs/promo/usecase-files.png) **Files:** both ways, any size |
| ![Look after every PC](docs/promo/usecase-office.png) **Office and classroom:** saved PCs, unattended access | ![Safe even when a stranger calls](docs/promo/usecase-privacy.png) **Privacy and safety:** Scam Shield, panic key |

### Over the internet by ID, tested across two home routers

![Sprint 4: connecting by 9-digit ID across two home routers, then typing, clicking and drawing on the other computer](docs/screenshots/sprint4-connect-by-id.png)

<details><summary>Sprint 3: remote control on the same network</summary>

![Sprint 3: typing, clicking and drawing on another computer through OvishaViewer](docs/screenshots/sprint3-remote-control.png)

</details>

<details><summary>How sprint 2 (live view, no server) works</summary>

![Sprint 2: one computer showing another computer's screen live over the LAN, no server](docs/screenshots/sprint2-how-it-works.png)

</details>

## Why OvishaViewer

- **Fast and smooth:** Rust end to end, GPU capture and encoding, direct peer-to-peer links. Target: under 50 ms and 60 fps on a normal connection.
- **Peer to peer:** a tiny, self-hostable ID server only introduces the two computers. It stores just the device ID, public key and current address while online.
- **Safe by design:** privacy masks for WhatsApp and bank apps, Scam Shield, a panic key, time-limited access and a session receipt after every session.
- **For everyone:** English, मराठी and हिंदी from day one.

## What works today (sprint 4)

| Part | Status |
| --- | --- |
| Screen capture on Windows (Windows Graphics Capture) | Done, needs testing on real PCs |
| Screen capture on Linux and macOS (xcap) | Done |
| H.264 software encoding and decoding (OpenH264) | Done, with round-trip tests |
| Live view over the LAN: QUIC link, no server | Done (sprint 2) |
| Find computers by name on the LAN (mDNS) | Done (sprint 2) |
| Live latency and fps readout | Done (sprint 2) |
| Remote mouse and keyboard (Windows, macOS, Linux X11) | Done (sprint 3) |
| One-time password, checked both ways, never sent over the network | Done (sprint 3) |
| View-only mode, busy and wrong-password refusals | Done (sprint 3) |
| Connect over the internet by 9-digit ID, through home routers (hole punching) | Done (sprint 4) |
| Self-hostable ID server that stores only ID, public key and current address | Done (sprint 4) |
| Relay for strict routers, file transfer, clipboard, the app UI | Coming next, see [STATUS](docs/STATUS.md) |

> **How the password protects you.** The host shows a one-time password. Both computers prove they
> know it with an HMAC tied to their own encrypted QUIC session, so the password itself never crosses
> the network, and someone in the middle can neither pass the check nor learn the password. Wrong
> guesses are answered more and more slowly.

## Try it

Download `ovv` for your system from [Releases](https://github.com/sh2124/ovishaviewer/releases), or build it (see below).

On the computer to be controlled (the host):

```sh
ovv host                    # shares the screen and prints a password like k7m-2qx-9fd
ovv host --name "Office PC" # choose the name others see
ovv host --view-only        # they can watch but not control
```

On the other computer on the same network (the viewer):

```sh
ovv discover               # lists hosts nearby
ovv view "Office PC"       # by name, then type the password...
ovv view 192.168.1.20      # ...or by IP address
```

Over the internet, by ID. Someone runs the ID server once, on any machine with a public IP
(a small cloud VM is plenty) and UDP port 21116 open:

```sh
ovv server --data ids.txt   # keeps only IDs and public keys; addresses only while online
```

Then:

```sh
ovv host --server id.example.com        # also prints "Your ID: 482 913 057"
ovv view 482913057 --server id.example.com
```

The ID comes from a key made once on each computer, so it stays the same. The server only
introduces the two computers: the screen, mouse, keyboard and password go directly between them.
This gets through most home and mobile routers without port forwarding. Some strict office and
mobile networks change ports for every connection; those need the relay, which is not built yet.

Move the mouse, click, scroll and type in the window to control the host. The window title shows
fps, capture-to-screen latency, bitrate and round-trip time. Allow UDP port 21118 through the host's
firewall (Windows asks the first time). On macOS, give the terminal **Screen Recording** and
**Accessibility** permission on the host. On Linux, control works in X11 sessions; Wayland sessions
only pass input to X11 apps for now. `--source test` shares a moving test image instead of the screen,
and `view --headless --seconds 10` prints a benchmark summary without opening a window.

Sprint 1's recorder still works: `ovv capture --seconds 5` writes `capture.h264` and prints capture
and encode times.

See [Performance](#performance) for measured speed.

## Layout

```text
crates/ov-capture   screen capture: one FrameSource trait, a backend per OS, plus a test pattern
crates/ov-codec     H.264 encoder and decoder
crates/ov-net       QUIC link, message protocol, password proof, LAN discovery (mDNS),
                    device ID keys, ID server and hole punching (rendezvous)
crates/ov-input     performs the viewer's mouse and keyboard on the host
apps/ov-cli         `ovv`, the developer tool: capture, host, view, discover, server
```

More crates (session, files, relay) and the desktop app arrive sprint by sprint.

## Building

Rust 1.85 or newer. On Linux, install the capture libraries first:

```sh
sudo apt install libpipewire-0.3-dev libgbm-dev libdbus-1-dev libxcb1-dev libxrandr-dev libegl-dev libwayland-dev clang
```

## Licence

MIT © Ovisha Technologies. All code here is written for OvishaViewer; nothing is copied from other remote desktop projects.

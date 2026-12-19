# OvishaViewer: what's done and what's missing

Updated 19 Dec 2026, after sprint 4. ✅ done and tested, 🟡 done but needs testing on real hardware, ⬜ not started.

## Core remote desktop

| Feature | State | Notes |
| --- | --- | --- |
| See the other screen live | ✅ | 59–60 fps, 12–16 ms capture to screen at 1280×800 in our tests |
| Control mouse: move, click, drag, scroll | ✅ | Tested between two separate virtual computers |
| Control keyboard: letters, Shift, Ctrl shortcuts, arrows, F-keys | ✅ | Tested: typing, `Ctrl+A`, Backspace, symbols |
| One-time password, mutual proof, never sent | ✅ | HMAC over a TLS exporter; wrong guesses slowed down |
| View-only mode | ✅ | Host-side setting, enforced on the host |
| One viewer at a time, others told "busy" | ✅ | |
| Windows capture and control | 🟡 | Builds and passes CI on Windows; needs a real two-PC test |
| macOS capture and control | 🟡 | Builds and passes CI on macOS; needs Screen Recording + Accessibility permission |
| Linux capture and control | ✅ X11, 🟡 Wayland | Wayland: input only reaches X11 apps for now |
| Very quick clicks (trackpad taps under ~15 ms) | 🟡 | Mouse buttons are polled each frame; normal clicks work. Keys use events, so no lost keys |
| Multiple monitors | ⬜ | Primary screen only |
| 1080p at 60 fps | ⬜ | Needs the GPU encoder (NVENC, Quick Sync, AMF); software reaches about 33 fps |

## Connecting

| Feature | State | Notes |
| --- | --- | --- |
| Same network, by name (mDNS) or IP | ✅ | No server, no internet |
| Over the internet: 9-digit ID, ID server | ✅ | `ovv server`; stores only ID, public key, and address while online. ID taken from a per-computer Ed25519 key; registrations are signed |
| Through home routers (NAT hole punching) | ✅ | Tested across two simulated home routers; needs a test on real ISPs |
| Strict routers that change port per connection (symmetric NAT) | ⬜ | Fails today with a clear message; needs the relay |
| Relay fallback | ⬜ | Next. Encrypted end to end, so the relay can't see the screen |
| Viewer and host behind the same router, connecting by ID | 🟡 | Depends on the router (hairpinning). Use the LAN name or IP instead |
| A public ID server run by Ovisha | ⬜ | Anyone can run `ovv server` today |
| Saved devices with long-term keys (no password every time) | ⬜ | |
| Ask the person at the host to allow each connection | ⬜ | Part of the app UI |

## Session features

| Feature | State |
| --- | --- |
| Clipboard sync | ⬜ |
| File transfer | ⬜ |
| Chat | ⬜ |
| Audio | ⬜ |
| Privacy masks, Scam Shield, panic key, session receipt | ⬜ |
| Desktop app UI (Tauri, Apple-inspired design) | ⬜ |
| Signed installers (Windows, macOS notarised, Linux packages) | ⬜ |

## How it was tested

- **Two separate computers:** two Linux network namespaces with their own IP addresses (192.168.50.10 and .20)
  and their own screens, joined by a virtual Ethernet link. The viewer found the host by name with mDNS, then
  typed text (with Shift and symbols), clicked a button 5 times, drew a curve with a drag, and used Ctrl+A and
  Backspace. Everything arrived on the host. View-only, wrong password and a second viewer were refused.
- **Two homes over the internet (sprint 4):** six network namespaces: an ID server on a "public" address,
  two routers doing NAT (Linux MASQUERADE, inbound connections dropped, like a home router) and one computer
  behind each. Connecting straight to the host's router address timed out, as it should. By ID, 3 of 3
  connections went through both routers, and typing, clicks and a drawn curve all reached the host at
  30 fps and 14 ms. With the host's router switched to a new port per connection (symmetric NAT), the
  connection fails, which is what the relay will fix.
- **Windows, macOS and Linux:** on every change, GitHub runs the unit tests plus a host-to-viewer session over
  loopback on all three systems (password check, stream, busy, wrong password), plus connecting by ID
  through an ID server.
- **Not yet:** two physical PCs, or across Windows and Mac. The test builds in Releases are for that.

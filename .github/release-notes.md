## OvishaViewer developer preview

`ovv` is the OvishaViewer command line tool. On the same Wi-Fi or office network, one computer can show another computer's screen live, with no server and no internet.

| Download | For |
| --- | --- |
| `windows-x64.zip` | Windows 10 and 11, 64-bit |
| `macos-apple-silicon.tar.gz` | Macs with M1, M2, M3 or M4 |
| `macos-intel.tar.gz` | Older Intel Macs |
| `linux-x64.tar.gz` | 64-bit Linux (Ubuntu 24.04, Debian 13, Fedora 40 or newer) |

### Try it
On the computer to share: `ovv host`. On the other computer: `ovv discover`, then `ovv view "<name>"` or `ovv view <ip address>`. Allow UDP port 21118 in the host's firewall.

### Please note
- **Developer preview, not the finished app.** No password or device check yet: use it only on a network you trust. That comes in sprint 3.
- **macOS:** the files are not signed yet. Right-click `ovv` and choose Open the first time, or run `xattr -d com.apple.quarantine ovv`. macOS asks for Screen Recording permission for the terminal.
- **Linux:** needs PipeWire and X11 or Wayland libraries, which desktop distributions already have.
- **Windows:** SmartScreen may warn because the file is not signed yet. Choose More info, then Run anyway.

Measured speed and use cases: see the [README](https://github.com/sh2124/ovishaviewer#performance).

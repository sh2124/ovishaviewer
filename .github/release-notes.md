## OvishaViewer developer preview

`ovv` is the OvishaViewer command line tool. On the same Wi-Fi or office network, you can see and control another computer (mouse and keyboard), protected by a one-time password. No server and no internet needed on the same network; over the internet, connect by 9-digit ID through an ID server you run with `ovv server`.

| Download | For |
| --- | --- |
| `windows-x64.zip` | Windows 10 and 11, 64-bit |
| `macos-apple-silicon.tar.gz` | Macs with M1, M2, M3 or M4 |
| `macos-intel.tar.gz` | Older Intel Macs |
| `linux-x64.tar.gz` | 64-bit Linux (Ubuntu 24.04, Debian 13, Fedora 40 or newer) |

### Try it
On the computer to control: `ovv host` (it prints a password). On the other computer: `ovv discover`, then `ovv view "<name>"` or `ovv view <ip address>`, and type the password. Allow UDP port 21118 in the host's firewall. `ovv host --view-only` lets people watch without control.

Over the internet: run `ovv server` on a machine with a public IP (UDP port 21116 open). Then `ovv host --server <that address>` prints your ID, and the other side runs `ovv view <ID> --server <that address>`.

### Please note
- **Developer preview, not the finished app.** Command line only, same network only for now. See [what's done and missing](https://github.com/sh2124/ovishaviewer/blob/main/docs/STATUS.md).
- **macOS:** the files are not signed yet. Right-click `ovv` and choose Open the first time, or run `xattr -d com.apple.quarantine ovv`. On the host, allow the terminal Screen Recording and Accessibility (for control) in System Settings > Privacy & Security.
- **Linux:** needs PipeWire and X11 or Wayland libraries, which desktop distributions already have. Control works in X11 sessions; on Wayland only X11 apps receive input for now.
- **Windows:** SmartScreen may warn because the file is not signed yet. Choose More info, then Run anyway.

Measured speed and use cases: see the [README](https://github.com/sh2124/ovishaviewer#performance).

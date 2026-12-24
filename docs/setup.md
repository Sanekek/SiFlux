# Setup

Editing, wiring and the Circuit tab need no tools. Building, simulating and
the code helper need the pinned downloads below. Nothing downloads without your click or
command, and every input is checked against a SHA-256 pin.

**Tools → Compiler setup** lists what is installed, and installs or removes it. It
also opens by itself when a build needs something that is missing.

## Build SiFlux

Rust 1.89 or newer (tested with 1.99.1).

```sh
cargo run --release        # builds and starts target/release/siflux
```

On Windows use the MSVC toolchain that `rustup` offers. It needs the Visual Studio
build tools with "Desktop development with C++".

## AVR tools

The AVR simulator is part of SiFlux. Only the Arduino compiler needs setup. Open
**Tools → Compiler setup** and choose **Install compiler**. This downloads up to
91 MB from Arduino and needs about 350 MB of space. Everything below needs it too.

For a computer without internet choose **Local files**. **Copy download list**
gives you the addresses and checksums. Put the files in one folder and select it.
This works for every entry of the list.

| System | Needs |
| --- | --- |
| Linux x86-64 | util-linux and unprivileged namespaces. `unshare -Urnpf --kill-child=KILL /usr/bin/true` must succeed |
| Windows x86-64 | A tool folder with only letters of the Windows language, and for ESP8266 a path of at most 52 characters. Set `SIFLUX_TOOLS` if your user name has others or is long |
| macOS on Apple silicon | Rosetta: `softwareupdate --install-rosetta` |

The compiler goes to a private folder of its own, never into an Arduino IDE:

| System | Default without `SIFLUX_TOOLS` |
| --- | --- |
| Linux | `${XDG_DATA_HOME:-~/.local/share}/SiFlux/Uno` |
| Windows | `%LOCALAPPDATA%\SiFlux\Uno` |
| macOS | `~/Library/Application Support/SiFlux/Uno` |

The first build for a board also compiles the Arduino core. Later builds reuse it
from `cores` in the tool folder, which holds the 48 last used: 350 KB each for AVR,
3 MB for ESP32 and 6 MB for ESP8266. You can delete that folder at any time.

A cancelled or failed setup leaves nothing behind, and an existing folder is never
replaced. If SiFlux ends in the middle of it, the next setup removes the rest. After a
lost connection a download goes on where it stopped. To install the Arduino compiler
again, delete the tool folder with all that is in it. **Remove…** is for the other
entries.

## Code helper

Optional, for [errors and names while you type](desktop.md#code-helper). Choose
**Code helper**, then **Add code helper**. This downloads clangd 23.1.0 from its
releases on GitHub: 118 MB on Linux, 100 MB on macOS and 30 MB on Windows. It goes to
`clangd` in the tool folder.

## ESP32 tools

Linux x86-64 only. Choose **ESP32 boards**, then **Install for ESP32**. This downloads
1.4 GB from Espressif's releases on GitHub (Arduino-ESP32 3.3.12, esptool 5.3.1) and
needs about 5.2 GB of space. They go to `esp32` in the tool folder.

Builds also need Python 3 from your system. The path of the tool folder may contain
only ASCII letters, digits, `/`, `_`, `.`, `+` and `-`. Set `SIFLUX_TOOLS` to another
folder if yours has others.

The simulator for these boards still needs a terminal and Python 3.12 or newer:

1. Put these files in one folder:

| File name | Source |
| --- | --- |
| `qemu.tar.gz` | [Espressif QEMU 9.2.2-20261109](https://codeload.github.com/espressif/qemu/tar.gz/refs/tags/esp-develop-9.2.2-20261109) |
| `dtc.tar.gz` | [dtc b6910bec](https://codeload.github.com/qemu/dtc/tar.gz/b6910bec11614980a21e46fbccc35934b671bd81) |
| `keycodemapdb.tar.gz` | [keycodemapdb f5772a62](https://codeload.github.com/qemu/keycodemapdb/tar.gz/f5772a62ec52591ff6870b7e8ef32482371f22c6) |
| `berkeley-softfloat-3.tar.gz` | [SoftFloat b64af41c](https://codeload.github.com/qemu/berkeley-softfloat-3/tar.gz/b64af41c3276f97f0e181920400ee056b9c88037) |
| `berkeley-testfloat-3.tar.gz` | [TestFloat e7af9751](https://codeload.github.com/qemu/berkeley-testfloat-3/tar.gz/e7af9751d9f9fd3b47911f51a5cfd08af256a9ab) |
| `esp-rom-elfs-20241011.tar.gz` | [ROM ELF files](https://github.com/espressif/esp-rom-elfs/releases/download/20241011/esp-rom-elfs-20241011.tar.gz), for S2 and circuits |

2. Run what you need:

| Command | Installs |
| --- | --- |
| `python3 tools/esp32_qemu.py /absolute/folder` | Fixed GPIO13 check for all profiles except S2 |
| `… --s2` | Fixed check for the S2 prototype |
| `… --panel` | Live runs and circuits for all profiles |
| `… --add-c6` | The C6 ROM for an older installation |

Building QEMU needs GCC, Make, patch, Ninja, pkg-config, Python with venv and
pip, and the glib, libgcrypt, pixman and zlib development files.

## ESP8266 tools

Choose **ESP8266 boards**, then **Install for ESP8266**. This downloads Arduino-ESP8266
3.1.2 with its compiler and esptool 3.0 from the releases of that project on GitHub:
114 MB on Linux, 121 MB on Windows and 141 MB on macOS. It needs up to 480 MB of
space and goes to `esp8266` in the tool folder.

On Linux, builds and uploads also need Python 3 from your system. SiFlux says so if
it is missing. For Windows and macOS it is part of the download.

## AVR uploads

Linux x86-64 only. Uploads need AVRDUDE 8.0.0-arduino1, which setup does not
install. Unpack
[Arduino's archive](https://downloads.arduino.cc/tools/avrdude_8.0-arduino.1_Linux_64bit.tar.gz)
(SHA-256 `1d2edadb07e070fcd016e8c802e961e30bfa606c2db63625c930526e7044aaa6`) and
copy its `bin`, `etc` and license into
`$SIFLUX_TOOLS/data/packages/arduino/tools/avrdude/8.0.0-arduino1`.

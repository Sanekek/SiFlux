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

The AVR simulator is part of SiFlux. Only the Arduino compiler and AVRDUDE need
setup. Open **Tools → Compiler setup** and choose **Install compiler**. This
downloads up to 93 MB from Arduino and needs about 350 MB of space. Everything
below needs it too.

For a computer without internet choose **Local files**. **Copy download list**
gives you the addresses and checksums. Put the files in one folder and select it.
This works for every entry of the list.

| System | Needs |
| --- | --- |
| Linux x86-64 | util-linux and unprivileged namespaces. `unshare -Urnpf --kill-child=KILL /usr/bin/true` must succeed |
| Windows x86-64 | A tool folder with only letters of the Windows language, and at most 52 characters for ESP8266 or 50 for ESP32. Set `SIFLUX_TOOLS` if your user name has others or is long |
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

Choose **ESP32 boards**, then **Install for ESP32**. This downloads
Arduino-ESP32 3.3.12 and esptool 5.3.1 from Espressif's releases on GitHub:
1.4 GB on Linux, 1.3 GB on macOS (Apple Silicon) and 1.5 GB on Windows. It needs
about 5.2 GB of space and goes to `esp32` in the tool folder.

Linux builds also need Python 3 from your system; macOS builds need Xcode
Command Line Tools (`xcode-select --install`); Windows builds include the tools
they need and do not require Python. The path of the tool folder may contain only
ASCII letters, digits, spaces and `/`, `_`, `.`, `+` and `-` (or `\` and a drive
letter on Windows), and at most 50 characters on Windows. Set `SIFLUX_TOOLS` to a
short new folder (for example `C:\SiFlux\Tools`) if yours is too long on Windows or
has other characters.

For live simulation and circuits on Linux x86-64, Windows x86-64 and macOS
(Apple Silicon), choose **ESP32 simulator**, then **Install simulator**. This
downloads SiFlux's patched Espressif QEMU 9.2.2-20261109 simulator and ESP32
ROMs from GitHub (9 MB on Linux and macOS, 13 MB on Windows; about 80 MB on
disk) into `esp-sim` in the tool folder.

Building the simulator from source (for the fixed CLI GPIO13 check or custom
builds) needs Linux x86-64 and Python 3.12 or newer:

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

## More boards

**Tools → More boards** adds boards that SiFlux does not have itself. It needs the
Arduino compiler above. These boards have no wiring or simulator here. You write and
build the sketch. Then SiFlux [uploads it](hardware.md#added-boards) to many AVR boards
and saves the program as a file for all others.

1. Find the boards. **Get Arduino's list** has Uno R4, Zero, Due, Portenta and others.
   For boards of someone else, paste the link that their maker gives for the "boards
   manager" of the Arduino IDE, and press Enter.
2. Select an entry, then **Add boards**. A link needs your trust once.
3. **Choose a board…** opens the board list with the new boards.

| Boards | Link |
| --- | --- |
| Raspberry Pi Pico, all RP2040 and RP2350 | `https://github.com/earlephilhower/arduino-pico/releases/download/global/package_rp2040_index.json` |
| STM32 | `https://github.com/stm32duino/BoardManagerFiles/raw/main/package_stmicroelectronics_index.json` |
| Teensy | `https://www.pjrc.com/teensy/package_teensy_index.json` |
| Adafruit | `https://adafruit.github.io/arduino-board-index/package_adafruit_index.json` |
| ATmega328, 168, 88, 48 and 8 without a board | `https://mcudude.github.io/MiniCore/package_MCUdude_MiniCore_index.json` |

- **Trust.** Boards bring their own compilers and scripts. They run when you
  build, on Linux [without access to your other files](desktop.md#building), and with
  all your rights while the code helper reads a sketch for such a board.
  Uploads never run them. SiFlux cannot check what they do. Arduino signs its list. For
  a link, SiFlux asks once whether you trust it. Every file has to match its checksum in
  the list.
- **Going online.** Only when you open a link, add boards or press **Get Arduino's
  list** or **Update lists**. Links must start with `https://`.
- **Place.** Each entry has its own folder, such as `added+rp2040+rp2040`, in the tool
  folder. Lists and links are in `board-lists`. Nothing here changes the boards that
  SiFlux brings.
- **Other versions.** Choose one and press **Change version**. If a download fails,
  the version that you had stays. Boards with the same names from another link replace
  each other. SiFlux says so before.
- **Remove…** deletes the files. Projects keep their board and build again once it is
  back.
- Some makers have no tools for your system. SiFlux then says so. Some boards need
  Python 3 or other programs from your system for a build.

## AVR uploads

Uploads to AVR boards, including added AVR boards, work on Linux, Windows and
macOS. They use AVRDUDE 8.0.0-arduino1, which **Tools → Compiler setup**
installs alongside the Arduino compiler. If an older tool folder was created
without AVRDUDE, move the folder shown under **Setup details** away and install
the Arduino compiler again once.

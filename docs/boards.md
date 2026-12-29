# What works on which board

SiFlux knows 19 AVR, 15 ESP32 and 3 ESP8266 boards. You can
[add others](setup.md#more-boards) from Arduino's list or a link.

| | AVR | ESP32 | ESP8266 | Boards you add |
| --- | --- | --- | --- | --- |
| Editor, [code helper](desktop.md#code-helper), builds | Yes | Yes | Yes | Yes |
| Wiring and [circuit values](simulation.md#circuit-tab) | Yes | Yes | Yes | No |
| [Simulator](simulation.md) | Yes | Yes | No | No |
| Buttons, LEDs, serial and analog inputs in it | Yes | Yes | | |
| [Servos and distance sensors](simulation.md#servos-and-distance-sensors) in it | Yes | No | | |
| [LED matrices](simulation.md#led-matrices) in it | With 5 V | No | | |
| [OLED displays](simulation.md#oled-displays) in it | Yes | No | | |
| [LCD displays](simulation.md#lcd-displays) in it | With 5 V | No | | |
| [Logic analyzer](simulation.md#pin-inspector-and-logic-analyzer) | Every change | May miss changes, no pulse timing | | |
| [Debugger](desktop.md#debugger) | Yes | No | | |
| Wi-Fi and Bluetooth in it | | No | | |
| [Uploads](hardware.md#upload) | Yes | Yes | Yes | [Many AVR boards](hardware.md#added-boards), a file for others |
| [Serial monitor](hardware.md#serial-monitor) | Yes | Yes | Yes | Yes |

This is for Linux. Windows and macOS support USB ports, the serial monitor,
AVR builds, simulation and uploads, and ESP8266 builds; ESP8266 uploads and
everything for ESP32 except editing, wiring and circuit values need Linux for
now. See [systems](roadmap.md#systems).

**Real board** below says whether SiFlux has uploaded to such a board and read its
serial output. Uploads to all others are only tested without hardware. Details are in
the [bench status](hardware.md#bench-status).

## AVR boards

They all work the same. Uploads use [AVRDUDE](setup.md#avr-uploads), which
Compiler setup installs with the Arduino compiler.

| Board | Versions | Clock | Real board |
| --- | --- | --- | --- |
| Arduino Uno | ATmega328P | 16 MHz | Yes |
| Arduino Nano | ATmega328P, ATmega328P (Old Bootloader), ATmega168 | 16 MHz | Yes, ATmega328P |
| Arduino Mega | ATmega2560, ATmega1280 | 16 MHz | Yes, ATmega2560 |
| Arduino Leonardo | ATmega32U4 | 16 MHz | No |
| Arduino Micro | ATmega32U4 | 16 MHz | No |
| Pro / Pro Mini | ATmega328P (5 V, 16 MHz), ATmega328P (3.3 V, 8 MHz), ATmega168 (5 V, 16 MHz), ATmega168 (3.3 V, 8 MHz) | As named | No |
| Arduino Mini | ATmega328P, ATmega168 | 16 MHz | No |
| Duemilanove / Diecimila | ATmega328P, ATmega168 | 16 MHz | No |
| LilyPad Arduino | ATmega328P, ATmega168 | 8 MHz | No |
| Arduino Fio | ATmega328P | 8 MHz | No |

The simulator has no USB. On Leonardo and Micro use
[`Serial1`](simulation.md#serial) there.

## ESP32 boards

The simulator needs [a separate step](setup.md#esp32-tools). The settings are
explained in the [desktop guide](desktop.md#board-settings).

| Board | Settings | Simulator | Real board |
| --- | --- | --- | --- |
| ESP32 Dev Module | PSRAM, Flash size, Flash mode, App space | Yes | Yes |
| ESP32-S3 Dev Module | PSRAM, Flash size, Flash mode, App space, Serial | Yes | Yes |
| ESP32-C3 Dev Module | Flash size, Flash mode, App space, Serial | Yes | No |
| ESP32-C6 Dev Module | Flash size, Flash mode, App space, Serial | Yes | No |
| ESP32-S2 Dev Module | PSRAM, Flash size, Flash mode, App space, Serial | Prototype. Serial only sends | No |
| AI Thinker ESP32-CAM | Flash mode, App space | Yes, without camera | No |
| NodeMCU-32S | None | Yes | No |
| DOIT ESP32 DEVKIT V1 | None | Yes | No |
| WEMOS LOLIN32 | App space | Yes | No |
| ESP32-C3 SuperMini | App space | Yes | No |
| ESP32-C6 SuperMini | Flash mode, App space | Yes | No |
| Seeed XIAO ESP32-C3 | App space | Yes | No |
| Seeed XIAO ESP32-C6 | App space | Yes | No |
| Seeed XIAO ESP32-S3 | PSRAM | Yes | No |
| Arduino Nano ESP32 | None | Yes | No |

- An ESP32-S2 cannot upload through its [built-in USB](hardware.md#built-in-usb). Use
  a board or adapter with a USB-UART chip.
- For other boards with one of these chips, choose its Dev Module. Compare the pins
  with your board.

## ESP8266 boards

| Board | Pins in the wiring | Real board |
| --- | --- | --- |
| NodeMCU 1.0 | [Printed names](simulation.md#esp8266-pins) | Yes |
| LOLIN (WEMOS) D1 mini | Printed names | No |
| Generic ESP8266 Module | GPIO numbers | No |

## Boards you add

SiFlux has built a sketch for one board of each of these: Uno R4 WiFi, Raspberry Pi
Pico, STM32 Nucleo-64, Teensy 4.1, Adafruit Feather M0, SparkFun Pro Micro, MiniCore
ATmega328 and WCH CH32V00x. All on Linux, and none of the programs has run on a board yet.
Other boards may need programs that their maker expects on your computer.

Uno R4, Nano Every and Nano 33 are in Arduino's list.

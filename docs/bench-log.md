# Bench log

Approved runs on physical boards, December 2026. This is a record, not a guide:
current behavior and instructions are in [hardware](hardware.md).

**Open.** Linux desktop builds prepare classic serial-bootloader AVR
application manifests and four-region ESP32 manifests for bootloader,
partition table, OTA data and application. Passive discovery found one
operator-connected USB serial bridge (`1a86:7523`, `ch341`, no reported
serial). This establishes neither MCU identity nor upload support. The
desktop engine has fixture-tested single-use approval and per-connection
advisory locking. The [AVRDUDE adapter](../src/desktop/ports/upload/avrdude.rs)
has passed fake-process tests for representative classic AVR profiles; the
[esptool adapter](../src/desktop/ports/upload/esptool.rs) has passed
fake-process tests for argument staging, four-region verification reporting
and failure paths. Run `cargo test --workspace --offline` for
firmware, discovery, denial, uploader and replay tests. The [Linux upload
dialog](../rust-ui/src/device/upload.rs) supports port selection, one-time review,
cancellation and status reporting. Headless widget tests cover the controls.
The pinned AVRDUDE 8.0.0-arduino1 wrote and verified two synthetic bytes on an
emulated Wiring target through the Linux PTY relay. The pinned esptool 5.3.1
verified four regions on one classic ESP32 below. The Linux operator path uses one
exclusive descriptor and a single-use grant. The [Mega bench sketch](../fixtures/bench/mega-upload.ino)
requests D13 at 2 Hz and emits a marker at 115200 baud. Mega 2560 is additional
coverage. The exact ESP32 board revision remains open.
One ESP32 passed idle unplug recovery below.

**First Mega upload · 2026-12-19, Linux x86-64.** The operator identified a
Mega 2560 with a CH341 bridge at USB 3-2 and confirmed one reset, write,
verification and three-second marker check. A temporary local driver used
the same Rust desktop engine as the UI, with no persistent hardware CLI.
Run `desktop-aeb6be960423f553beb60d8201b4a2c0` used Arduino AVR 1.8.8,
`arduino:avr:mega:cpu=atmega2560`, Wiring at 115200 baud and no chip erase.
AVRDUDE reported 2,700 verified application bytes in [0, 2700), with the
last affected page ending at 2816 exclusive. The same open descriptor
received `SiFlux Mega 2560 D13 v1` before release. This checks serial
communication only. No independent flash readback, D13 measurement, light
observation, exact PCB revision or live GUI exercise was recorded.

- Source SHA-256 `7661c1299b249b0a5fdeab35d6c1e2b26bef60ec0c1615d7ee1893b60166f140`
- HEX SHA-256 `051489b6af691f599d12d126e7a2d07ce3f9c8eb4535461020b8fba81b82ffc5`
- Flash SHA-256 `9a9810431dd67e9264394e03d6cab0a605fccf4d4e1a6ee8959004b9c4e28e1e`

**First verified ESP32 upload · 2026-12-20, Linux x86-64.** A temporary
local driver exercised the Rust engine with the [UART fixture](../fixtures/bench/esp32-upload.ino),
Arduino-ESP32 3.3.12, `esp32:esp32:esp32` and esptool 5.3.1 at 115200 baud.
USB 3-2 had a CP2102 (10c4:ea60, cp210x), ESP32-D0WD-V3 revision v3.1
and 4 MB flash. Initial auto-detection warned about a 15.55 MHz estimate.
Explicit ESP32 checks reported 40 MHz and the ROM calibration estimate
was 39.63 MHz. The initial discrepancy remains unexplained.

Run `desktop-1a0984a4b3a1403d8cd80e316c7305ba` stopped with EAGAIN
during upload. Its write state is uncertain. After fixing partial writes
in the relay and reidentifying the device, run
`desktop-f6a9e6ab6d90b23fd7336bd5c12fb378` reported four verified
regions (305,248 bytes total, no full chip erase). The same descriptor
received `SiFlux ESP32 serial v1` within three seconds of reset.
This covers communication only. Exact PCB revision, independent readback,
and electrical timing remain unverified. The later GUI run below covers handoff.

| Input or flash offset | SHA-256 |
|---|---|
| Source | `3bb4a497ad3da866df17fa8b1a00c99c6b86d7e407ed9b90ae9bfc35697ecee7` |
| Bootloader 0x1000 | `47bbbfca119fe87190f63a67af9d85adff6433bcf3812ec92a9b9c9416a53ad1` |
| Partitions 0x8000 | `148b959cbff1c38aa8e1d5c0ba9d612c54997b945e56a63f41223eef650653a1` |
| OTA 0xe000 | `f94c5d786a7a8fab06ac5d10e33bf37711a6697636dc037559ea19cc410a17f0` |
| Application 0x10000 | `8e44150845baff43b4900076be1755ca63401387e99cd4410578604f81b10285` |

**Read-only GUI monitor · 2026-12-20, Linux x86-64.** The Rust release
build ran in a private headless Sway session with the physical CP2102
above. Tools → Connect serial monitor → 115200 baud → Monitor → Connect
with TX off displayed repeated `SiFlux ESP32 serial v1` lines. The live
counter rose from 363,048 to 363,528 bytes over approximately ten seconds.
See the receive burst investigation below. Only the increase
was used to check ongoing reception. Disconnect showed a user disconnect
and released the tty. This covers read-only reception and manual release.
The later unplug test below covers recovery.

**Bidirectional GUI monitor · 2026-12-20, Linux x86-64.** On the same
CP2102 and ESP32, a temporary driver used the desktop engine to upload the
[echo sketch](../fixtures/bench/esp32-echo.ino) with the same core, profile, esptool
and three non-application regions as above. Run
`desktop-f0a0f4e56c869a4241e7073e75b6b8a4` reported all four regions
verified (305,696 bytes). Source SHA-256
`b9c0245e82c1d977de83d04a2bb01606a01e82aaed88f7745969b476ad7213e8`,
application SHA-256
`26a1fb5c2dbdf85cf022349f81102bbd0d8ecd51a1362093fb6e5603c19aa910`
at 0x10000 (269,440 bytes).

The Rust release GUI under private headless Sway opened a separate
115200 baud 8N1 session with TX enabled. It displayed the echo v1 banner.
The Send button and Enter both worked. The following requests produced
three numbered replies in order with zero reported omissions.

| GUI sends in order | Displayed reply |
|---|---|
| `ping-6273` + LF | `ESP32 #1 [9] ping-6273` |
| `part-one/` without ending, then `part-two` + CRLF | `ESP32 #2 [17] part-one/part-two` |
| `café-42` + CR, then `tail` + LF | `ESP32 #3 [13] café-42tail` |

The last count includes the embedded CR, which the display hides. Neither
partial message produced a reply before LF. Disconnect disabled sending
and released the tty. This checks application-level exchange only.

**GUI monitor-to-upload handoff · 2026-12-20, Linux x86-64.** The Rust
release GUI in private headless Sway received `ESP32 #4 [12] handoff-8317`
on the same ESP32 at USB 3-2. Upload released the read/write monitor before
the build prompt. The tty was free during review. Build once compiled the
[UART fixture](../fixtures/bench/esp32-upload.ino) for `esp32:esp32:esp32` with
Arduino-ESP32 3.3.12. Run `desktop-ce997dead274811005c2476c9f3ec90f`
used the same source and three non-application hashes as the first verified
ESP32 upload. Application SHA-256 at 0x10000 was
`06908f17cf67b87702c883ea8f247ecfe58acee692b0cb6346e509150750f964`.
After separate approval, esptool 5.3.1 used the relay and the GUI reported
305,248 verified bytes. The port was free after upload. Fresh read-only
confirmation at 115200 baud displayed repeated `SiFlux ESP32 serial v1`.
The counter grew by 240 bytes in about five seconds. Its initial total
of 137,376 bytes prompted the investigation below. Cancelling at the build prompt or
the cached-image port picker left the monitor disconnected. No automatic
reopen or second write occurred.

**GUI unplug recovery · 2026-12-20, Linux x86-64.** In private headless
Sway, the release GUI monitored the same CP2102 at 115200 baud 8N1,
read-only. With the UART marker running, physical removal produced
`Disconnected` and `Serial connection closed`. After fresh confirmation,
the marker returned and the counter rose from 136 to 304 bytes.

For a silent UART, GUI run `desktop-db5e2bf40ca49e150dd14583bebc3104`
used the echo source, profile, tools and non-application regions above.
Application SHA-256 at 0x10000 was
`43f181a82ed9a11b32df038ccdcd365830c1b30d4e553ed84a39a84a8dbe2095`.
The uploader verified 305,696 bytes. The first private compositor exited
before removal. After restarting and rechecking the device, the read-only
monitor stayed at zero bytes and detected physical removal while silent.

In both cycles the GUI released the tty and sysfs handles. Linux reused
`/dev/ttyUSB0` at USB 3-2 with new sysfs identities, matching CP2102
IDs and serial 0001. The GUI stayed disconnected and the tty remained
free until fresh confirmation. After the silent cycle, enabling TX and
sending with LF produced `ESP32 #1 [11] ecover-4829` with zero reported
omissions. Keyboard automation attempted `recover-4829`. Repeating the same
automation in a fresh session showed `ecover-4829` in the input field
before sending. With a delay before typing, the field showed
`recover-4829` and Send returned `ESP32 #2 [12] recover-4829` with zero
reported omissions. Manual disconnect released the port. No removal during flash or latency bound was tested.

**Serial receive burst · 2026-12-20, Linux x86-64, 7.3.8-4-omarchy.**
On the same CP2102 at USB 3-2, Rust release GUI uploads used the same
ESP32 profile, core, esptool and non-application regions as above.
The marker source was unchanged. Both uploads reported verification.

| Desktop run | Verified bytes | Application SHA-256 at 0x10000 |
|---|---:|---|
| `desktop-2949ce698281152f7ad337dd6f33d17a` | 305,248 | `e77a0d65a3678b7b487cd3202d51b7a225c49ad4e43f10f038dc7ade3d400a93` |
| `desktop-c44b08e1a67ff3e16ef1e29369408ecd` | 305,360 | `ed6913954765245d144de8c863ec62eb6c6954d97857e1e5b7d25b0fb4182065` |

The marker GUI reached 297,456 bytes within about five seconds.
The monitor thread's Linux `rchar` was 297,798 near that sample,
including metadata reads. For the second upload the
[sequence sketch](../fixtures/bench/esp32-sequence.ino) (source SHA-256
`8f5a2bd46edf76f0df28b7458d4917018d4f29a75d323f882a19236dfa991138`)
added a hex sequence and decimal device milliseconds to distinguish
records at the same requested cadence and size.

A temporary read-only engine client opened about 11 seconds after upload
at 115200 baud 8N1. In five seconds, 66 successful tty reads returned
222,648 bytes, all 9,277 complete records, with only 12 distinct pairs.
`00000016 0000011028` occurred 3,816 times and `00000017 0000011528`
5,451 times. One record paired 16 hex with 11,528 ms and sequence 18 hex
was absent. The first empty read came after 216 bytes, before the large
burst. Discarding just the initial queue would miss it. Later reads
returned 24 bytes about every 500 ms. This reproduces repetition before
GUI accounting. It does not isolate the bridge, driver or another part
of the path. No independent UART capture was taken.

The updated GUI in private headless Sway warned at 396,336 bytes and
retained the warning after disconnect. See the
[desktop instructions](hardware.md) for
thresholds and reproduction. Raw totals cannot establish distinct
messages, timing or loss on the wire.

**CP2102 receive path · 2026-12-20, Linux x86-64.** Same USB 3-2
connection, kernel and sequence image as above. A temporary engine
client compared read-only 115200 baud 8N1 reads with the change in
`/sys/bus/usb/devices/3-2/urbnum` from before open until just before
close. This device-wide [USB request counter](https://github.com/torvalds/linux/blob/master/drivers/usb/core/hcd.c)
includes setup traffic. It cannot identify payloads or direction.

| Four-second read | USB requests | tty bytes | Complete records | Distinct pairs |
|---|---:|---:|---:|---:|
| Standard open | 10,292 | 246,816 | 10,284 | 10 |
| Standard open, no burst, 24 leading NULs | 20 | 288 | 11 | 11 |
| Standard open | 13,650 | 327,408 | 13,642 | 10 |
| Already raw, redundant settings call skipped | 5,394 | 129,264 | 5,386 | 11 |

In the last session an instrumented client compared termios flags,
control characters and speeds, waited 20 ms and found 4,032 queued
bytes with FIONREAD before reading or changing settings. Skipping
tcsetattr did not prevent repetition. The upstream [cp210x open path](https://github.com/torvalds/linux/blob/master/drivers/usb/serial/cp210x.c)
enables the UART and starts USB reads during open. The correlation
narrows the fault to the USB path or earlier. No privileged USB payload
capture or independent UART trace was available to isolate the cause.

**Request-driven capture.** A GUI build ended with the private compositor
before upload. A fresh engine run `desktop-252c5bea71418184674e4e16612184bb`
uploaded the [capture sketch](../fixtures/bench/esp32-capture.ino) with the same
profile, core, uploader and non-application regions. Source SHA-256
`55acc50a6ffd40d7578633b343d54271d621419efe8640a1c6ac0169db5ad847`,
application SHA-256 at 0x10000
`6f944f6cd2952a2cc8324f6058be23e20f3016e6061a924547403183b46ca11b`.
The tool verified 305,408 bytes.

The first monitor stopped before TX after 464,679 bytes in two seconds.
A separate four-second read-only session received 932,825 bytes with
repeating `5b4\r\n` at both ends, consistent with a boot message tail.
In a fresh session the client verified the initial repeating fragment
and sent one `G` byte. Another 4,350 bytes preceded the first `SF`
record. Capture 1 then matched all 216 expected bytes. Three subsequent
sessions started quiet and returned 216 bytes each. Engine captures 2
and 4 matched byte for byte, including the intentional duplicate.
The release GUI under private headless Sway showed capture 3 ending at
index 7 with zero omissions. Clipboard retrieval failed, so only the
count and visible tail were checked in that session.

[Request-driven capture instructions](hardware.md)
apply only to cooperating firmware. A quiet sketch alone did not prevent
the initial burst. No automatic TX, flushing or deduplication was added.

**Physical serial stress · 2026-12-20, Linux x86-64.** The same
ESP32 on USB 3-2 returned to the [echo sketch](../fixtures/bench/esp32-echo.ino).
Engine run `desktop-128d788f3f4284c38768427316a51b7d` used the echo
source hash, profile, tools and three non-application hashes above.
Application SHA-256 at 0x10000 was
`c2b0f6394d7bca39100c1c306a2855478316c0980ae21eecbc084e8397977121`.
Esptool verified 305,696 bytes. Both monitor sessions used TX at
115200 baud 8N1 with separate grants.

A temporary engine client checked rejection of empty and 256-byte
writes. It observed 91 startup bytes before the first matching reply.
After `step7-sync` with LF it sent 255 lowercase z bytes and LF separately.
The board echoed all 255. A line of 256 uppercase X bytes split across
writes produced `ERR too long` followed by a valid `recover` echo.
The client then sent 99 batches (003 through 101) of 24 separate
seven-byte requests each, from `003-00` through `101-23` with LF.
It sent each batch back to back and waited for the complete reply before
the next batch. All 56,260 bytes from reply 1 through 2,379, including the
error line, matched in order. A final read after 100 ms found no extra data.

A private test harness drove the Rust desktop monitor worker directly
without rendering. Each of 4,000 sends contained `s`, a four-digit
index (0000 through 3999), 249 lowercase a bytes and LF. It waited at
least 25 ms between sends and paused at 550 outstanding reply bytes.
An immediate second send while pending was refused every time. The
worker matched replies 2,380 through 6,379 incrementally over 112.23 s,
with no unexpected bytes or rate warning. Of 1,096,000 received bytes,
the retained tail matched the last 1,048,576 bytes exactly. The first
47,424 bytes had rotated out. This tests bounded history and ordered
traffic at the stated pacing. It does not qualify GUI rendering speed,
unpaced overload or electrical timing.

**Serial display load · 2026-12-20, Linux x86-64.** On the same
ESP32 at USB 3-2, engine run `desktop-38d9fb82f8ffe819f8290fb52c2043d5`
used the same profile, core, uploader and non-application hashes above.
[Stream sketch](../fixtures/bench/esp32-stream.ino) SHA-256
`49d9e87a7e6d2a996cb3dbfd3e1bda3d4706726e72bbe02470db7897d6e0ef5b`,
application SHA-256 at 0x10000
`1a052bc89eb348d7786f388e96bb7c6128aa6968fc7d7e765b5d2bee702ffb4c`.
Esptool verified 305,392 bytes. An early run showed the burst warning
and exposed a blank viewport when short records rotated out. A regression
test now checks that the newest row stays visible under that condition.
See the [release measurements](roadmap.md#budgets)
and [reproduction steps](hardware.md).

**Interrupted ESP32 upload and recovery · 2026-12-20, Linux x86-64.**
On the same CP2102 at USB 3-2 a temporary engine harness built the
[echo sketch](../fixtures/bench/esp32-echo.ino) once for `esp32:esp32:esp32`
with Arduino-ESP32 3.3.12. Run `desktop-d1f2ecb513e6205ef45283b0c3a4167c`
used the same echo source and three non-application hashes as above.
Application SHA-256 at 0x10000 was
`57cd3a4b3b9abdff9b5e460a9ed285e10d67eed0d6705128fe578d588c950754`.

The harness observed successful host writes to the tty, decoded SLIP
frames and called `Upload::cancel` after three of ten compressed
application blocks at 9.75 s. SiFlux returned `Uncertain("cancelled")`
at 10.14 s. The block count reflects host writes only. The flash
contents at interruption were unknown. No uploader or tty holder remained
and no automatic retry occurred.

After a fresh inventory, identity and manifest check, a separate grant
authorized the same in-memory image. Esptool 5.3.1 reported all four
regions verified (305,696 bytes in 20.04 s). No rebuild or whole-chip
erase occurred. A separately approved 115200 baud 8N1 monitor received
the echo banner, sent `restore-9021` with LF and received
`ESP32 #1 [12] restore-9021` with CRLF. The port was released.
This covers software cancellation through the desktop engine. The GUI
cancel control has separate widget tests. Power loss, USB removal during
write and independent flash readback were not exercised.

**Physical USB removal during flash · 2026-12-20, Linux x86-64.**
Engine run `desktop-bebb7560b90e8d9ec4bd6b303f293977` built the same
[echo sketch](../fixtures/bench/esp32-echo.ino) once with the profile, tools and
non-application hashes above. The application SHA-256 at 0x10000 was
`91368fbb459aa8210c74ea06fb412360fc99f74867721552d8f999b0361b0a8d`.

The operator unplugged the CP2102 after the temporary harness observed
the first compressed application block. The host had accepted five of
ten blocks when SiFlux returned `Uncertain("Serial connection closed")`
13.07 seconds into the attempt. The USB device and tty disappeared,
esptool exited and the harness held no tty descriptor. No automatic
reopen or retry occurred. The number of blocks programmed is unknown.

On reconnect Linux reused USB 3-2 and `/dev/ttyUSB0` with new USB and
tty sysfs objects. Inventory matched cp210x, `10c4:ea60`, serial `0001`.
The port was free. After reidentification, manifest comparison and fresh
approval, the engine used the same in-memory image. Esptool 5.3.1 verified
all four regions (305,696 bytes in 20.12 s). A fresh 115200 baud 8N1
monitor received the echo banner and returned `ESP32 #1 [12] replug-10472`
with CRLF after sending `replug-10472` with LF. Closing released the tty.
This covers one physical removal during application transfer. Recovery
from interruption of other regions and independent readback remain untested.

**Competing serial clients · 2026-12-20, Linux x86-64.**
With the same CP2102 and echo firmware left connected after recovery,
a controlled process opened the tty read-only without taking any lock.
A separate SiFlux engine monitor refused it as in use. The holder's
termios settings were unchanged. After release a fresh SiFlux monitor
acquired the device. Another SiFlux process was denied by the USB lease
and a nonprivileged external open failed with `EBUSY`. After the owner
closed, a fresh 115200 baud session sent `lease-11082` with LF and received
`ESP32 #2 [11] lease-11082` with CRLF. No tty holder remained.

Monitor and upload share the [Linux open path](../src/desktop/ports/upload/serial.rs).
It checks visible descriptors before open and again after taking the tty
locks, before configuration. Each scan budgets one second and 131,072
directory entries. A PTY test covers an opener racing the first scan
and release of exclusive mode on refusal. Only the monitor was exercised
on hardware in this test. No flash was attempted. Procfs visibility and
privileged access limit protection against external programs.

**Forced monitor termination · 2026-12-20, Linux x86-64.**
A temporary desktop engine process held a read-only 115200 baud monitor
on the same CP2102 at USB 3-2. The harness confirmed its open descriptor
for `/dev/ttyUSB0` and a second process received the USB busy error.
After `SIGKILL` and confirmed exit, no visible tty holder remained and
a separate nonblocking exclusive USB lock succeeded. The harness released
that lock and rechecked the same USB and tty sysfs identities. A fresh
TX-enabled monitor sent `crash-12061` with LF and received
`ESP32 #3 [11] crash-12061` with CRLF. The port was free after close.
No replug or flash was needed. This covers a standalone monitor process.
See the upload termination and full desktop recovery runs below.

Reproduce the lease check without hardware using
`cargo test --workspace --offline killed_monitor_releases_usb_lease_for_fresh_session`.
The [test](../src/desktop/ports/monitor.rs) reuses the simulated USB identity
with a new PTY pair. Only the bench run reopened the same physical tty.

**Forced termination during ESP32 upload · 2026-12-20, Linux x86-64.**
Run `desktop-37dfce1fcfa6c4ae5b57214ebb4cb8be` built the
[echo sketch](../fixtures/bench/esp32-echo.ino) once for `esp32:esp32:esp32`
using the same core and non-application hashes as above. Application
SHA-256 at 0x10000 was
`92c1d54bd3add80f875e811b958e121521c4403f383b0a19ce3e9ba286de84cd`.

A temporary harness retained the in-memory build in a separate parent.
The engine upload process received SIGKILL at 9.46 s after successful
host writes of three of ten compressed application blocks. The number
programmed is unknown. The killed process could return no verdict.
The harness reaped the namespace supervisor and esptool launcher, both
killed by signal 9. The other esptool process was also gone. No visible
tty holder remained and a nonblocking USB lock succeeded. No automatic
retry occurred. The private upload directory survived (55 MiB including
the unpacked tool). After recovery we removed only
that attempt's directory, having checked all four staged firmware hashes.
The restart cleanup test below covers the subsequent implementation.

With the same CP2102 at USB 3-2, unchanged USB and tty identities and
a fresh grant after comparing the complete manifest, esptool 5.3.1
verified all four regions (305,696 bytes in 20.25 s). A new 115200 baud
8N1 session received the echo banner, sent `rescue-13051` with LF and
received `ESP32 #1 [12] rescue-13051` with CRLF. No replug or rebuild
was needed. This covers engine process death during application transfer.
This run did not exercise desktop restart or independent flash readback. The [Linux supervisor test](../src/process.rs)
checks descendant cleanup without hardware.

**Restart cleanup and interrupted upload warning · 2026-12-20, Linux x86-64.**
The [shared AVR and ESP32 staging code](../src/desktop/ports/upload/stage.rs)
uses the existing tool-root lock. An atomic marker rename immediately
before tool launch distinguishes a possible write from preparation.
The desktop checks the configured root on startup, removes recognized
temporary files and retains a possible-write warning until acknowledged.
This grants no hardware access. See the [operator instructions](hardware.md).

Run `desktop-8678d647b602dd4305449280384c8aa1` used the same echo source,
profile, core and non-application hashes as above. Application SHA-256
at 0x10000 was
`707ebd0871e5e758743a66f218b54ebf812d2c1ef0c487bdb00830ed4815710e`.
A competing recovery process was denied while the engine held the
tool-root lock. All four staged hashes still matched. SIGKILL stopped
the engine at 9.69 s after the host sent three of ten compressed
application blocks. Device contents at interruption were unknown.
No orphaned uploader or visible tty holder remained.

A new process ran startup recovery on the real 55 MiB staging directory.
Only a 25-byte warning marker remained. A second process observed and
acknowledged the warning. After reidentifying USB 3-2 and comparing the
manifest, a fresh grant authorized the in-memory image retained by the
test parent. Esptool 5.3.1 verified all four regions (305,696 bytes in
20.07 s). The directory was gone. A new 115200 baud 8N1 session received
the banner and `ESP32 #1 [12] rescue-14062` with CRLF after sending
`rescue-14062` with LF. The port was released.

Separately, two launches of the release desktop under headless Sway
displayed the warning for an unacknowledged fixture. Widget tests cover
acknowledgment. Physical AVR recovery, storage failure and independent
readback remain untested.

**Full desktop crash recovery · 2026-12-20, Linux x86-64.**
In an isolated headless Sway session (`1280×800`) with a separate `0700`
`SIFLUX_HOME`, the release GUI (`bf11439`) opened
[esp32-echo.ino](../fixtures/bench/esp32-echo.ino), built once for
`esp32:esp32:esp32`, reviewed all four regions on `/dev/ttyUSB0`
(CP2102 `10c4:ea60`, serial `0001`, USB `3-2`, no chip erase), and
started a live upload. After `.siflux-upload-v1/.writing` appeared and
`esptool` ran for four seconds under `unshare --kill-child=KILL`,
`SIGKILL` terminated the GUI process (`93592`). Within 0.5 s all three
`esptool` child processes exited and `/dev/ttyUSB0` was released.

Relaunching the release GUI with the same `SIFLUX_HOME` automatically
removed the staged binaries, `esptool` and `_MEIcohhGD` while keeping
only `.writing`. No port was opened and no upload was retried. The GUI
displayed **Upload interrupted** with the uncertain-firmware warning;
clicking **Acknowledge** removed `.siflux-upload-v1/`.

Recovery was then completed entirely through the GUI: reopen
`esp32-echo.ino`, rebuild for `ESP32 Dev Module`, re-review and approve
`/dev/ttyUSB0`, verify all four regions (`305,696` bytes in `22 s`),
and confirm the stage directory was removed and the port released.
A fresh GUI **Tools → Connect serial monitor…** session at 115200 baud
8N1 with TX enabled received `SiFlux ESP32 echo v1`, sent
`crash-rec-1501` with LF and displayed
`ESP32 #1 [14] crash-rec-1501` (`121 bytes · 0 omitted`). Manual
disconnect released `/dev/ttyUSB0`. Closing without acknowledging
remains covered by the widget test
`upload_recovery_waits_for_dialog_and_acknowledgement`. Physical AVR
crash recovery, storage failure and independent readback remain untested.

**Board settings on an ESP32-S3 · 2026-12-24, Linux x86-64.** The operator
connected an unwired board with an ESP32-S3-WROOM-1 (revision v0.2, 16 MB quad
flash, 8 MB embedded PSRAM) and a W5500 Ethernet chip through its built-in USB
(`303a:1001`). A temporary test built the
[settings sketch](../fixtures/bench/esp32s3-settings.ino) with the Rust engine,
and esptool 5.3.1 wrote the four regions of its manifest from the command line,
with the flash options that the app uses. It verified all of them in every run.
The sketch then reported over USB:

| Settings | PSRAM | Program room | Files | Serial on USB |
|---|---|---|---|---|
| OPI, 16 MB, `app3M_fat9M_16MB`, built-in USB, 2.6 MB program | 8 MB | 3 MB ×2 | FAT, 9.8 MB | Yes |
| Standard | None | 1.25 MB ×2 | SPIFFS, 1.3 MB | No |
| OPI, 16 MB, DIO, `fatflash`, built-in USB | 8 MB | 2 MB ×2 | FAT, 11.7 MB | Yes |
| QSPI, which this module does not have, built-in USB | None | 1.25 MB ×2 | SPIFFS, 1.3 MB | Yes |
| OPI, 8 MB, `default_8MB` | 8 MB | 3.2 MB ×2 | SPIFFS, 1.4 MB | No |
| OPI, `huge_app`, built-in USB | 8 MB | 3 MB | SPIFFS, 0.8 MB | Yes |

Each run with PSRAM wrote and read back 8,257,524 bytes without an error. Files
were written and read in all six, DIO was active only where it was picked, and
the W5500 answered. No cable was connected, so Ethernet traffic is untested. The
sketch always reports the 16 MB of the chip, also in builds for less. The flash
size of a build is known from its bootloader only. Afterwards the board got its
earlier flash contents back, verified by esptool. The approval, upload and serial
monitor of the app were not exercised.

- First run `desktop-f54979cdfbf09dbc522572d83cf70d5f`
- Source SHA-256 `0aa74549752aa67ab97ac60e0a70ab9952cc967231ebbe81ed40bc4dd426f5ea`
- Its application SHA-256 `842e9f036b135b5c563565b4afcc83eabc95eb79421ea9a8e96a2b5ab1e7fc75`

**Uploads over the built-in USB of an ESP32-S3 · 2026-12-24, Linux x86-64.** The
same board on USB 3-1, with the settings of its module and Serial on built-in USB.
A temporary program used the review, upload and serial monitor of the Rust engine:

| Case | Result |
|---|---|
| Settings sketch, 2.6 MB | Verified in 17 s. 8 MB PSRAM, 16 MB flash, files and W5500 as before |
| [Echo sketch](../fixtures/bench/esp32-echo.ino) over it | Verified in 5 s. A message with a Unicode letter came back |
| Firmware for ESP32-C3 or C6 | Stopped before writing: "The board has an ESP32-S3" |
| Firmware for ESP32, ESP32-S2, Uno or Leonardo | Refused in the review |
| Cancel after 8 s of writing | Uncertain. The next upload worked |
| Upload over a sketch that crashes, floods the port or hangs without interrupts | Verified, and the new sketch ran |

The board never left USB, so the reconnect was not needed. The GUI built and
uploaded a sketch, showed its output in the serial monitor, and warned after it was
closed during an upload. Afterwards the board got its earlier 16 MB back, verified
by esptool, and started its earlier program.

**Uploads to a Nano · 2026-12-25, Linux x86-64.** A Nano with a CH340 bridge
(`1a86:7523`, `ch341`) on USB 3-2. A temporary program used the review, upload and
serial monitor of the Rust engine with Arduino AVR 1.8.8 and AVRDUDE 8.0.0-arduino1:

| Case | Result |
|---|---|
| [Upload sketch](../fixtures/bench/nano-upload.ino) for ATmega328P | Verified 1,972 bytes in 3.4 s. The marker arrived at 115200 baud |
| The same for ATmega328P (Old Bootloader) | Verified too, although this board has the new bootloader. SiFlux used 115200 baud for every classic AVR board |
| [Echo sketch](../fixtures/bench/nano-echo.ino) for ATmega328P | Verified 3,604 bytes in 4.6 s. `hello 123` came back at 9600 baud. The operator saw the two short flashes and the pause |
| Upload sketch for ATmega328P, with the speed of each bootloader | Verified in 3.2 s. The marker arrived |
| The same for ATmega328P (Old Bootloader) | AVRDUDE got no answer at 57600 baud and stopped before writing |

The last two runs had the fix for the speed. No board with a bootloader for 57600 or
19200 baud was tested, and the GUI was not used.

- Upload sketch, HEX SHA-256 `094c4cf7cd11a8e995ea56e1d7923b468987cdbfceb67567d8ab6b2e2573e275`
- Echo sketch, HEX SHA-256 `a4438dcd689898b78a4b2e903512b6e8372dc552dfd65a2634dd976c967ccd60`

**First uploads to an ESP8266 · 2026-12-25, Linux x86-64.** A NodeMCU with an ESP-12E
module and an FT232R bridge (`0403:6001`, `ftdi_sio`) on USB 3-1, without wires. A
temporary program used the review, upload and serial monitor of the Rust engine with
Arduino-ESP8266 3.1.2 and its esptool 3.0 at 115200 baud:

| Case | Result |
|---|---|
| [Echo sketch](../fixtures/bench/esp8266-echo.ino) | Verified 271,088 bytes in 20 s. `hello µ 123` came back. The chip reported 4 MB flash. The operator saw the two short flashes and the pause |
| Upload with the board set to ESP32 | esptool 5.3.1 stopped before writing: "This chip is ESP8266, not ESP32" |
| Upload with the board set to Uno | AVRDUDE got no answer and stopped after 51 s |
| Cancel after 12 s of the next sketch | Uncertain. The next upload worked |
| [Files sketch](../fixtures/bench/esp8266-files.ino) | Verified 828,080 bytes in 70 s. The sketch read its 512 KB of padding back without an error, and wrote and read a file |
| Echo sketch with the settings of the generic module and the D1 mini | Verified in 20 s each. Serial worked both ways |

Afterwards the board got its earlier 4 MB back, verified by esptool. The GUI was not
used, and no D1 mini or bare module was tested.

- Echo sketch, flash SHA-256 `f043a81b46c3466197b5fb7adc8f21d0f22658cd90297b09e79b6cee4a5b3028`
- Files sketch, flash SHA-256 `694005bd92516cbe358c525e0756ef7c07d41263ce57c72289821a68629c6d51`

**Large uploads to a Mega 2560 · 2026-12-25, Linux x86-64.** A Mega 2560 with a
CH340 bridge (`1a86:7523`, `ch341`) on USB 3-1, without wires. A temporary program
used the review, upload and serial monitor of the Rust engine with Arduino AVR 1.8.8
and AVRDUDE 8.0.0-arduino1:

| Case | Result |
|---|---|
| [Upload sketch](../fixtures/bench/mega-upload.ino) | Verified 2,700 bytes in 2 s. The marker arrived |
| Upload with the board set to ATmega1280 | "The board did not answer. Nothing was written." after 51 s |
| [Full sketch](../fixtures/bench/mega-full.ino) with 75,000 words of padding | Verified 154,508 bytes in 80 s. The sketch found no error in the padding, and `hello µ 456` came back. The operator saw the two short flashes and the pause |
| Full sketch, limit of 120 s | Stopped by the limit, uncertain |
| Full sketch, limit that grows with the program | Verified 251,506 bytes in 130 s. No error in the padding, and serial worked both ways |

The GUI was not used.

- Full sketch, HEX SHA-256 `6c3f7fc3eae16e5bd915c2ee74fa3af4980bd743f61acdfe0dbaaceab531d0c2`

**Uno: uploads, serial and unplugging · 2026-12-25, Linux x86-64.** An Uno with a
CH340 bridge (`1a86:7523`, `ch341`) on USB 3-1, without wires. A temporary program used
the review, upload and serial monitor of the Rust engine with Arduino AVR 1.8.8 and
AVRDUDE 8.0.0-arduino1:

| Case | Result |
|---|---|
| [Upload sketch](../fixtures/bench/nano-upload.ino) of the Nano | Verified 1,972 bytes in 3.1 s. The marker arrived |
| [Full sketch](../fixtures/bench/uno-full.ino), all 32,256 bytes | Verified in 27 s. No error in the padding, and `hello µ 456` came back. Two more bytes are refused by the build |
| [Serial sketch](../fixtures/bench/uno-serial.ino) at 14 speeds from 300 to 2,000,000 baud | Text came back at each. 5,000 lines arrived complete at 115200, 500000 and 1000000 |
| The same at 230400, 460800 and 921600 baud | Nothing usable. An Uno cannot make these speeds |
| Board set to Mega 2560, Nano (Old Bootloader), NodeMCU or ESP32 | No answer, nothing written, after 2 to 6 s |
| Board set to Leonardo | Refused in the review |
| Port already open, or approval older than 30 s | Refused |
| Cancel at 45% of another sketch | Uncertain. The old sketch was gone. The next upload worked |
| Cable pulled while writing, and while verifying | Uncertain, no retry. The next upload worked |
| Cable pulled with the monitor open | Closed. Sending was refused |
| Approval from before the cable was pulled | Refused |

In the GUI an upload, the serial monitor, an upload with the monitor open and pulling
the cable during both worked. After closing SiFlux during an upload, the next start
showed **Upload interrupted**. The board then got its earlier flash back, compared byte
for byte.

These runs found that the port stayed chosen after a replug, that the monitor showed old
bytes and had no 250000 baud, and that one upload had two sizes. All are fixed. The
serial runs were repeated after that, and the cable was pulled three times in the GUI:

| Cable pulled | Result |
|---|---|
| With the monitor open | The status bar said so and the port was cleared. **Upload** asked for a port |
| During an upload | Uncertain, no retry, and the port was cleared. After choosing it again the upload was verified |
| While nothing ran | **Upload** refused the replugged board until its port was chosen again |

- Full sketch, HEX SHA-256 `8c265c3caf25c3c30faa2ddd7a6295042a12739a91e986e6ef4933949664621c`
- Serial sketch, HEX SHA-256 `e239f0eaf6db713bfd19ff559aef7d7085ef265c911426dcb25d379c39e92199`

**The AVR simulator against an Uno · 2026-12-25.** The same Uno and the simulator ran the
same programs and printed what they saw:

| Sketch | Same | Different (Uno, simulator) |
|---|---|---|
| [Chip](../fixtures/bench/uno-chip.ino) | 23 instructions with all operands and flags, 7 `float` results, 23 cycle counts from `digitalWrite` to `sin` | `delay(100)` in steps of 4 µs: 25001, 25002. 40 characters on serial: 852, 851. The 1.1 V reference: 220, 225 |
| [Pins](../fixtures/bench/uno-pins.ino) | Every pin, pull-up, interrupt, sleep, SPI and I2C result | PWM and `tone()` by up to 4 µs. 4 EEPROM writes: 13.3 ms, 13.6 ms. 1.024 s of watchdog: 1.054 s, 1.024 s. Waiting for 500 `millis()`: 498.7 ms, 500.7 ms, probably by when the wait began |
| [Capture](../fixtures/bench/uno-capture.ino) | Everything | |

- The watchdog, the EEPROM and the 1.1 V reference differ from chip to chip. The
  datasheet allows more than was measured.
- The first run differed in input capture, clock pins, the noise canceler, `ICR1` and SPI
  without a device. The simulator was changed to match, and the table shows the result.
- 30 s on the clock of the Uno took 29.9991 s.
- The [analog sketch](../fixtures/bench/uno-analog.ino) ran only on the Uno. Each analog
  input read 0 when low, 1023 when high and 1022 or 1023 with its pull-up.

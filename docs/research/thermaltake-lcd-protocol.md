# Thermaltake LCD protocol (264A:233C and 264A:233D)

Last updated: 2026-12-25. Nothing here is official.

Confidence labels:

- **Verified**: read from the connected hardware through Windows APIs.
- **Hardware-tested**: observed while Omni LCD was driving the LCD.
- **Third-party**: stated by another project; the number of sources is given.
- **Hypothesis** / **Unknown**.

> Hardware tests ran on one 233C (firmware reply `42`) and one 233D (firmware
> reply `46`). The owner watched both LCDs at the same time (2026-12-25):
> colours look right, and the round LCD showed the picture upside down in this
> installation. Omni LCD corrects that with an orientation setting per display.

## Sources

| Project | Device | License | Use in Omni LCD |
| --- | --- | --- | --- |
| [klatooine/th-linux-lcd](https://github.com/klatooine/th-linux-lcd) ([article](https://www.devsstuff.com/posts/th-linux-lcd)) | 233C, Linux/libusb | MIT | Protocol documentation |
| [maihacke/tt-display](https://github.com/maihacke/tt-display) | 233C, Windows/HID | MIT | Protocol documentation |
| [GregDuhamel/thermaltaked](https://github.com/GregDuhamel/thermaltaked) | 233D, Linux/hidraw | GPL-3.0 | README behaviour only, no code |
| [bekindpleaserewind/ttlcd](https://github.com/bekindpleaserewind/ttlcd) | 233D, Linux/libusb | GPL-3.0 | Protocol facts only, no code |
| [pcmx1/thermaltake-lcd-linux](https://github.com/pcmx1/thermaltake-lcd-linux) | 233D, 2328, 232A | MIT, see note | Protocol facts only, no code |
| [KaiserWerke/TowerLCD-Studio](https://github.com/KaiserWerke/TowerLCD-Studio) | 3.9" kit, Windows | GPL-3.0 | Found, not examined |
| [DailyDana/openaio-panel](https://github.com/DailyDana/openaio-panel) | 2328, Windows | MIT | Different protocol (report ID 0x02) |
| [itsmylife44/LcdFusion](https://github.com/itsmylife44/LcdFusion) | Other vendors | MIT | Not relevant: no 233C/233D support |

License note: the 233D driver in `thermaltake-lcd-linux` says that it was ported
from a GPL-3.0 project (JohnathanKong/Tower-500-LCD-Controller), so its MIT
label may not hold for that file. Omni LCD treats it as GPL.

Omni LCD's implementation was written from the protocol facts below. No source
code was copied from any of these projects.

## USB and HID layout

| Fact | 233C | 233D | Confidence |
| --- | --- | --- | --- |
| Manufacturer string | HKC OVERSEAS LIMITED | HKC OVERSEAS LIMITED | Verified |
| Product string | 2.1 inch Round TFT LCD Display Module-B | 3.9 inch Bar Type TFT LCD Display Module-B | Verified |
| USB serial number present | yes | yes | Verified |
| Usage page:usage, both interfaces | FF06:0001 | FF06:0001 | Verified |
| MI_00 input / output / feature | 441 / 441 / 0 B | 441 / 441 / 0 B | Verified |
| MI_01 input / output / feature | 17 / 1025 / 0 B | 17 / 1025 / 0 B | Verified |
| Shared open while TT RGB PLUS runs, without elevation | works | works | Verified |
| Picture | 480x480 | 480x128 | Third-party (2 / 3) |

Lengths are Windows values and include the leading report ID byte, which is 0
because the reports are unnumbered. MI_00 is the control interface and MI_01 the
frame interface (third-party, all sources). Omni LCD selects them by output report
length, not by interface number.

### Linux and Windows differences

- libusb sources write 440/1024 bytes. Windows needs 441/1025 with a leading 0.
- A Windows write must have the full report length, so the last packet is
  zero-padded.
- Windows opens the devices through the in-box HID driver. No Zadig/WinUSB
  driver is needed.

## Frame transfer (MI_01)

Offsets exclude the report ID.

| Bytes | Meaning | Confidence |
| --- | --- | --- |
| 0 | `08` | Third-party (4) |
| 1-2 | First packet: packet count. Others: packet index. | Third-party, see below |
| 3 | `80` in the first packet, otherwise `00` | Third-party (4) |
| 4-1023 | 1020 bytes of JPEG, zero-padded | Third-party (4) |

- There is no separate commit command. Third-party (4).
- **Conflict:** tt-display uses a 16-bit little-endian number. th-linux-lcd
  uses 8 bits and wraps the index at 21. Omni LCD uses 16 bits and limits a frame
  to 255 packets (260,100 bytes). Frames above 21 packets will show whether the
  wrapping matters.
- The device answers a frame with `08 81 ...`. Hardware-tested: every frame got
  exactly such a reply on both LCDs.
- Hardware-tested: 233C delays the reply so that frames cannot be sent faster
  than about one per 30 ms. Omni LCD uses the reply for pacing.
- Not reading the replies locks up the device. Third-party (1).
- The panel returns to its own screen after a few seconds without a frame.
  Third-party (1), 233D.

### JPEG

- Baseline, 4:4:4 chroma. Other subsampling corrupts the picture. Third-party
  (th-linux-lcd; two others also encode 4:4:4).
- Maximum size: Unknown. Hardware-tested: 138 KB (233C) and 39 KB (233D) frames
  are answered normally.

## Control commands (MI_00)

Layout: `CMD 01 00 80 ARG 00...`

| Command | Meaning | Confidence | In Omni LCD |
| --- | --- | --- | --- |
| `85` | Serial query, ASCII from byte 4 | Hardware-tested | yes |
| `87` | Firmware query, one byte at offset 4 | Hardware-tested reply, meaning third-party | yes |
| `82` | Status. On 233C bytes 4-5 are the coolant temperature, LE, 0.01 °C. On 233D they are constant (`64 32`), meaning unknown | Hardware-tested, plausible values | yes |
| `12` + 0..100 | Backlight, not kept across power cycles | Third-party (3) | yes |
| `1B 08` | Stream mode. tt-display needs it, th-linux-lcd does not mention it | Third-party (1), conflicting | opt-in |
| `81`, `84` | Vendor start-up queries, meaning unknown | Unknown | no |
| `FF` | Reset and USB re-enumeration | Third-party (1) | **never** |
| `0A`, `0B`, `14` | Upload to standby/boot flash | Third-party (1) | **never** |

The allowed commands are a closed enum in `protocol.rs`. A unit test keeps the
forbidden opcodes out.

## Safety: LCD and cooling

- The only 264A devices on the test machine are the two LCDs. There is no
  Thermaltake fan controller such as `264A:232B` on USB. Verified.
- So TT RGB PLUS has no known USB path to fan or pump speed here. Hypothesis:
  the pump and fans are controlled by the motherboard.
- With TT RGB PLUS closed, the coolant reading stayed at 30.24-30.34 °C during
  the light-load LCD tests. Behaviour under sustained CPU load is not tested.
- TT RGB PLUS writes to the same interfaces. `omni-lcd-cli` refuses to send
  anything while it is running.

## Open questions

1. Is every pattern visible and free of corruption, including frames above 21
   packets?
2. Is `1B 08` needed after a cold boot? Both LCDs answer frames without it
   after TT RGB PLUS has been closed.
3. Native orientation of both panels.
4. Maximum JPEG size.
5. Does a reply mean "received", "decoded" or "displayed"?
6. Behaviour after sleep/resume and reconnects.

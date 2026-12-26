<p align="center"><img src="web/icon.svg" width="88" alt="Omni LCD Controller icon"></p>
<h1 align="center">Omni LCD Controller</h1>
<p align="center"><b>Your hardware. Your pixels.</b><br>
A lightweight, open-source controller for the small LCD screens of PC coolers and cases,
on Windows. Currently for two Thermaltake displays.</p>

> [!NOTE]
> Omni LCD Controller, or Omni LCD for short, is an early version. It has been tested on one computer with the two
> displays listed below.

## The problem

Thermaltake coolers and cases come with small LCD screens, but the only official
way to use them is TT RGB PLUS. On the test computer it took **578 MB of memory
and about 18% of a processor core** just to play two animations.

Omni LCD talks to the screens directly over USB and does the same job with a small
fraction of that:

| Two displays, animations with sensor values | Omni LCD | TT RGB PLUS |
| --- | --- | --- |
| Memory | 60 MB | 578 MB |
| Processor, one core | 11% | about 18% |

The two programs played different animations, so treat this as an indication.
The Omni LCD window needs a few hundred MB
more, but only while it is open. Without sensor values Omni LCD needs less: see
[the measurements](docs/benchmarks/initial-hardware-results.md).

## Features

- **Dashboard** with live previews, processor, memory, graphics card and coolant
  readings.
- **PNG, JPEG, BMP, GIF and WebP**, a different one on every display.
- **Crop and position**: fit, fill, stretch, nine positions, or drag and zoom in
  the preview. Turn, mirror and set the background color.
- **Sensors over the picture** in ready-made arrangements: the whole display, rows,
  columns, quarters or diagonals. Choose the value and color of every section, the
  text size, numbers, bars or dials, solid, transparent or acrylic text, and a background color. Everything is fitted for you, also on the
  round display.
- **Profiles** for all displays together, such as *Work* and *Gaming*. Switch with one
  click in the window or next to the clock, or let a profile start by itself while a
  game or another program runs.
- **Changes show on the display at once**, and *Undo* takes them back.
- **Upside down or sideways displays**: tell Omni LCD how each one is mounted.
- **Live pictures from other programs**, for example a Three.js scene on the CPU
  cooler, through a [local API](docs/API.md). Off until you turn it on.
- **Stays out of the way**: an icon next to the clock, optional start with Windows,
  automatic reconnection.

Omni LCD has its own window and sends nothing to the internet. It opens no network
port unless you turn on the local API, which only this computer can reach.

## Supported displays

| Display | USB ID | Resolution | Measured |
| --- | --- | --- | --- |
| 2.1" round LCD (CPU cooler) | 264A:233C | 480x480 | 30 FPS, about 34 at most |
| 3.9" LCD panel (external) | 264A:233D | 480x128 | 30 FPS, 60 with simple pictures |

Very detailed pictures are slower on the round display. Other Thermaltake
displays are not supported yet, and neither are those of other manufacturers. See
*Add a display* in the program,
[how to get your display supported](docs/ADD_A_DISPLAY.md), and the
[list of known displays](devices/README.md) with their technical data.

## Install

1. Download `omni-lcd-...-setup.exe` from the **Releases** page and start it. It can
   also set Omni LCD to start with Windows. If Omni LCD is running, the installer asks
   before it closes it.
2. Close TT RGB PLUS. Both programs cannot control the same displays at once.
3. Start Omni LCD. Close the window whenever you like; the displays keep running.
4. Choose a display, then an arrangement of sensors and a picture. Changes show at
   once and are saved by themselves.

If you used TTPal, the earlier name of this program, the installer removes it. Your
settings and media are kept.

No driver and no administrator rights are needed. To use Omni LCD without installing
it, unpack the ZIP file anywhere and start `omni-lcd.exe`. The program is not signed, so Windows may show a warning at the first start. Compare the
SHA-256 checksum on the release page if you want to be sure about the file.

Settings and media are stored in `%LOCALAPPDATA%\Omni LCD Controller`. Remove Omni LCD in the Windows
settings under *Installed apps*; it asks whether to delete that folder too. For the
ZIP version, turn off *Launch with Windows*, exit Omni LCD from its tray icon, and
delete the program and the folder.

## Technology

| Part | Used |
| --- | --- |
| Language | Rust, one native program |
| Displays | USB HID through `hidapi` and the standard Windows driver |
| Pictures | `image`, `jpeg-encoder`, `ab_glyph` |
| Window | [Tauri 2](https://tauri.app) with plain HTML, CSS and JavaScript |
| Local API | `axum`, only running while it is turned on |
| Sensors | Windows functions, NVIDIA NVML, and the coolant sensor of the round display |

## Build

You need [Rust](https://rustup.rs) and the *Desktop development with C++* workload
of the Visual Studio Build Tools.

```
cargo build --release
target\release\omni-lcd.exe
```

Before a change is committed, these should pass:

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`omni-lcd-cli.exe` is a command-line tool for tests and measurements; start it with
`--help`.

### Release a new version

1. Change `version` in `Cargo.toml`, run `cargo check`, and commit.
2. Tag the commit with the same version and push the tag:

```
git tag v0.1.0
git push origin v0.1.0
```

GitHub Actions then tests and builds that version, and publishes a release with
the installers, the ZIP file and their checksums. It signs the installer for the update
function with the secret `UPDATE_SIGNING_KEY`; see `scripts/sign.mjs`. `scripts/package.sh` creates the
same files on your computer; it needs Git Bash, Python and
[Inno Setup 6](https://jrsoftware.org/isinfo.php).

## CPU temperature

Install `omni-lcd-cpu-temperature-…-setup.exe` from the same release. It needs
administrator rights and adds two things:

- [PawnIO](https://pawnio.eu), the signed driver that Libre Hardware Monitor and Fan
  Control use as well. It replaced WinRing0, which Microsoft Defender reports as
  vulnerable.
- A small service that reads the temperature once per second and publishes only that
  number. It accepts no commands. Omni LCD itself keeps running without administrator
  rights.

It supports AMD Ryzen and Intel Core processors.

**Games:** FACEIT Anti-Cheat
[blocks PawnIO](https://support.faceit.com/hc/en-us/articles/360014237259--Forbidden-driver-error-message-and-blocked-drivers),
and Battlefield 6 was reported to close while a program reads through it. Other
anti-cheat programs, such as Riot Vanguard, are not tested. If a game objects, remove
*Omni LCD CPU temperature* and *PawnIO* in the Windows settings under Installed apps.

## Updates

Omni LCD asks GitHub once a day whether there is a newer version, and shows
**Update now**. The button downloads the installer, checks its signature, installs it,
and starts the program again. Your settings stay. Nothing is installed without the
button, and you can turn the daily check off in the settings. The portable version and
*Omni LCD CPU temperature* are updated by hand.

## Limitations

- CPU temperature needs a kernel driver on Windows, so it is a separate, optional
  download; see [CPU temperature](#cpu-temperature).
- Graphics card readings need an NVIDIA card; only the first one is read.
- Omni LCD does not control pumps, fans or RGB lighting.
- Long or very detailed animations that do not fit in the cache use more processor
  time. The limit is in the settings.

## Troubleshooting

| Problem | Solution |
| --- | --- |
| "In use by TT RGB PLUS" | Exit TT RGB PLUS from its tray icon. Omni LCD connects by itself. |
| The window does not open | Install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2). Windows 11 already contains it. |
| The picture is upside down | Change *How the display is mounted* on the display's page. |
| Display not found | *Diagnostics*, then *Search for displays*. |
| Reporting a problem | *Diagnostics*, then *Save report*. It contains no file names or serial numbers. |

## Contributing

Issues and pull requests are welcome. Reports about other displays are especially
useful; [this guide](docs/ADD_A_DISPLAY.md) lists what to include. Please do not send unknown commands to a
display to see what happens: some of them write to its flash memory. The known
protocol is described in [the research notes](docs/research/thermaltake-lcd-protocol.md).

## Support

Omni LCD is completely free and open source. If it saved you from frustrating
manufacturer software, consider [buying me a coffee](https://ko-fi.com/skirov).
Your support helps keep development going.

## License

[MIT](LICENSE). See also the [third-party notices](THIRD_PARTY_NOTICES.md).

Omni LCD is an independent, unofficial open-source project. It is not affiliated
with, endorsed by, or sponsored by Thermaltake. Thermaltake and related product
names belong to their respective owners.

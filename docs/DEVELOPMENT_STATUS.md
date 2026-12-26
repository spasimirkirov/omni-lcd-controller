# Development status

Up to 0.1.0-alpha.4 the program was called TTPal. 0.1.0-alpha.5 closes and removes it,
and takes over its settings, media and automatic start (`config::adopt_old_data`,
`autostart::adopt_old`, `shell::quit_old`, `CurStepChanged` in the installer). Programs
that use the API must send `X-Omni-LCD-Lease` instead of `X-TTPal-Lease`.
`scripts/test-installer.ps1` checks the update on GitHub for every release.

## Milestone 0 - Research and verification: done, except cooling under load

- Researched public implementations and licenses, and enumerated both LCDs. See
  [the protocol notes](research/thermaltake-lcd-protocol.md).
- Coolant temperature stayed stable with TT RGB PLUS closed at light load.
  Sustained CPU load is not tested.

## Milestone 1 - Hardware prototype: done

Implemented:

- `src/devices/`: passive discovery, driver trait, Thermaltake protocol/driver.
- `src/encoder.rs`, `src/patterns.rs`: 4:4:4 JPEG, test patterns, animation.
- `src/benchmark.rs`: fixed schedule, drops late frames, stops after 5
  consecutive failures.
- `src/bin/omni-lcd-cli.rs`: `devices`, `inspect`, `test-pattern`, `image`,
  `benchmark` (alias `animate`).

Tests performed (2026-12-25):

- 11 unit tests, clippy with warnings denied, and formatting pass.
- `devices` lists both LCDs with correct report lengths.
- Sending is refused while TT RGB PLUS runs.
- TT RGB PLUS baseline: 578 MB working set, about 18% of one CPU core (5 s sample).

- With TT RGB PLUS closed, both LCDs answered every frame of all test patterns.
- 60 s at 30 FPS on both LCDs: no failed or dropped simple frames, 7.1 MB working
  set, 0.55% machine CPU. See [the results](benchmarks/initial-hardware-results.md).

- Panel alone: 60 s at 60 FPS with simple frames, 3600 of 3600 answered.
- The owner watched both LCDs at the same time: colours look right; the round LCD
  is mounted upside down, which the 180 degree orientation setting corrects (confirmed by the owner).

Not tested: `--stream-mode`; `--brightness`; unplugging the real USB device;
sleep/resume.

## Milestone 2 - Core media engine: done

Implemented:

- `src/media/`: PNG, JPEG (with EXIF orientation), BMP, GIF and animated WebP;
  fit, fill, stretch, centre crop, manual position, rotation, flips, background.
- `src/player.rs`: one worker thread per display with looping, pause, speed, FPS
  limit, frame skipping and reconnection with 1-10 s delays.
- CLI command `play` (alias `image`), and `examples/make_test_gif.rs`.

Tests performed (2026-12-25): 30 unit tests, clippy and formatting pass. On both
LCDs at once, 60-frame animations at 25 FPS; every sent frame was answered:

| Media | 233C / 233D | CPU, one core | Memory |
| --- | --- | --- | --- |
| GIF 480x480, 12 s | 24.96 / 25.04 FPS | 3.9% | 6.7 MB |
| GIF 1280x720, fill, 12 s | 24.96 / 25.04 FPS | 9.5% | 7.7 MB |
| Same, cache disabled, 10 s | 24.88 / 24.98 FPS | 42% | 15.4 MB |
| Animated WebP, rotated 90 degrees, 8 s | 24.86 / 24.98 FPS | 5.8% | 7.2 MB |
| GIF at double speed, limit 60 FPS, 8 s | 33.81 / 49.84 FPS | 4.1% | 7.0 MB |

These are simple generated pictures; detailed media costs more. The visible
result of these runs is not confirmed yet. Reconnection is tested only with a
simulated display.

## Milestone 3 - Desktop application: usable

- Tray icon, single instance, start with Windows, settings with atomic writes and
  a schema version, USB arrival notifications, reconnection, log rotation.
- Tauri 2 window at the owner's request, instead of egui from the specification.
  The page calls the program directly, without a server. The
  egui window and a version for the browser are in the history.
- The window only exists while it is open. Closing it ends all WebView2 processes;
  while it is open they take several hundred MB.
- `OMNI_LCD_DATA_DIR` starts a separate copy with its own data, for tests.
- Dashboard, display pages grouped by kind, live preview,
  cropping with the mouse, orientation per display, media library.

Checked in the window: adding files, refusing broken ones, preview, texts, export,
all pages, closing and reopening, refusing to open other sites. Checked with the
same page in Chrome and both LCDs: cropping. Changing, pausing and restoring from the
Tauri window were checked on both LCDs too.

Start with Windows was seen working after a sign-in, with both displays found.

Not tested: unplugging a display, sleep and resume.

## Profiles: usable

- `src/scenes.rs`. A profile in the window is a `Scene` in the code: what every display
  shows. How a display is mounted belongs to the display and is the same in all of them.
- One profile is always in use, and changes are saved in it. The first start after an
  update makes one called *Default* from the current settings. Older versions ignore the
  new entries of the file and show what was in use last.
- A profile can list programs. While one of them runs, the profile is shown, and the
  earlier one returns after it, also when Omni LCD was restarted in between. A choice by
  hand stays until the next program starts.
- Only the names in the Windows process list are read, every 5 seconds, together with the
  check for TT RGB PLUS. The programs are not opened, because anti-cheat software could
  object. The running program counts, not the window in front, so the displays do not
  change when the user looks at something else during a game.

Checked in the window without the LCDs: creating, refusing a used name, adding a program,
switching by hand, and switching for a stand-in program and back. The last one was checked
on both LCDs too: they stayed connected and played on. Not tested: the menu next to the
clock, a real game. Once the window did not answer for about 12 seconds while a game
covered it; this did not happen again without the game, and the cause is not known.

## Milestone 4 - Sensors: usable

- CPU load, memory, NVIDIA GPU (NVML) and coolant, read once per second and only
  while something shows them.
- `src/overlay.rs`: 11 arrangements with up to 4 sections, as numbers, bars or
  dials. The largest size that fits every section is computed, inside the circle on
  the round display. Freely placed texts were removed at the owner's request; their
  sensors and colors move to the closest arrangement.
- Changes go to the display at once, without restarting the animation unless the
  picture itself changes, and are saved shortly after the last one. Checked on both
  LCDs, with undo. The preview for a display that is not connected is not tested.
- CPU temperature needs a kernel driver. The optional service `omni-lcd-sensor` reads it
  through PawnIO and publishes one number in shared memory that others can only read;
  it takes no input. It has its own installer, so the program needs no administrator
  rights. Tested on a Ryzen 7 9800X3D: 52 to 59 °C idle, 75 °C under load. Not tested:
  Intel, a restart of the computer, games with anti-cheat programs.
- Without the service the value is N/A. Reading it from AIDA64 was removed at the
  owner's request, because that program had to run all the time. The AMD
  Ryzen Master SDK is no option: it needs a signed agreement and administrator rights.
- The values can be transparent, or acrylic: the picture shows through the letters,
  blurred and tinted. Sections can have a background color with transparency.
- 30 s with both LCDs, a GIF and texts on each, panel closed: 10.9% of one core,
  59.9 MB working set. With 4 dials and 4 bars instead of one text on each: 15.7% and
  60.8 MB (20 s), over the 50 MB target. Up to 17% of one core is about 1% of a
  processor with 16 threads. Most of it is JPEG encoding: 2.2 ms for a round picture.
- Most of that memory was left over from starting up and from the window. It now goes
  back to Windows 10 s after the window closes. With two simulated displays, animations
  and 4 dials on each, that lowers the working set from 40-45 MB to 9-13 MB at the same
  frame rates; the running program went from 64 to 11 MB and stayed there. Not measured
  yet: the new version on both LCDs.

## Milestone 5 - Local API: usable

- `src/leases.rs`, `src/app/api.rs`, described in [API.md](API.md): HTTP and
  WebSocket on 127.0.0.1, off by default, one token per program, chosen displays,
  leases with priorities. Any action of the user ends a lease.
- Tokens are stored as SHA-256 only. Web pages need an address set by the user;
  other origins and host names are refused.
- Examples in JavaScript (Three.js, live) and Python.

Checked on both LCDs (2026-12-25) with the release build:

- Refused as intended: no or wrong token, foreign page, token of another page,
  display without permission, second program, wrong lease, broken and oversized
  pictures, too many requests.
- The profile returned after release, expiry, a lost stream, *Play* in the window
  and removed access. Omni LCD exits normally during a stream.
- Three.js in Chrome to the round LCD: 30 FPS sent for 20 s with the page in the
  background. With a GIF on the panel and the window open: 13.8% of one core, 75 MB.
  With very detailed pictures: 25.3%.

Differences from the specification: `/status` and `/capabilities` are part of
`GET /devices/{id}`; the format and size of a stream are not negotiated, because
every picture is decoded and encoded again for safety; `restore_previous` is always
on. Priorities per program are stored but not adjustable in the window. Idle
connections are not limited. Long streams are not tested.

## Installer: usable

- `installer/omni-lcd.iss` (Inno Setup 6), per user, no administrator rights. It asks
  before it closes a running Omni LCD, has a box for starting with Windows, and keeps
  the current choice on updates. Removal keeps settings and media unless asked.
- `omni-lcd.exe --quit` ends the running instance normally and waits for it.
- Checked by hand: answering No and Yes, closing a version without `--quit`,
  updating, ticking and clearing the box, removal. Not signed.

## Audit before 0.1.0-alpha.3

- `cargo audit`: no known vulnerabilities. One notice: `ttf-parser`, used by
  `ab_glyph`, is no longer maintained. It only reads the Segoe UI font of Windows.
- Fixed: an unreadable settings file is kept instead of being overwritten, a crash
  while playing is reported in the window, an unplugged display no longer fills the
  log, and a failed update of the window cannot swallow the next command.
- Releases are built without write access to the repository, and actions are pinned
  to exact versions.

## Updates: usable

- Checked on 2026-12-25: an installed older version found 0.1.0-alpha.6, installed it
  with *Update now* and started again within seconds, with the same settings.
- `src/app/update.rs` reads the list of versions from GitHub with WinHTTP and offers
  newer ones. The installer must have a valid Ed25519 signature (minisign format) with
  its own file name, so an older or foreign file is refused.
- The private key is a secret of the repository, used only by the job that publishes;
  the owner has a copy outside the repository. Without it, installed programs cannot
  be updated any more.

## Next

- Milestone 6: a run of several days with animations and texts. The program ran for 4
  hours without warnings; the displays showed no texts during the measurements.

## Decisions

- One crate with a library and two programs, no workspace.
- One driver with two profiles, because both LCDs share the protocol.
- Report lengths select the interface; device IDs come from the USB instance ID,
  so identical models stay distinct.
- The first pass of an animation decodes while playing and keeps the encoded JPEG
  frames, up to 16 MB per display. Larger animations are decoded on every pass.
- GIF delays of 10 ms or less play at 100 ms, as in browsers.
- An unchanged picture is sent only once per second, to keep the LCD from
  returning to its own screen.
- Flash and reset commands do not exist in the code.

## Needs owner approval or input

- Making the repository public, and code signing after that.

# TTPal

Your hardware. Your pixels.

A lightweight, open-source LCD controller for Thermaltake devices on Windows.

**Status: early prototype.** Only a command-line tool exists. It plays pictures
and animations on both LCDs. See
[docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md).

## Target devices

| Device | USB ID | Status |
| --- | --- | --- |
| 2.1" round LCD, 480x480 | 264A:233C | Works (one unit tested) |
| 3.9" LCD panel, 480x128 | 264A:233D | Works (one unit tested) |

## Build

Requires Rust and the MSVC build tools.

```
cargo build --release
target\release\ttpal-cli.exe devices
target\release\ttpal-cli.exe play --all --file animation.gif --scaling fill
```

`play` accepts PNG, JPEG, BMP, GIF and WebP; `play --help` lists scaling,
rotation, flips, speed and the other options.

Close TT RGB PLUS before using any command that sends data to an LCD.

## License

[MIT](LICENSE). See also [third-party notices](THIRD_PARTY_NOTICES.md).

TTPal is an independent, unofficial open-source project. It is not affiliated
with, endorsed by, or sponsored by Thermaltake. Thermaltake and related product
names belong to their respective owners.

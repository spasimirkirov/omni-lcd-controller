# TTPal

Your hardware. Your pixels.

A lightweight, open-source LCD controller for Thermaltake devices on Windows.

**Status: early prototype.** Only a command-line tool exists. Both LCDs
accept frames, but the visible result is not confirmed yet. See
[docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md).

## Target devices

| Device | USB ID | Status |
| --- | --- | --- |
| 2.1" round LCD, 480x480 | 264A:233C | Accepts frames, visual check pending |
| 3.9" LCD panel, 480x128 | 264A:233D | Accepts frames, visual check pending |

## Build

Requires Rust and the MSVC build tools.

```
cargo build --release
target\release\ttpal-cli.exe devices
```

Close TT RGB PLUS before using any command that sends data to an LCD.

## License

[MIT](LICENSE). See also [third-party notices](THIRD_PARTY_NOTICES.md).

TTPal is an independent, unofficial open-source project. It is not affiliated
with, endorsed by, or sponsored by Thermaltake. Thermaltake and related product
names belong to their respective owners.

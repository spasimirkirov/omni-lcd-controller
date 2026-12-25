# Third-party notices

## Protocol research

Omni LCD contains no code from the projects listed in
[docs/research/thermaltake-lcd-protocol.md](docs/research/thermaltake-lcd-protocol.md).
Thanks to their authors for documenting the protocol.

## Direct dependencies

| Crate | Version | License |
| --- | --- | --- |
| ab_glyph | 0.2.33 | Apache-2.0 |
| anyhow | 1.0.105 | MIT OR Apache-2.0 |
| clap | 4.6.10 | MIT OR Apache-2.0 |
| ctrlc | 3.5.4 | MIT OR Apache-2.0 |
| hidapi | 2.6.7 | MIT |
| image | 0.25.10 | MIT OR Apache-2.0 |
| jpeg-encoder | 0.7.1 | (MIT OR Apache-2.0) AND IJG |
| log | 0.4.35 | MIT OR Apache-2.0 |
| minisign-verify | 0.3.2 | MIT |
| semver | 1.0.28 | MIT OR Apache-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| tauri | 2.13.1 | Apache-2.0 OR MIT |
| thiserror | 2.0.24 | MIT OR Apache-2.0 |
| windows-registry | 0.101.0 | MIT OR Apache-2.0 |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 |

Every release contains `THIRD_PARTY_LICENSES.txt` with the full license texts of all
packages. `scripts/third_party_licenses.py` creates it.

## CPU temperature installer

- [PawnIO](https://pawnio.eu) 2.2.0 by namazso: the official, unmodified installer, which
  may be redistributed.
- `AMDFamily17.bin` and `IntelMSR.bin` from
  [PawnIO.Modules 0.2.12](https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12),
  unmodified, under the GNU LGPL 2.1. The text is in `third_party/pawnio/COPYING`.

## Included in Tauri

Tauri also brings in a few packages under the Mozilla Public License 2.0, such as
`cssparser` and `selectors`. They are used unmodified; their source code is
available on [crates.io](https://crates.io).

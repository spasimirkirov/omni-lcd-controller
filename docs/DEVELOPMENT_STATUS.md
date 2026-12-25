# Development status

## Milestone 0 - Research and verification: done, except cooling under load

- Researched public implementations and licenses, and enumerated both LCDs. See
  [the protocol notes](research/thermaltake-lcd-protocol.md).
- Coolant temperature stayed stable with TT RGB PLUS closed at light load.
  Sustained CPU load is not tested.

## Milestone 1 - Hardware prototype: transfer works, visual check pending

Implemented:

- `src/devices/`: passive discovery, driver trait, Thermaltake protocol/driver.
- `src/encoder.rs`, `src/patterns.rs`: 4:4:4 JPEG, test patterns, animation.
- `src/benchmark.rs`: fixed schedule, drops late frames, stops after 5
  consecutive failures.
- `src/bin/ttpal-cli.rs`: `devices`, `inspect`, `test-pattern`, `image`,
  `benchmark` (alias `animate`).

Tests performed (2026-12-25):

- 11 unit tests, clippy with warnings denied, and formatting pass.
- `devices` lists both LCDs with correct report lengths.
- Sending is refused while TT RGB PLUS runs.
- TT RGB PLUS baseline: 578 MB working set, about 18% of one CPU core (5 s sample).

- With TT RGB PLUS closed, both LCDs answered every frame of all test patterns.
- 60 s at 30 FPS on both LCDs: no failed or dropped simple frames, 7.1 MB working
  set, 0.55% machine CPU. See [the results](benchmarks/initial-hardware-results.md).

Not tested: visible colours, orientation and corruption; `image`; `--stream-mode`;
`--brightness`; USB reconnect; sleep/resume.

Remaining:

- Owner confirms what the LCDs actually show.
- 60 s run of the 233D panel at 60 FPS, and each LCD benchmarked alone.

## Decisions

- One crate with a library and a CLI binary, no workspace.
- One driver with two profiles, because both LCDs share the protocol.
- Report lengths select the interface; device IDs come from the USB instance ID,
  so identical models stay distinct.
- Flash and reset commands do not exist in the code.

## Needs owner approval or input

- Commit email address before the repository becomes public.
- Ko-fi username and GitHub repository URL.

# Development status

## Milestone 0 - Research and verification: done, except cooling confirmation

- Researched public implementations and licenses, and enumerated both LCDs. See
  [the protocol notes](research/thermaltake-lcd-protocol.md).
- Cooling independence is likely but not yet confirmed.

## Milestone 1 - Hardware prototype: code ready, NOT tested on hardware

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

Not tested: every command that sends data to an LCD.

Remaining:

- Close TT RGB PLUS, then test each LCD alone and both together.
- Benchmarks at 5-60 FPS; write `docs/benchmarks/initial-hardware-results.md`.

## Decisions

- One crate with a library and a CLI binary, no workspace.
- One driver with two profiles, because both LCDs share the protocol.
- Report lengths select the interface; device IDs come from the USB instance ID,
  so identical models stay distinct.
- Flash and reset commands do not exist in the code.

## Needs owner approval or input

- Closing TT RGB PLUS for the hardware tests.
- Commit email address before the repository becomes public.
- Ko-fi username and GitHub repository URL.

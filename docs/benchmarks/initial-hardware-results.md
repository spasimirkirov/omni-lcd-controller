# Initial hardware results

Measured on 2026-12-25 with `ttpal-cli` 0.1.0-alpha.1 (release build), Windows 11,
Ryzen 7 9800X3D, TT RGB PLUS closed. JPEG quality 85, 4:4:4. Every frame is
rendered and encoded live. Both LCDs were streaming at the same time.

FPS is the **host-side rate of frames answered by the device**. It is not a
measurement of visible screen updates.

## Sweep, simple frames, 5 s per step

| Target FPS | 233C round | 233D panel | Failed |
| --- | --- | --- | --- |
| 5-25 | on target, 0 dropped | on target, 0 dropped | 0 |
| 30 | 30.00, 0 dropped | 30.00, 0 dropped | 0 |
| 40 | 34.23, 28 dropped | 40.00, 0 dropped | 0 |
| 50 | 34.33, 78 dropped | 50.00, 0 dropped | 0 |
| 60 | 34.29, 128 dropped | 60.00, 0 dropped | 0 |

The round LCD answers at most one frame per ~30 ms. "Dropped" means that the
host skipped a time slot; no frame was lost in transfer.

## 60 s at 30 FPS

| Frames | LCD | JPEG p50 | FPS | Replies | Failed | Dropped | Transfer p50 | Interval p95 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Simple | 233C | 11 KB | 30.00 | 1800 | 0 | 0 | 2.70 ms | 33.98 ms |
| Simple | 233D | 3 KB | 30.00 | 1800 | 0 | 0 | 0.97 ms | 33.90 ms |
| Complex | 233C | 137 KB | 22.79 | 1368 | 0 | 432 | 33.72 ms | 49.04 ms |
| Complex | 233D | 38 KB | 30.00 | 1800 | 0 | 0 | 9.52 ms | 33.87 ms |

"Complex" is random noise, a worst case that real media rarely reaches.
Transfer takes about 0.25 ms per 1020-byte packet, so large JPEGs lower the
frame rate of the round LCD.

| Run | CPU, one core | CPU, machine | Working set |
| --- | --- | --- | --- |
| Simple | 8.80% | 0.550% | 7.1 MB |
| Complex | 12.36% | 0.772% | 6.8 MB |

## Each LCD alone

| LCD | Frames | Target | Duration | FPS | Replies | Failed | Dropped | CPU, one core |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 233D | Simple | 60 FPS | 60 s | 60.00 | 3600 | 0 | 0 | 3.28% |
| 233C | Complex | 30 FPS | 15 s | 22.80 | 343 | 0 | 108 | 10.34% |

The round LCD is just as fast alone (22.80 FPS) as with both streaming (22.79 FPS), so
the limit is the LCD's own transfer rate, not the shared USB bus.

For comparison, TT RGB PLUS used 578 MB and about 18% of one core (5 s sample)
while playing GIFs with overlays. The workloads differ, so this is only an
indication.

## Limitations

- The sweep steps were 5 s, not 60 s. The 60 s run of the panel at 60 FPS used
  simple frames only.
- The owner approved the visible result; there is no camera-based measurement.

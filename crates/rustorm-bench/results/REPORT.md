# rustorm-gui (egui) against rustorm-gpui (GPUI)

The two desktop front ends of rustorm, measured on the same synthetic configs, window and script. Every number comes from `results.json`.

## Verdicts

- **Cold start.** 100 hosts: no winner, the gap is within the run-to-run spread (egui 363, gpui 370 ms, gpui/egui 1.02). 1,000 hosts: no winner, the gap is within the run-to-run spread (egui 451, gpui 432 ms, gpui/egui 0.96). 10,000 hosts: gpui is lower (egui 18,527, gpui 17,985 ms, gpui/egui 0.97).
- **Scroll frame CPU.** 100 hosts: no winner, the gap is within the run-to-run spread (egui 3.60, gpui 3.87 ms, gpui/egui 1.07). 1,000 hosts: gpui is lower (egui 29.99, gpui 4.78 ms, gpui/egui 0.16). 10,000 hosts: gpui is lower (egui 414.84, gpui 9.28 ms, gpui/egui 0.02).
- **Filter latency.** 100 hosts: egui is lower (egui 31.9, gpui 48.6 ms, gpui/egui 1.52). 1,000 hosts: no winner, the gap is within the run-to-run spread (egui 46.8, gpui 50.3 ms, gpui/egui 1.07). 10,000 hosts: gpui is lower (egui 169.5, gpui 49.4 ms, gpui/egui 0.29).
- **Peak RSS.** 100 hosts: gpui is lower (egui 116.3, gpui 112.2 MiB, gpui/egui 0.97). 1,000 hosts: gpui is lower (egui 165.4, gpui 116.2 MiB, gpui/egui 0.70). 10,000 hosts: gpui is lower (egui 602.3, gpui 380.7 MiB, gpui/egui 0.63).
- **Idle CPU.** 100 hosts: egui is lower (egui 0.05, gpui 0.39 % of one core, gpui/egui 8.24). 1,000 hosts: egui is lower (egui 0.05, gpui 0.42 % of one core, gpui/egui 8.77). 10,000 hosts: egui is lower (egui 0.04, gpui 0.37 % of one core, gpui/egui 9.04).
- **Binary size.** gpui is smaller (egui 18.5, gpui 10.9 MiB, gpui/egui 0.59).

Lower is better for every figure. A toolkit leads when the gap between the median runs is wider than the interquartile range of either toolkit's runs and nine pairs in ten agree on its sign.

## Findings

- **`rustorm-gui` lays out every host row on every frame.** `App::table` in `crates/rustorm-gui/src/app.rs` calls
  `body.row` in a loop over every host that passes the filter, so a frame costs more as the config grows. `rustorm-gpui` uses
  GPUI's `uniform_list`, which lays out only the rows on screen. egui offers the same through `TableBody::rows`. Scroll
  frame CPU and filter latency on the larger configs measure that choice more than they measure egui.
- **Opening a large config is slow in both.** On the largest config, a profile of both binaries puts nearly all of a
  cold start in `Workspace::cleanup_report` in `crates/rustorm-core/src/cleanup.rs`, which runs when a config opens.
  That code is shared, so cold start there says little about the toolkits.

The benchmark measures both as they are.

## Method

Both release binaries open the same synthetic ssh config in a 1280x800 window and run the same script. They run in
pairs, one egui and one gpui run back to back, and the toolkit that goes first alternates. Both therefore meet the same
machine load. Each scenario needs 10 valid pairs on each fixture, and cold start needs 20.
A run has 60 seconds before it is stopped and its entry is invalid.

- **Cold start** runs from process start to the first frame on the display.
- **Scroll frame CPU** is main-thread CPU time per frame over 300 scroll frames a run (50 on 10,000 hosts). It covers input handling,
  layout, text, tessellation or painting, and command submission.
- **Filter latency** runs from posting a key to the display time of the frame that shows its result, over 22 keys a
  run. Each key waits until the one before it shows.
- **Peak RSS** and **idle CPU** come from a run that loads the config and then rests.

Percentiles pool the samples of every run. "Lowest run" and "highest run" are the extremes of the single runs' medians.
Where a run yields one sample, as for cold start, memory and idle CPU, p95 is at or next to the highest run.
[The benchmark's README](../README.md) defines every measuring point.

## What the two share

| Part | Where it is |
| :--- | :--- |
| Config parsing, host rows, filtering, conflict, combine and cleanup logic, window state | Shared: `rustorm-core` and `rustorm_ui::app` |
| Benchmark script and clocks | Shared: `rustorm_ui::bench` |
| Drawing and layout | Written per toolkit |
| Focus and Tab order, shortcuts and menus | Written per toolkit |
| Scrolling and text editing | Written per toolkit |

A difference here is a difference between the toolkits and between the two front ends written on them, not between the
toolkits alone.

## Limits

- The results hold for this machine, its display and these two versions of the toolkits. Nothing here covers Linux or
  Windows.
- A different scroll script runs on 10,000 hosts, so compare the toolkits at that size, not its scroll figures with
  those of the smaller configs.
- Other programs, mostly file indexing at the start, ran during the matrix. Pairing exposes both toolkits to them, and
  the run ranges show what is left. The results hold the load average of each pair, but not which programs caused it.
- egui paints its first frame into a hidden window and then shows it. gpui shows the window and then draws. Cold start
  counts the first frame that reaches the display for both. The submitted figure counts egui's hidden frame, so it does
  not compare like with like.
- egui draws as soon as a key arrives. gpui waits for the display's next refresh. Filter latency includes that wait, and
  it moves in steps of the refresh interval.
- Frame CPU leaves out work on other threads, which the all-threads table includes, and GPU time, which no table
  includes.
- macOS picks the core and its clock speed. At one frame per refresh the cores run below full speed, so frame CPU is
  higher than it would be under sustained load.
- The script asks for a frame at every refresh while it scrolls. Frames a toolkit could skip are not measured.
- Keys and wheel events start inside the app, so no figure includes the keyboard or the window server's delivery.
- Login probes are off in both.

## Cold start

![Cold start on 100 hosts](charts/cold-start-100.svg)

![Cold start on 1,000 hosts](charts/cold-start-1000.svg)

![Cold start on 10,000 hosts](charts/cold-start-10000.svg)

In ms. Each chart has its own scale.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 363 | 383 | 326 | 401 |
| 100 | gpui | 370 | 395 | 357 | 427 |
| 100 | gpui/egui | 1.02 | 1.03 | | |
| 1,000 | egui | 451 | 488 | 408 | 493 |
| 1,000 | gpui | 432 | 462 | 412 | 467 |
| 1,000 | gpui/egui | 0.96 | 0.95 | | |
| 10,000 | egui | 18,527 | 18,798 | 18,190 | 19,055 |
| 10,000 | gpui | 17,985 | 18,183 | 17,751 | 18,186 |
| 10,000 | gpui/egui | 0.97 | 0.97 | | |

## Scroll frame CPU

![Scroll frame CPU on 100 hosts](charts/scroll-frame-cpu-100.svg)

![Scroll frame CPU on 1,000 hosts](charts/scroll-frame-cpu-1000.svg)

![Scroll frame CPU on 10,000 hosts](charts/scroll-frame-cpu-10000.svg)

In ms. Each chart has its own scale.

| Hosts | Toolkit | p50 | p95 | p99 | max | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | egui | 3.60 | 4.85 | 6.03 | 9.10 | 3.20 | 4.31 |
| 100 | gpui | 3.87 | 4.97 | 5.60 | 9.82 | 3.31 | 4.46 |
| 100 | gpui/egui | 1.07 | 1.02 | 0.93 | 1.08 | | |
| 1,000 | egui | 29.99 | 35.29 | 36.30 | 37.62 | 28.62 | 31.82 |
| 1,000 | gpui | 4.78 | 5.70 | 6.19 | 7.25 | 4.38 | 5.06 |
| 1,000 | gpui/egui | 0.16 | 0.16 | 0.17 | 0.19 | | |
| 10,000 | egui | 414.84 | 434.40 | 441.36 | 443.27 | 394.46 | 427.69 |
| 10,000 | gpui | 9.28 | 10.34 | 10.69 | 11.01 | 8.69 | 9.66 |
| 10,000 | gpui/egui | 0.02 | 0.02 | 0.02 | 0.02 | | |

## Filter latency

![Filter latency on 100 hosts](charts/filter-latency-100.svg)

![Filter latency on 1,000 hosts](charts/filter-latency-1000.svg)

![Filter latency on 10,000 hosts](charts/filter-latency-10000.svg)

In ms. Each chart has its own scale.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 31.9 | 60.0 | 29.2 | 34.4 |
| 100 | gpui | 48.6 | 57.2 | 47.3 | 50.8 |
| 100 | gpui/egui | 1.52 | 0.95 | | |
| 1,000 | egui | 46.8 | 72.4 | 44.1 | 50.6 |
| 1,000 | gpui | 50.3 | 79.4 | 44.8 | 79.6 |
| 1,000 | gpui/egui | 1.07 | 1.10 | | |
| 10,000 | egui | 169.5 | 573.8 | 163.8 | 174.4 |
| 10,000 | gpui | 49.4 | 57.0 | 46.5 | 51.0 |
| 10,000 | gpui/egui | 0.29 | 0.10 | | |

## Peak RSS

![Peak RSS on 100 hosts](charts/peak-rss-100.svg)

![Peak RSS on 1,000 hosts](charts/peak-rss-1000.svg)

![Peak RSS on 10,000 hosts](charts/peak-rss-10000.svg)

In MiB. Each chart has its own scale.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 116.3 | 117.5 | 115.8 | 117.5 |
| 100 | gpui | 112.2 | 112.9 | 111.5 | 112.9 |
| 100 | gpui/egui | 0.97 | 0.96 | | |
| 1,000 | egui | 165.4 | 166.9 | 162.8 | 166.9 |
| 1,000 | gpui | 116.2 | 116.6 | 115.5 | 116.6 |
| 1,000 | gpui/egui | 0.70 | 0.70 | | |
| 10,000 | egui | 602.3 | 606.9 | 599.2 | 606.9 |
| 10,000 | gpui | 380.7 | 383.5 | 374.6 | 383.5 |
| 10,000 | gpui/egui | 0.63 | 0.63 | | |

## Idle CPU

![Idle CPU on 100 hosts](charts/idle-cpu-100.svg)

![Idle CPU on 1,000 hosts](charts/idle-cpu-1000.svg)

![Idle CPU on 10,000 hosts](charts/idle-cpu-10000.svg)

In % of one core. Each chart has its own scale.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 0.05 | 0.05 | 0.04 | 0.05 |
| 100 | gpui | 0.39 | 0.41 | 0.36 | 0.41 |
| 100 | gpui/egui | 8.24 | 8.10 | | |
| 1,000 | egui | 0.05 | 0.05 | 0.04 | 0.05 |
| 1,000 | gpui | 0.42 | 0.47 | 0.38 | 0.47 |
| 1,000 | gpui/egui | 8.77 | 8.75 | | |
| 10,000 | egui | 0.04 | 0.04 | 0.04 | 0.04 |
| 10,000 | gpui | 0.37 | 0.42 | 0.34 | 0.42 |
| 10,000 | gpui/egui | 9.04 | 9.68 | | |

## Binary size

![Binary size per toolkit](charts/binary-size.svg)

| Toolkit | Bytes | MiB |
| :--- | ---: | ---: |
| egui | 19,421,280 | 18.5 |
| gpui | 11,409,216 | 10.9 |
| gpui/egui | 0.59 | 0.59 |

## Supporting figures

These come from the same runs. Process CPU is read outside the app, from the kernel's account of the finished process.

### Cold start, submitted

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 293 | 308 | 223 | 320 |
| 100 | gpui | 316 | 349 | 251 | 373 |
| 100 | gpui/egui | 1.08 | 1.13 | | |
| 1,000 | egui | 387 | 408 | 324 | 412 |
| 1,000 | gpui | 375 | 389 | 308 | 422 |
| 1,000 | gpui/egui | 0.97 | 0.95 | | |
| 10,000 | egui | 18,241 | 18,467 | 17,867 | 18,662 |
| 10,000 | gpui | 17,916 | 18,112 | 17,690 | 18,135 |
| 10,000 | gpui/egui | 0.98 | 0.98 | | |

### Scroll frame CPU, all threads

In ms.

| Hosts | Toolkit | p50 | p95 | p99 | max | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | egui | 4.13 | 5.49 | 6.58 | 9.77 | 3.67 | 4.86 |
| 100 | gpui | 4.21 | 5.36 | 5.99 | 10.07 | 3.60 | 4.81 |
| 100 | gpui/egui | 1.02 | 0.98 | 0.91 | 1.03 | | |
| 1,000 | egui | 30.57 | 35.94 | 37.06 | 38.39 | 29.16 | 32.42 |
| 1,000 | gpui | 5.12 | 6.07 | 6.54 | 7.68 | 4.71 | 5.41 |
| 1,000 | gpui/egui | 0.17 | 0.17 | 0.18 | 0.20 | | |
| 10,000 | egui | 415.50 | 435.04 | 441.98 | 444.07 | 394.97 | 428.41 |
| 10,000 | gpui | 9.63 | 10.69 | 11.04 | 11.32 | 8.99 | 10.04 |
| 10,000 | gpui/egui | 0.02 | 0.02 | 0.02 | 0.03 | | |

### Mean time between scroll frames

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 16.68 | 16.74 | 16.67 | 16.74 |
| 100 | gpui | 16.68 | 16.68 | 16.67 | 16.68 |
| 100 | gpui/egui | 1.00 | 1.00 | | |
| 1,000 | egui | 30.42 | 31.89 | 29.53 | 31.89 |
| 1,000 | gpui | 16.68 | 16.70 | 16.67 | 16.70 |
| 1,000 | gpui/egui | 0.55 | 0.52 | | |
| 10,000 | egui | 409.71 | 428.33 | 395.88 | 428.33 |
| 10,000 | gpui | 16.68 | 16.70 | 16.66 | 16.70 |
| 10,000 | gpui/egui | 0.04 | 0.04 | | |

### Filter latency, submitted

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 4.7 | 29.0 | 3.4 | 5.8 |
| 100 | gpui | 10.6 | 17.6 | 9.7 | 11.9 |
| 100 | gpui/egui | 2.26 | 0.61 | | |
| 1,000 | egui | 19.3 | 46.6 | 16.2 | 21.7 |
| 1,000 | gpui | 12.3 | 25.7 | 10.0 | 19.4 |
| 1,000 | gpui/egui | 0.64 | 0.55 | | |
| 10,000 | egui | 144.6 | 548.8 | 135.6 | 155.5 |
| 10,000 | gpui | 17.4 | 25.7 | 15.3 | 20.5 |
| 10,000 | gpui/egui | 0.12 | 0.05 | | |

### Peak footprint

In MiB.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 57.0 | 58.2 | 56.5 | 58.2 |
| 100 | gpui | 59.5 | 60.1 | 58.8 | 60.1 |
| 100 | gpui/egui | 1.04 | 1.03 | | |
| 1,000 | egui | 106.3 | 107.7 | 103.6 | 107.7 |
| 1,000 | gpui | 63.5 | 63.9 | 62.8 | 63.9 |
| 1,000 | gpui/egui | 0.60 | 0.59 | | |
| 10,000 | egui | 543.0 | 547.2 | 540.3 | 547.2 |
| 10,000 | gpui | 328.3 | 331.1 | 322.2 | 331.1 |
| 10,000 | gpui/egui | 0.60 | 0.61 | | |

### Process CPU over a cold start

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 222 | 230 | 216 | 236 |
| 100 | gpui | 231 | 243 | 227 | 251 |
| 100 | gpui/egui | 1.04 | 1.05 | | |
| 1,000 | egui | 367 | 400 | 343 | 403 |
| 1,000 | gpui | 319 | 327 | 309 | 332 |
| 1,000 | gpui/egui | 0.87 | 0.82 | | |
| 10,000 | egui | 18,381 | 18,574 | 18,148 | 18,653 |
| 10,000 | gpui | 17,748 | 17,946 | 17,497 | 17,948 |
| 10,000 | gpui/egui | 0.97 | 0.97 | | |

### Process CPU over a scroll run

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 1,873 | 2,066 | 1,722 | 2,066 |
| 100 | gpui | 1,965 | 2,147 | 1,765 | 2,147 |
| 100 | gpui/egui | 1.05 | 1.04 | | |
| 1,000 | egui | 12,179 | 12,751 | 11,902 | 12,751 |
| 1,000 | gpui | 2,374 | 2,452 | 2,297 | 2,452 |
| 1,000 | gpui/egui | 0.19 | 0.19 | | |
| 10,000 | egui | 44,139 | 45,259 | 43,118 | 45,259 |
| 10,000 | gpui | 19,091 | 19,223 | 18,933 | 19,223 |
| 10,000 | gpui/egui | 0.43 | 0.42 | | |

### Process CPU over a filter run

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 783 | 836 | 695 | 836 |
| 100 | gpui | 818 | 839 | 792 | 839 |
| 100 | gpui/egui | 1.04 | 1.00 | | |
| 1,000 | egui | 2,506 | 2,589 | 2,402 | 2,589 |
| 1,000 | gpui | 984 | 1,100 | 926 | 1,100 |
| 1,000 | gpui/egui | 0.39 | 0.43 | | |
| 10,000 | egui | 29,223 | 30,134 | 28,425 | 30,134 |
| 10,000 | gpui | 18,881 | 19,041 | 18,695 | 19,041 |
| 10,000 | gpui/egui | 0.65 | 0.63 | | |

### Process CPU over an idle run

In ms.

| Hosts | Toolkit | p50 | p95 | Lowest run | Highest run |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | egui | 418 | 442 | 405 | 442 |
| 100 | gpui | 537 | 561 | 514 | 561 |
| 100 | gpui/egui | 1.29 | 1.27 | | |
| 1,000 | egui | 1,398 | 1,501 | 1,355 | 1,501 |
| 1,000 | gpui | 666 | 686 | 639 | 686 |
| 1,000 | gpui/egui | 0.48 | 0.46 | | |
| 10,000 | egui | 19,773 | 19,861 | 19,582 | 19,861 |
| 10,000 | gpui | 18,386 | 19,013 | 18,318 | 19,013 |
| 10,000 | gpui/egui | 0.93 | 0.96 | | |

## Runs

| Hosts | Scenario | Status | Valid pairs | Discarded pairs | Scroll frames | Commit | Reasons |
| ---: | :--- | :--- | ---: | ---: | ---: | :--- | :--- |
| 100 | cold-start | valid | 20 | 0 |  | `8993fe4` | none |
| 100 | scroll | valid | 10 | 0 | 300 | `8993fe4` | none |
| 100 | filter | valid | 10 | 0 |  | `8993fe4` | none |
| 100 | idle | valid | 10 | 0 |  | `8993fe4` | none |
| 1,000 | cold-start | valid | 20 | 0 |  | `8993fe4` | none |
| 1,000 | scroll | valid | 10 | 0 | 300 | `8993fe4` | none |
| 1,000 | filter | valid | 10 | 0 |  | `8993fe4` | none |
| 1,000 | idle | valid | 10 | 0 |  | `8993fe4` | none |
| 10,000 | cold-start | valid | 20 | 0 |  | `8993fe4` | none |
| 10,000 | scroll | valid | 10 | 0 | 50 | `93e8b72` | none |
| 10,000 | filter | valid | 10 | 0 |  | `8993fe4` | none |
| 10,000 | idle | valid | 10 | 0 |  | `8993fe4` | none |
| 10,000 | scroll, first try | invalid | 0 | 1 | | `8993fe4` | egui: timed out after 60 s; 0 of 10 pairs are valid |

A first try is an entry whose script did not fit the time limit. It gave no figure. The entry that replaces it uses a shorter script for both toolkits. Its binaries come from a later commit, which also changes how a login probe reads a dropped connection and how the Combine dialog expands a typed path. A scroll run makes no probe and never opens that dialog, so neither change runs while it is measured.

## Machine

| Item | Value |
| :--- | :--- |
| Model | Mac14,12 |
| CPU | Apple M2 Pro, 12 cores |
| Memory | 32 GiB |
| OS | macOS 27.2.1 (26B131) |
| Power | Now drawing from 'AC Power' |
| Display | 60 Hz, scale 1 |
| Window | 1280x800 |
| Commit | `8993fe4387f4ecde94fc519fb99f761b87cc637c` |
| Rerun commit | `93e8b72ef849ed9705eed8a60240ad51004813e0` for scroll on 10,000 hosts |
| Toolchain | rustc 1.100.1 (20ddd0171 2026-11-25) |
| Toolkits | egui 0.36.2, eframe 0.36.2, gpui 0.2.2 |
| Started | 2026-12-16T01:30:53Z |
| Duration | 52 minutes |
| Load average over the pairs | lowest 4.9, median 8.2, highest 30.2 |
| Idle CPU of the machine | 52.8% before, 64.2% after |
| Fixture seed | 20260915 |

The working tree held uncommitted files under `crates/` when the matrix started: the report scripts and the README. The binaries were built before that, from a clean tree at the commit above.

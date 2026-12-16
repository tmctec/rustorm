# rustorm-bench

Compares `rustorm-gui` (egui) with `rustorm-gpui` (GPUI) on the same synthetic
configs, window and script. The benchmark runs on macOS. The fixture generator
runs everywhere.

```
make test-bench    # fixtures and validity rules, no window
make bench-smoke   # 2 pairs per scenario on 100 hosts, then a forced mismatch and a forced timeout
make bench         # the full matrix into results/results.json; opens windows for about 45 minutes
make bench-report  # results/REPORT.md and its charts from the results file
make bench-check   # recomputes every number in the report from the raw runs
```

The matrix takes the keyboard each time a window opens. It waits for 30 seconds
without input before each pair, and a run during which a key, the mouse or the
trackpad is used does not count.

## What runs

`rustorm-bench` starts the release binaries in pairs, one egui and one gpui run
back to back, and swaps which goes first from pair to pair. Both runs of a pair
therefore meet the same machine load. Each app gets an empty environment whose
`HOME` is the fixture, so it reads no real `~/.ssh` and has no ssh agent. Login
probes are off, and a run that makes one is invalid.

| Scenario | Script |
| --- | --- |
| `cold-start` | Stops at the first frame on the display. |
| `scroll` | 50 warm-up and 300 measured frames, one 40-point wheel event each, turning round every 25. A table of 5,000 hosts or more gets 10 and 50. |
| `filter` | Types 22 keys into the global filter, each after the one before it shows. |
| `idle` | Rests 2 seconds, then measures 10 seconds without input. |

Scenarios other than `cold-start` first draw for one second.

Fixtures hold 100, 1,000 and 10,000 host definitions. One in twenty repeats a
host of another file with another address. The files form an Include tree two
levels deep. The same size and seed give the same bytes.

## What each figure measures

The script, the clocks and the report are one piece of code,
`rustorm_ui::bench`. Each front end calls it at two points.

| Point | egui | gpui |
| --- | --- | --- |
| Frame begins | `raw_input_hook`, before egui reads the input | `on_next_frame`, from the display link, before the window draws |
| Interface holds the new state | After `App::show` | Same call as frame begin: the draw that follows reads the state as it is there |

| Figure | Definition |
| --- | --- |
| Cold start | From just before the runner spawns the process to the first drawable on the display. |
| Cold start, submitted | The same start to the moment the main thread has handed over its first frame. |
| Frame CPU | Main-thread CPU time from one frame's begin to the next: event handling, state, layout, text shaping, painting or tessellation, command encoding and submission. |
| Frame CPU, all threads | The same interval on the process clock, which adds Metal's and the toolkit's worker threads. |
| Filter latency | From posting the key event to the display time of the first drawable that holds the new text and rows. |
| Filter latency, submitted | From posting the key event to the moment the main thread has handed that frame over. |
| Idle CPU | CPU time of all threads over the 10 seconds, as a percentage of one core. |
| Peak RSS | `ru_maxrss` from `wait4`, over an idle run. |
| Peak footprint | The kernel's lifetime maximum of the physical footprint, which includes GPU memory. |
| Process CPU | User plus system time from `wait4`, over the whole run, startup included. |

Display times come from `MTLDrawable.presentedTime`. Both toolkits draw through
`CAMetalLayer`, so one hook on `nextDrawable` serves both.

Process CPU is read by the runner, outside the app. A run whose own clock
differs from it by more than 10% plus 50 ms is invalid.

## Where the two are not identical

- **First frame.** eframe paints its first frame while the window is hidden and
  shows the window afterward. gpui shows the window and then draws. Cold start
  counts the first drawable that reaches the display in both, which is when a
  user first sees content. The submitted figure counts the hidden frame for
  egui, so it is not a like-for-like comparison.
- **Frame pacing.** eframe draws as soon as an event wakes its loop. gpui draws
  on the next tick of the display link. The wait is part of filter latency and
  costs no CPU time.
- **Drawables.** wgpu's latency setting of 2 and gpui's drawable count of 3 are
  the toolkits' own choices. They affect filter latency.
- **Work off the main thread.** Metal's driver and completion threads do not
  appear in frame CPU. The all-threads figure includes them. GPU time appears in
  neither.
- **Every scroll frame is drawn.** The script asks both for a frame at each
  refresh, so the frame CPU figures say nothing about frames a toolkit could
  skip.

## What invalidates a run

- The app crashes, exits with an error, prints no report or passes its 60-second
  limit.
- The window is covered or loses the keyboard. macOS can slow drawing in a
  covered window.
- Someone uses the keyboard, mouse or trackpad during the run.
- The build is not a release build, the window is not 1280x800, or the script
  did not run to its end.
- The runs of a pair differ in fixture, host count, file count, scenario, window
  size, scale or refresh rate.

A disturbed pair is discarded with its reason and tried again, up to three times
the wanted number of pairs. Any other failure makes the whole entry `invalid`.
An invalid pair or entry holds reasons and no figures.

## Limits

- CPU time depends on core type and clock speed, which macOS chooses. At one
  frame per refresh the cores run well below full speed, so frame CPU is higher
  than it would be under full load.
- Key and wheel events start inside the app. Filter latency leaves out the
  keyboard and the window server's event delivery.
- Both binaries carry the benchmark code, and it counts toward binary size.
- Cold start runs with the binary in the file cache.

#!/usr/bin/env python3
"""Writes REPORT.md and its charts from a results file.

usage: report.py RESULTS.json OUT_DIR

Standard library only. check_report.py verifies the output against the raw
runs without using this file.
"""

import json
import statistics
import sys
from pathlib import Path

KITS = ("egui", "gpui")
MIB = 1024 * 1024

# key, scenario, title, unit, scale, digits, statistics
HEADLINE = [
    ("cold_start", "cold-start", "Cold start", "ms", 1, 0, ("p50", "p95")),
    ("scroll_frame_cpu", "scroll", "Scroll frame CPU", "ms", 1e-3, 2, ("p50", "p95", "p99", "max")),
    ("filter_latency", "filter", "Filter latency", "ms", 1, 1, ("p50", "p95")),
    ("peak_rss", "idle", "Peak RSS", "MiB", 1 / MIB, 1, ("p50", "p95")),
    ("idle_cpu", "idle", "Idle CPU", "% of one core", 1, 2, ("p50", "p95")),
]
SUPPORT = [
    ("cold_start_submitted", "cold-start", "Cold start, submitted", "ms", 1, 0, ("p50", "p95")),
    ("scroll_frame_process_cpu", "scroll", "Scroll frame CPU, all threads", "ms", 1e-3, 2, ("p50", "p95", "p99", "max")),
    ("scroll_frame_wall_mean", "scroll", "Mean time between scroll frames", "ms", 1, 2, ("p50", "p95")),
    ("filter_latency_submitted", "filter", "Filter latency, submitted", "ms", 1, 1, ("p50", "p95")),
    ("peak_footprint", "idle", "Peak footprint", "MiB", 1 / MIB, 1, ("p50", "p95")),
    ("process_cpu_outside", "cold-start", "Process CPU over a cold start", "ms", 1, 0, ("p50", "p95")),
    ("process_cpu_outside", "scroll", "Process CPU over a scroll run", "ms", 1, 0, ("p50", "p95")),
    ("process_cpu_outside", "filter", "Process CPU over a filter run", "ms", 1, 0, ("p50", "p95")),
    ("process_cpu_outside", "idle", "Process CPU over an idle run", "ms", 1, 0, ("p50", "p95")),
]

def method(d):
    m = d["method"]
    scroll, keys = {}, 0
    for p in d["pairs"]:
        if p["valid"]:
            if p["scenario"] == "scroll":
                scroll[p["fixture_hosts"]] = len(p["runs"]["egui"]["report"]["frame_cpu_us"])
            keys = max(keys, *(len(r["report"]["latency_ms"]) for r in p["runs"].values()))
    w, h = m["window"]
    most = max(scroll.values())
    frames = f"{most} scroll frames a run" + "".join(
        f" ({n} on {num(hosts, 0)} hosts)" for hosts, n in sorted(scroll.items()) if n != most
    )
    return f"""## Method

Both release binaries open the same synthetic ssh config in a {w:.0f}x{h:.0f} window and run the same script. They run in
pairs, one egui and one gpui run back to back, and the toolkit that goes first alternates. Both therefore meet the same
machine load. Each scenario needs {m["pairs"]} valid pairs on each fixture, and cold start needs {m["cold_start_pairs"]}.
A run has {m["timeout_secs"]} seconds before it is stopped and its entry is invalid.

- **Cold start** runs from process start to the first frame on the display.
- **Scroll frame CPU** is main-thread CPU time per frame over {frames}. It covers input handling,
  layout, text, tessellation or painting, and command submission.
- **Filter latency** runs from posting a key to the display time of the frame that shows its result, over {keys} keys a
  run. Each key waits until the one before it shows.
- **Peak RSS** and **idle CPU** come from a run that loads the config and then rests.

Percentiles pool the samples of every run. "Lowest run" and "highest run" are the extremes of the single runs' medians.
Where a run yields one sample, as for cold start, memory and idle CPU, p95 is at or next to the highest run.
[The benchmark's README](../README.md) defines every measuring point.
"""


SHARED = """## What the two share

| Part | Where it is |
| :--- | :--- |
| Config parsing, host rows, filtering, conflict, combine and cleanup logic, window state | Shared: `rustorm-core` and `rustorm_ui::app` |
| Benchmark script and clocks | Shared: `rustorm_ui::bench` |
| Drawing and layout | Written per toolkit |
| Focus and Tab order, shortcuts and menus | Written per toolkit |
| Scrolling and text editing | Written per toolkit |

A difference here is a difference between the toolkits and between the two front ends written on them, not between the
toolkits alone.
"""

FINDINGS = """## Findings

- **`rustorm-gui` lays out every host row on every frame.** `App::table` in `crates/rustorm-gui/src/app.rs` calls
  `body.row` in a loop over every host that passes the filter, so a frame costs more as the config grows. `rustorm-gpui` uses
  GPUI's `uniform_list`, which lays out only the rows on screen. egui offers the same through `TableBody::rows`. Scroll
  frame CPU and filter latency on the larger configs measure that choice more than they measure egui.
- **Opening a large config is slow in both.** On the largest config, a profile of both binaries puts nearly all of a
  cold start in `Workspace::cleanup_report` in `crates/rustorm-core/src/cleanup.rs`, which runs when a config opens.
  That code is shared, so cold start there says little about the toolkits.

The benchmark measures both as they are.
"""

LIMITS = """## Limits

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
"""

SAMPLES = {
    "cold_start": lambda r: [r["report"]["cold_start_ms"]],
    "scroll_frame_cpu": lambda r: r["report"]["frame_cpu_us"],
    "filter_latency": lambda r: r["report"]["latency_ms"],
    "peak_rss": lambda r: [r["outside"]["peak_rss_bytes"]],
    "idle_cpu": lambda r: [r["report"]["idle_cpu_percent"]],
}


def num(x, digits):
    return f"{x:,.{digits}f}"


class Results:
    def __init__(self, path):
        self.doc = json.loads(Path(path).read_text())
        self.sizes = sorted({e["fixture_hosts"] for e in self.doc["entries"]})

    def entry(self, hosts, scenario):
        return next(
            (e for e in self.doc["entries"] if (e["fixture_hosts"], e["scenario"]) == (hosts, scenario)), None
        )

    def metric(self, hosts, scenario, key):
        e = self.entry(hosts, scenario)
        return e["metrics"][key] if e and e["status"] == "valid" else None

    def run_medians(self, hosts, scenario, key):
        """Per toolkit, the median of each valid run, in pair order."""
        pairs = [
            p for p in self.doc["pairs"] if p["valid"] and (p["fixture_hosts"], p["scenario"]) == (hosts, scenario)
        ]
        return {k: [statistics.median(SAMPLES[key](p["runs"][k])) for p in pairs] for k in KITS}

    def verdict(self, hosts, scenario, key):
        """The toolkit that leads, or None when the gap is within the
        spread: the gap between the median runs must exceed the wider
        interquartile range, and nine pairs in ten must agree on its sign."""
        runs = self.run_medians(hosts, scenario, key)
        e, g = runs["egui"], runs["gpui"]
        gap = statistics.median(g) - statistics.median(e)
        spread = max(iqr(e), iqr(g))
        same = sum((b - a) * gap > 0 for a, b in zip(e, g))
        if abs(gap) <= spread or same < 0.9 * len(e):
            return None
        return "gpui" if gap < 0 else "egui"


def scroll_frames(d, e):
    if e["scenario"] != "scroll":
        return ""
    for p in d["pairs"]:
        if p["valid"] and (p["fixture_hosts"], p["scenario"]) == (e["fixture_hosts"], "scroll"):
            return len(p["runs"]["egui"]["report"]["frame_cpu_us"])
    return ""


def iqr(v):
    q = statistics.quantiles(v, n=4, method="inclusive")
    return q[2] - q[0]


def table(res, spec):
    key, scenario, _, unit, scale, digits, stats = spec
    out = [
        f"| Hosts | Toolkit | {' | '.join(stats)} | Lowest run | Highest run |",
        f"| ---: | :--- |{' ---: |' * (len(stats) + 2)}",
    ]
    for hosts in res.sizes:
        m = res.metric(hosts, scenario, key)
        if m is None:
            out.append(f"| {num(hosts, 0)} | invalid |{' |' * (len(stats) + 2)}")
            continue
        for k in KITS:
            cells = [num(m[k][s] * scale, digits) for s in (*stats, "run_low", "run_high")]
            out.append(f"| {num(hosts, 0)} | {k} | {' | '.join(cells)} |")
        ratios = [num(m["gpui"][s] / m["egui"][s], 2) if m["egui"][s] else "n/a" for s in stats]
        out.append(f"| {num(hosts, 0)} | gpui/egui | {' | '.join(ratios)} | | |")
    return "\n".join(out)


def nice_step(top):
    for e in range(-3, 9):
        for m in (1, 2, 5):
            if top / (m * 10**e) <= 5:
                return m * 10**e
    raise ValueError(top)


SVG_STYLE = """<style>
svg{--surface:#ffffff;--ink:#191919;--soft:#666666;--grid:#e6e6e6;--egui:#257de0;--gpui:#f47230}
@media (prefers-color-scheme:dark){svg{--surface:#191919;--ink:#efefef;--soft:#9c9c9c;--grid:#383838;--egui:#338ced;--gpui:#e76624}}
text{font:13px system-ui,sans-serif;fill:var(--ink)}.s{fill:var(--soft)}
</style>"""


def chart(groups, unit, digits, title, style=SVG_STYLE):
    """One bar per toolkit in each group, its length the pooled median, and
    one dot per run. `groups` is [(label, {kit: (median, [runs])})]."""
    left, right, top, width = 104, 84, 40, 760
    bar, row, gap = 14, 24, 18
    plot = width - left - right
    height = top + len(groups) * (2 * row + gap) + 26
    peak = max(x for _, g in groups for med, runs in g.values() for x in (med, *runs))
    step = nice_step(peak)
    ticks = [step * i for i in range(int(peak / step + 0.999999) + 1)]
    x = lambda v: left + plot * v / ticks[-1]
    td = max(0, min(3, -int(f"{step:e}".split("e")[1])))
    many = any(len(runs) > 1 for _, g in groups for _, runs in g.values())
    key = "bar: median, dot: one run, " if many else ""
    o = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" role="img" aria-label="{title}">',
        style,
        f'<rect width="{width}" height="{height}" fill="var(--surface)"/>' if style else "",
    ]
    for i, k in enumerate(KITS):
        o.append(f'<rect x="{left + i * 70}" y="10" width="12" height="12" rx="3" fill="var(--{k})"/>')
        o.append(f'<text x="{left + i * 70 + 18}" y="21">{k}</text>')
    o.append(f'<text class="s" x="{left + 150}" y="21">{key}{unit}</text>')
    bottom = height - 26
    for t in ticks:
        o.append(f'<line x1="{x(t):.1f}" x2="{x(t):.1f}" y1="{top - 6}" y2="{bottom}" stroke="var(--grid)"/>')
        o.append(f'<text class="s" x="{x(t):.1f}" y="{height - 8}" text-anchor="middle">{num(t, td)}</text>')
    y = top
    for label, g in groups:
        o.append(f'<text x="{left - 12}" y="{y + row + 4}" text-anchor="end">{label}</text>')
        for k in KITS:
            med, runs = g[k]
            w, c = x(med) - left, y + row / 2
            r = min(4, w)
            o.append(
                f'<g class="m" tabindex="0" data-tip="{label}, {k}: median {num(med, digits)} {unit}, '
                f'runs {num(min(runs), digits)} to {num(max(runs), digits)}">'
                f'<rect x="{left}" y="{y}" width="{plot + right}" height="{row}" fill="transparent"/>'
                f'<path d="M{left} {c - bar / 2}h{w - r:.1f}a{r:.1f} {r:.1f} 0 0 1 {r:.1f} {r:.1f}v{bar - 2 * r:.1f}'
                f'a{r:.1f} {r:.1f} 0 0 1 -{r:.1f} {r:.1f}h-{w - r:.1f}z" fill="var(--{k})"/>'
            )
            if len(runs) > 1:
                for v in runs:
                    o.append(f'<circle cx="{x(v):.1f}" cy="{c}" r="4" fill="var(--{k})" stroke="var(--surface)" stroke-width="2"/>')
            o.append(f'<text x="{max(x(med), *(x(v) for v in runs)) + 9:.1f}" y="{c + 4.5}">{num(med, digits)}</text></g>')
            y += row
        y += gap
    o.append("</svg>")
    return "\n".join(filter(None, o)) + "\n"


def metric_charts(res, spec, style=SVG_STYLE):
    """One chart per fixture, each on its own scale: {hosts: svg}."""
    key, scenario, title, unit, scale, digits, _ = spec
    out = {}
    for hosts in res.sizes:
        m = res.metric(hosts, scenario, key)
        if m is None:
            continue
        runs = res.run_medians(hosts, scenario, key)
        label = f"{num(hosts, 0)} hosts"
        group = (label, {k: (m[k]["p50"] * scale, [v * scale for v in runs[k]]) for k in KITS})
        out[hosts] = chart([group], unit, digits, f"{title}, {label}", style)
    return out


def size_chart(res, style=SVG_STYLE):
    s = res.doc["binary_size_bytes"]
    return chart([("Binary", {k: (s[k] / MIB, [s[k] / MIB]) for k in KITS})], "MiB", 1, "Binary size", style)


def verdict_lines(res, spec):
    """One sentence per fixture: who leads and by what ratio."""
    key, scenario, title, unit, scale, digits, _ = spec
    out = []
    for hosts in res.sizes:
        m = res.metric(hosts, scenario, key)
        if m is None:
            out.append(f"{num(hosts, 0)} hosts: invalid, so no figure.")
            continue
        e, g = (m[k]["p50"] * scale for k in KITS)
        lead = res.verdict(hosts, scenario, key)
        values = f"egui {num(e, digits)}, gpui {num(g, digits)} {unit}"
        ratio = f"gpui/egui {num(g / e, 2)}" if e else "no ratio"
        judged = f"{lead} is lower" if lead else "no winner, the gap is within the run-to-run spread"
        out.append(f"{num(hosts, 0)} hosts: {judged} ({values}, {ratio}).")
    return out


def main():
    res, out = Results(sys.argv[1]), Path(sys.argv[2])
    charts = out / "charts"
    charts.mkdir(parents=True, exist_ok=True)
    for old in charts.glob("*.svg"):
        old.unlink()
    d, m = res.doc, res.doc["machine"]
    s = next(e["settings"] for e in d["entries"] if e.get("settings"))
    sizes = d["binary_size_bytes"]
    w = []
    w.append("# rustorm-gui (egui) against rustorm-gpui (GPUI)\n")
    w.append(
        "The two desktop front ends of rustorm, measured on the same synthetic configs, window and script. Every number "
        "comes from `results.json`.\n"
    )
    w.append("## Verdicts\n")
    for spec in HEADLINE:
        w.append(f"- **{spec[2]}.** " + " ".join(verdict_lines(res, spec)))
    lead = min(KITS, key=lambda k: sizes[k])
    w.append(
        f"- **Binary size.** {lead} is smaller (egui {num(sizes['egui'] / MIB, 1)}, gpui "
        f"{num(sizes['gpui'] / MIB, 1)} MiB, gpui/egui {num(sizes['gpui'] / sizes['egui'], 2)}).\n"
    )
    w.append(
        "Lower is better for every figure. A toolkit leads when the gap between the median runs is wider than the "
        "interquartile range of either toolkit's runs and nine pairs in ten agree on its sign.\n"
    )
    w += [FINDINGS, method(d), SHARED, LIMITS]
    for spec in HEADLINE:
        w.append(f"## {spec[2]}\n")
        for hosts, svg in metric_charts(res, spec).items():
            name = f"{spec[0].replace('_', '-')}-{hosts}.svg"
            (charts / name).write_text(svg)
            w.append(f"![{spec[2]} on {num(hosts, 0)} hosts](charts/{name})\n")
        w.append(f"In {spec[3]}. Each chart has its own scale.\n\n{table(res, spec)}\n")
    (charts / "binary-size.svg").write_text(size_chart(res))
    w.append("## Binary size\n\n![Binary size per toolkit](charts/binary-size.svg)\n")
    w.append("| Toolkit | Bytes | MiB |\n| :--- | ---: | ---: |")
    for k in KITS:
        w.append(f"| {k} | {num(sizes[k], 0)} | {num(sizes[k] / MIB, 1)} |")
    w.append(f"| gpui/egui | {num(sizes['gpui'] / sizes['egui'], 2)} | {num(sizes['gpui'] / sizes['egui'], 2)} |\n")
    w.append("## Supporting figures\n")
    w.append(
        "These come from the same runs. Process CPU is read outside the app, from the kernel's account of the "
        "finished process.\n"
    )
    for spec in SUPPORT:
        w.append(f"### {spec[2]}\n\nIn {spec[3]}.\n\n{table(res, spec)}\n")
    w.append("## Runs\n")
    w.append("| Hosts | Scenario | Status | Valid pairs | Discarded pairs | Scroll frames | Commit | Reasons |\n| ---: | :--- | :--- | ---: | ---: | ---: | :--- | :--- |")
    commits = {(x["fixture_hosts"], x["scenario"]): r["commit"] for r in d.get("reruns", []) for x in r["entries"]}
    for e in d["entries"]:
        why = "; ".join(e["reasons"]) or "none"
        w.append(
            f"| {num(e['fixture_hosts'], 0)} | {e['scenario']} | {e['status']} | {e['valid_pairs']} "
            f"| {e['discarded_pairs']} | {scroll_frames(d, e)} "
            f"| `{commits.get((e['fixture_hosts'], e['scenario']), d['commit'])[:7]}` | {why} |"
        )
    for old in d.get("superseded", []):
        for e in old["entries"]:
            w.append(
                f"| {num(e['fixture_hosts'], 0)} | {e['scenario']}, first try | {e['status']} | {e['valid_pairs']} "
                f"| {e['discarded_pairs']} | | `{old['commit'][:7]}` | {'; '.join(e['reasons'])} |"
            )
    if d.get("superseded"):
        w.append(
            "\nA first try is an entry whose script did not fit the time limit. It gave no figure. The entry that replaces "
            "it uses a shorter script for both toolkits. Its binaries come from a later commit, which also changes how a "
            "login probe reads a dropped connection and how the Combine dialog expands a typed path. A scroll run makes "
            "no probe and never opens that dialog, so neither change runs while it is measured."
        )
    loads = [p["load"] for p in d["pairs"]]
    idle = d["cpu_idle_percent"]
    w.append("\n## Machine\n")
    w.append("| Item | Value |\n| :--- | :--- |")
    for a, b in [
        ("Model", m["model"]),
        ("CPU", f"{m['cpu']}, {m['cores']} cores"),
        ("Memory", f"{num(m['memory_bytes'] / 1024**3, 0)} GiB"),
        ("OS", m["os"]),
        ("Power", m["power"]),
        ("Display", f"{s['refresh_hz']} Hz, scale {num(s['scale'], 0)}"),
        ("Window", f"{s['width']:.0f}x{s['height']:.0f}"),
        ("Commit", f"`{d['commit']}`"),
        *(
            (
                "Rerun commit",
                f"`{r['commit']}` for " + ", ".join(f"{x['scenario']} on {num(x['fixture_hosts'], 0)} hosts" for x in r["entries"]),
            )
            for r in d.get("reruns", [])
        ),
        ("Toolchain", d["toolchain"]["rustc"]),
        ("Toolkits", f"egui {d['toolchain']['egui']}, eframe {d['toolchain']['eframe']}, gpui {d['toolchain']['gpui']}"),
        ("Started", d["started"]),
        ("Duration", f"{num(d['minutes'], 0)} minutes"),
        ("Load average over the pairs", f"lowest {num(min(loads), 1)}, median {num(statistics.median(loads), 1)}, highest {num(max(loads), 1)}"),
        ("Idle CPU of the machine", f"{num(idle['before'], 1)}% before, {num(idle['after'], 1)}% after"),
        ("Fixture seed", str(d["method"]["seed"])),
    ]:
        w.append(f"| {a} | {b} |")
    if d["uncommitted_sources"]:
        w.append(
            "\nThe working tree held uncommitted files under `crates/` when the matrix started: the report scripts and the "
            "README. The binaries were built before that, from a clean tree at the commit above."
        )
    text = "\n".join(w).rstrip() + "\n"
    (out / "REPORT.md").write_text(text)


if __name__ == "__main__":
    main()

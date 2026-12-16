#!/usr/bin/env python3
"""Checks every number in REPORT.md and its charts against a results file.

usage: check_report.py RESULTS.json REPORT_DIR

Recomputes each figure from the raw runs, not from the results file's own
summaries, and checks those summaries too. Exits 1 and lists each number
that does not match or cannot be traced.
"""

import json
import math
import re
import sys
from pathlib import Path

MIB = 1024 * 1024
NUMBER = re.compile(r"(?<![\w.])\d[\d,]*(?:\.\d+)?")
# title: (scenario, key in the results, samples of a run, divisor, digits)
METRICS = {
    "Cold start": ("cold-start", "cold_start", lambda r: [r["report"]["cold_start_ms"]], 1, 0),
    "Scroll frame CPU": ("scroll", "scroll_frame_cpu", lambda r: r["report"]["frame_cpu_us"], 1000, 2),
    "Filter latency": ("filter", "filter_latency", lambda r: r["report"]["latency_ms"], 1, 1),
    "Peak RSS": ("idle", "peak_rss", lambda r: [r["outside"]["peak_rss_bytes"]], MIB, 1),
    "Idle CPU": ("idle", "idle_cpu", lambda r: [r["report"]["idle_cpu_percent"]], 1, 2),
    "Cold start, submitted": (
        "cold-start", "cold_start_submitted", lambda r: [r["report"]["cold_start_submitted_ms"]], 1, 0),
    "Scroll frame CPU, all threads": (
        "scroll", "scroll_frame_process_cpu", lambda r: r["report"]["frame_process_cpu_us"], 1000, 2),
    "Mean time between scroll frames": (
        "scroll", "scroll_frame_wall_mean",
        lambda r: [r["report"]["scroll_wall_ms"] / len(r["report"]["frame_cpu_us"])], 1, 2),
    "Filter latency, submitted": (
        "filter", "filter_latency_submitted", lambda r: r["report"]["latency_submitted_ms"], 1, 1),
    "Peak footprint": ("idle", "peak_footprint", lambda r: [r["report"]["peak_footprint_bytes"]], MIB, 1),
    **{
        f"Process CPU over a{n} run" if n != " cold start" else "Process CPU over a cold start": (
            s, "process_cpu_outside", lambda r: [r["outside"]["cpu_ms"]], 1, 0)
        for s, n in [("cold-start", " cold start"), ("scroll", " scroll"), ("filter", " filter"), ("idle", "n idle")]
    },
}
CHARTS = {
    "cold-start": "Cold start",
    "scroll-frame-cpu": "Scroll frame CPU",
    "filter-latency": "Filter latency",
    "peak-rss": "Peak RSS",
    "idle-cpu": "Idle CPU",
}


def mid(v):
    v = sorted(v)
    return (v[(len(v) - 1) // 2] + v[len(v) // 2]) / 2


def rank(v, p):
    return sorted(v)[max(1, math.ceil(len(v) * p / 100)) - 1]


def quartile_range(v):
    v = sorted(v)

    def at(q):
        i = (len(v) - 1) * q
        lo = math.floor(i)
        return v[lo] + (v[min(lo + 1, len(v) - 1)] - v[lo]) * (i - lo)

    return at(0.75) - at(0.25)


def show(x, digits):
    return f"{x:,.{digits}f}"


class Checker:
    def __init__(self, results, folder):
        self.d, self.dir = json.loads(Path(results).read_text()), Path(folder)
        self.errors, self.count = [], 0

    def same(self, where, got, want):
        self.count += 1
        if got != want:
            self.errors.append(f"{where}: REPORT has {got}, the results give {want}")

    def runs(self, title, hosts, kit):
        scenario, _, samples, div, _ = METRICS[title]
        return [
            [x / div for x in samples(p["runs"][kit])]
            for p in self.d["pairs"]
            if p["valid"] and (p["fixture_hosts"], p["scenario"]) == (hosts, scenario)
        ]

    def stat(self, title, hosts, kit, name):
        runs = self.runs(title, hosts, kit)
        pool = [x for r in runs for x in r]
        return {
            "p50": lambda: mid(pool),
            "p95": lambda: rank(pool, 95),
            "p99": lambda: rank(pool, 99),
            "max": lambda: max(pool),
            "Lowest run": lambda: min(map(mid, runs)),
            "Highest run": lambda: max(map(mid, runs)),
        }[name]()

    def valid(self, title, hosts):
        s = METRICS[title][0]
        return any(
            e["status"] == "valid" for e in self.d["entries"] if (e["fixture_hosts"], e["scenario"]) == (hosts, s)
        )

    def leader(self, title, hosts):
        e, g = ([mid(r) for r in self.runs(title, hosts, k)] for k in ("egui", "gpui"))
        gap = mid(g) - mid(e)
        agree = sum(1 for a, b in zip(e, g) if (b - a) * gap > 0)
        if abs(gap) <= max(quartile_range(e), quartile_range(g)) or agree * 10 < 9 * len(e):
            return None
        return "gpui" if gap < 0 else "egui"

    # ----- the results file's own summaries

    def summaries(self):
        names = {"p50": "p50", "p95": "p95", "p99": "p99", "max": "max", "run_low": "Lowest run", "run_high": "Highest run"}
        for title, (scenario, key, _, div, _) in METRICS.items():
            for e in self.d["entries"]:
                if e["scenario"] != scenario or e["status"] != "valid":
                    continue
                for kit in ("egui", "gpui"):
                    for field, name in names.items():
                        have = e["metrics"][key][kit][field] / div
                        want = self.stat(title, e["fixture_hosts"], kit, name)
                        self.count += 1
                        if not math.isclose(have, want, rel_tol=1e-6, abs_tol=1e-9):
                            self.errors.append(f"results {title} {e['fixture_hosts']} {kit} {field}: {have} is not {want}")

    # ----- tables

    def metric_table(self, title, rows):
        digits = METRICS[title][4]
        head, body = rows[0], rows[2:]
        sizes = sorted({e["fixture_hosts"] for e in self.d["entries"] if e["scenario"] == METRICS[title][0]})
        want_rows = [
            (h, k) for h in sizes for k in (("egui", "gpui", "gpui/egui") if self.valid(title, h) else ("invalid",))
        ]
        self.same(f"{title} rows", [(r[0], r[1]) for r in body], [(show(h, 0), k) for h, k in want_rows])
        for row, (hosts, kit) in zip(body, want_rows):
            for name, cell in zip(head[2:], row[2:]):
                where = f"{title}, {hosts} hosts, {kit}, {name}"
                if kit == "invalid" or (kit == "gpui/egui" and name.endswith("run")):
                    want = ""
                elif kit == "gpui/egui":
                    e, g = (self.stat(title, hosts, k, name) for k in ("egui", "gpui"))
                    want = show(g / e, 2) if e else "n/a"
                else:
                    want = show(self.stat(title, hosts, kit, name), digits)
                self.same(where, cell, want)

    def size_table(self, rows):
        s = self.d["binary_size_bytes"]
        ratio = show(s["gpui"] / s["egui"], 2)
        want = [[k, show(s[k], 0), show(s[k] / MIB, 1)] for k in ("egui", "gpui")] + [["gpui/egui", ratio, ratio]]
        self.same("Binary size", rows[2:], want)

    def runs_table(self, rows):
        want = []
        for e in self.d["entries"]:
            mine = [p for p in self.d["pairs"] if (p["fixture_hosts"], p["scenario"]) == (e["fixture_hosts"], e["scenario"])]
            good = sum(p["valid"] for p in mine)
            frames = {len(r["report"]["frame_cpu_us"]) for p in mine if p["valid"] for r in p["runs"].values()}
            commit = self.d["commit"]
            for r in self.d.get("reruns", []):
                if {"fixture_hosts": e["fixture_hosts"], "scenario": e["scenario"]} in r["entries"]:
                    commit = r["commit"]
            want.append([
                show(e["fixture_hosts"], 0), e["scenario"], e["status"], str(good), str(len(mine) - good),
                "/".join(map(str, sorted(frames))) if e["scenario"] == "scroll" else "", f"`{commit[:7]}`",
                "; ".join(e["reasons"]) or "none",
            ])
        for old, e in ((old, e) for old in self.d.get("superseded", []) for e in old["entries"]):
            want.append([
                show(e["fixture_hosts"], 0), f"{e['scenario']}, first try", e["status"], str(e["valid_pairs"]),
                str(e["discarded_pairs"]), "", f"`{old['commit'][:7]}`", "; ".join(e["reasons"]),
            ])
        self.same("Runs", rows[2:], want)

    def machine_table(self, rows):
        d, m = self.d, self.d["machine"]
        s = next(e["settings"] for e in d["entries"] if e.get("settings"))
        loads, idle, t = [p["load"] for p in d["pairs"]], d["cpu_idle_percent"], d["toolchain"]
        want = {
            "Model": m["model"],
            "CPU": f"{m['cpu']}, {m['cores']} cores",
            "Memory": f"{show(m['memory_bytes'] / 1024**3, 0)} GiB",
            "OS": m["os"],
            "Power": m["power"],
            "Display": f"{s['refresh_hz']} Hz, scale {show(s['scale'], 0)}",
            "Window": f"{s['width']:.0f}x{s['height']:.0f}",
            "Commit": f"`{d['commit']}`",
            "Toolchain": t["rustc"],
            "Toolkits": f"egui {t['egui']}, eframe {t['eframe']}, gpui {t['gpui']}",
            "Started": d["started"],
            "Duration": f"{show(d['minutes'], 0)} minutes",
            "Load average over the pairs": f"lowest {show(min(loads), 1)}, median {show(mid(loads), 1)}, highest {show(max(loads), 1)}",
            "Idle CPU of the machine": f"{show(idle['before'], 1)}% before, {show(idle['after'], 1)}% after",
            "Fixture seed": str(d["method"]["seed"]),
        }
        names = list(want)
        for r in d.get("reruns", []):
            where = ", ".join(f"{x['scenario']} on {show(x['fixture_hosts'], 0)} hosts" for x in r["entries"])
            want["Rerun commit"] = f"`{r['commit']}` for {where}"
            names.insert(names.index("Commit") + 1, "Rerun commit")
        self.same("Machine rows", [r[0] for r in rows[2:]], names)
        for name, value in (r[:2] for r in rows[2:]):
            self.same(f"Machine, {name}", value, want.get(name))

    # ----- prose

    def verdict(self, line):
        title, rest = re.match(r"- \*\*(.+?)\.\*\* (.*)", line).groups()
        if title == "Binary size":
            s = self.d["binary_size_bytes"]
            small = min(("egui", "gpui"), key=s.get)
            want = (
                f"{small} is smaller (egui {show(s['egui'] / MIB, 1)}, gpui {show(s['gpui'] / MIB, 1)} MiB, "
                f"gpui/egui {show(s['gpui'] / s['egui'], 2)})."
            )
            return self.same("Verdict, Binary size", rest, want)
        digits = METRICS[title][4]
        sizes = sorted({e["fixture_hosts"] for e in self.d["entries"]})
        parts = re.split(r"(?<=\.) (?=[\d,]+ hosts: )", rest)
        self.same(f"Verdict, {title}, fixtures", len(parts), len(sizes))
        for hosts, part in zip(sizes, parts):
            where = f"Verdict, {title}, {hosts} hosts"
            if not self.valid(title, hosts):
                self.same(where, part, f"{show(hosts, 0)} hosts: invalid, so no figure.")
                continue
            e, g = (self.stat(title, hosts, k, "p50") for k in ("egui", "gpui"))
            lead = self.leader(title, hosts)
            claim = f"{lead} is lower" if lead else "no winner, the gap is within the run-to-run spread"
            ratio = f"gpui/egui {show(g / e, 2)}" if e else "no ratio"
            got = re.match(r"([\d,]+) hosts: (.+) \(egui ([\d.,]+), gpui ([\d.,]+) .*?, (gpui/egui [\d.,]+|no ratio)\)\.$", part)
            want = (show(hosts, 0), claim, show(e, digits), show(g, digits), ratio)
            self.same(where, got.groups() if got else part, want)

    def prose(self, text):
        """Numbers elsewhere must be ones the results file holds."""
        d = self.d
        known = {float(n) for n in (
            d["method"]["pairs"], d["method"]["cold_start_pairs"], d["method"]["timeout_secs"], *d["method"]["window"],
            *(e["fixture_hosts"] for e in d["entries"]), *(e["discarded_pairs"] for e in d["entries"]),
        )}
        known.add(float(sum(e["discarded_pairs"] for e in d["entries"])))
        known.add(float(sum(e["valid_pairs"] for e in d["entries"])))
        for p in d["pairs"]:
            if p["valid"]:
                for r in p["runs"].values():
                    known |= {float(len(r["report"][k])) for k in ("frame_cpu_us", "latency_ms")}
        for n in NUMBER.findall(re.sub(r"(\d)x(\d)", r"\1 \2", text)):
            self.count += 1
            if float(n.rstrip(",").replace(",", "")) not in known:
                line = next(x for x in text.splitlines() if n in x)
                self.errors.append(f"untraceable number {n}: {line.strip()[:100]}")

    def report(self):
        section, rows, prose, seen = "", [], [], set()
        lines = (self.dir / "REPORT.md").read_text().splitlines() + [""]

        def flush():
            if not rows:
                return
            seen.add(section)
            if section == "What the two share":
                prose.extend(" ".join(r) for r in rows)
            elif section in METRICS:
                self.metric_table(section, rows)
            elif f"{section} table" in known_tables:
                known_tables[f"{section} table"](rows)
            else:
                self.errors.append(f"a table under {section!r} is not checked")
            rows.clear()

        known_tables = {
            "Binary size table": self.size_table, "Runs table": self.runs_table, "Machine table": self.machine_table,
        }
        for line in lines:
            if line.startswith("!["):
                line = re.sub(r"\(charts/.*?\)", "", line)
            if line.startswith("|"):
                rows.append([c.strip() for c in line.strip()[1:-1].split("|")])
                continue
            flush()
            if line.startswith("#"):
                section = line.lstrip("# ")
            elif section == "Verdicts" and line.startswith("- **"):
                self.verdict(line)
                seen.add(line.split("**")[1])
                continue
            prose.append(line)
        self.prose("\n".join(prose))
        for name in (*METRICS, "Binary size", "Runs", "Machine"):
            self.same(f"section {name}", name in seen, True)
        for name in (*list(METRICS)[:5], "Binary size"):
            self.same(f"verdict {name}", f"{name}." in seen, True)

    # ----- charts

    def charts(self):
        text, names = (self.dir / "REPORT.md").read_text(), ["binary-size.svg"]
        for stem, title in CHARTS.items():
            digits = METRICS[title][4]
            for h in sorted({e["fixture_hosts"] for e in self.d["entries"]}):
                if not self.valid(title, h):
                    continue
                names.append(f"{stem}-{h}.svg")
                self.chart(names[-1], [
                    (f"{show(h, 0)} hosts, {k}", self.stat(title, h, k, "p50"), [mid(r) for r in self.runs(title, h, k)], digits)
                    for k in ("egui", "gpui")
                ])
        self.same("chart files", sorted(p.name for p in (self.dir / "charts").iterdir()), sorted(names))
        self.same("charts shown", sorted(re.findall(r"\(charts/(.+?)\)", text)), sorted(names))
        s = self.d["binary_size_bytes"]
        self.chart("binary-size.svg", [(f"Binary, {k}", s[k] / MIB, [s[k] / MIB], 1) for k in ("egui", "gpui")])

    def chart(self, name, want):
        svg = (self.dir / "charts" / name).read_text()
        ticks = [
            (float(x), float(v.replace(",", "")))
            for x, v in re.findall(r'<text class="s" x="([\d.]+)" y="\d+" text-anchor="middle">([\d.,]+)<', svg)
        ]
        (x0, v0), (x1, v1) = ticks[0], ticks[-1]
        per = (v1 - v0) / (x1 - x0)
        marks = re.findall(r'<g class="m".*?</g>', svg, re.S)
        self.same(f"{name} bars", len(marks), len(want))
        for mark, (label, median, runs, digits) in zip(marks, want):
            tip = re.search(r'data-tip="(.*?): median ([\d.,]+) .*?, runs ([\d.,]+) to ([\d.,]+)"', mark).groups()
            self.same(f"{name} {label} tip", tip, (label, *(show(x, digits) for x in (median, min(runs), max(runs)))))
            self.same(f"{name} {label} label", re.search(r">([\d.,]+)</text>", mark).group(1), show(median, digits))
            h, r = map(float, re.search(r'<path d="M\d+ [\d.]+h([\d.]+)a([\d.]+)', mark).groups())
            dots = sorted(v0 + (float(x) - x0) * per for x in re.findall(r'<circle cx="([\d.]+)"', mark))
            drawn = [(h + r) * per, *dots]
            true = [median, *(sorted(runs) if len(runs) > 1 else [])]
            self.count += len(true)
            if len(drawn) != len(true) or any(abs(a - b) > 0.2 * per for a, b in zip(drawn, true)):
                self.errors.append(f"{name} {label}: the marks are not drawn at the results' values")


def main():
    c = Checker(sys.argv[1], sys.argv[2])
    c.summaries()
    c.report()
    c.charts()
    for e in c.errors:
        print(f"MISMATCH {e}")
    print(f"{c.count} checks, {len(c.errors)} mismatches")
    sys.exit(bool(c.errors))


if __name__ == "__main__":
    main()

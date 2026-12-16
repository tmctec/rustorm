package app

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/screen"
)

// Definition is one block of a cleanup finding.
type Definition struct {
	Name   string  `json:"name"`
	File   string  `json:"file"`
	Line   int     `json:"line"`
	Role   string  `json:"role"`
	Status *string `json:"status"`
	Detail *string `json:"detail"`
	Target string  `json:"target"`
	Text   string  `json:"text"`
}

func statusLabel(s *string) string {
	if s == nil {
		return "not probed"
	}
	switch *s {
	case "dns_failure":
		return "dns failure"
	case "auth_failure":
		return "auth failure"
	case "needs_auth":
		return "needs --auth"
	}
	return *s
}

func statusWorks(s *string) bool { return s != nil && *s == "works" }
func statusFails(s *string) bool { return s != nil && *s != "works" && *s != "needs_auth" }

// Finding is one cleanup finding.
type Finding struct {
	Kind           string       `json:"kind"`
	Rule           *string      `json:"rule"`
	Names          []string     `json:"names"`
	Definitions    []Definition `json:"definitions"`
	Recommendation struct {
		Action *string `json:"action"`
		Text   string  `json:"text"`
	} `json:"recommendation"`
}

func (f *Finding) kindLabel() string { return strings.ReplaceAll(f.Kind, "_", " ") }

// Heading is the finding's first line (same name: vps).
func (f *Finding) heading(text []string) string {
	if len(text) > 0 {
		return text[0]
	}
	return f.kindLabel() + ": " + strings.Join(f.Names, ", ")
}

type cleanupResult struct {
	ReportID int `json:"report_id"`
	Report   struct {
		Findings []Finding `json:"findings"`
		Hosts    int       `json:"hosts"`
	} `json:"report"`
	Applicable []int  `json:"applicable"`
	Summary    string `json:"summary"`
	Text       string `json:"text"`
	Cancelled  bool   `json:"cancelled"`
}

type probeRecord struct {
	Host   string  `json:"host"`
	File   string  `json:"file"`
	Line   int     `json:"line"`
	Config string  `json:"config"`
	Status string  `json:"status"`
	Detail *string `json:"detail"`
}

// Cleanup is the Cleanup view (X): every duplicate host as rustorm
// cleanup finds it (docs/cli.md, cleanup).
type Cleanup struct {
	res     cleanupResult
	sel     int
	results []probeRecord
	help    bool
}

func (c *Cleanup) findings() []Finding { return c.res.Report.Findings }

// chunks is each finding's lines as rustorm cleanup prints them, then the
// summary as the last chunk.
func (c *Cleanup) chunks() [][]string {
	var out [][]string
	for _, ch := range strings.Split(strings.TrimRight(c.res.Text, "\n"), "\n\n") {
		out = append(out, strings.Split(ch, "\n"))
	}
	return out
}

// summary is the report's last line: 3 findings in 6 hosts.
func (c *Cleanup) summary() string {
	lines := strings.Split(strings.TrimRight(c.res.Text, "\n"), "\n")
	return lines[len(lines)-1]
}

func (a *App) readCleanup(c *Cleanup) error {
	params := map[string]any{"timeout": int(a.opts.ProbeTimeout.Seconds())}
	if len(c.results) > 0 {
		params["results"] = c.results
	}
	if c.res.ReportID > 0 {
		params["carry"] = c.res.ReportID
	}
	var res cleanupResult
	if err := a.core.c.Into("cleanup", params, &res); err != nil {
		return err
	}
	c.res = res
	c.sel = max(0, min(c.sel, len(res.Report.Findings)-1))
	return nil
}

// CleanupSelected is the highlighted finding's first line, while the
// Cleanup view is open.
func (a *App) CleanupSelected() string {
	if a.mode.kind != modeCleanup {
		return ""
	}
	c := a.mode.cleanup
	ch := c.chunks()
	if c.sel < len(c.findings()) && c.sel < len(ch) {
		return c.findings()[c.sel].heading(ch[c.sel])
	}
	return ""
}

func (a *App) openCleanup() {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	c := &Cleanup{}
	if err := a.readCleanup(c); err != nil {
		a.setError(TUIError(err))
		return
	}
	a.mode = mode{kind: modeCleanup, cleanup: c}
	if a.autoProbe && c.unprobed() > 0 {
		a.probeCleanup(c, "login")
	}
}

// unprobed is the same-name sets whose values contradict and that no
// login decided.
func (c *Cleanup) unprobed() int {
	n := 0
	for _, f := range c.findings() {
		if f.Kind == "same_name" && deref(f.Rule) == "not_probed" {
			n++
		}
	}
	return n
}

// definitionCount is the definitions the findings hold, each once.
func (c *Cleanup) definitionCount() int {
	seen := map[string]bool{}
	for _, f := range c.findings() {
		for _, d := range f.Definitions {
			seen[fmt.Sprintf("%s\x00%s\x00%d", d.Name, d.File, d.Line)] = true
		}
	}
	return len(seen)
}

// probeCleanup starts a probe: "tcp" or "auth" over every definition, or
// "login" over the contradicting same-name sets alone.
func (a *App) probeCleanup(c *Cleanup, kind string) {
	params := map[string]any{"probe": kind, "timeout": max(int(a.opts.ProbeTimeout.Seconds()), 1)}
	if len(c.results) > 0 {
		params["results"] = c.results
	}
	if kind != "auth" {
		params["carry"] = c.res.ReportID
	}
	p := a.startProbe(modeCleanup, "cleanup", params, func(r rpc.Response) { a.cleanupProbed(c, r, kind) })
	if kind == "login" {
		a.info("Probing every set that needs you with an ssh login.")
		return
	}
	p.total = c.definitionCount()
	a.info(fmt.Sprintf("Probing %s.", plural(p.total, "definition", "definitions")))
}

// event records one probe result as it lands: the definition's status in
// the text and the result kept for later reads.
func (c *Cleanup) event(p *probeRun, data json.RawMessage) {
	var r probeRecord
	if json.Unmarshal(data, &r) != nil {
		return
	}
	if r.Config == "" {
		// A login to one side of a set; the report that follows carries it.
		if p.total == 0 {
			p.done++
		}
		return
	}
	p.done++
	keep := c.results[:0]
	for _, x := range c.results {
		if !(x.Host == r.Host && x.Config == r.Config) {
			keep = append(keep, x)
		}
	}
	c.results = append(keep, r)
	chunks := c.chunks()
	changed := false
	for fi := range c.res.Report.Findings {
		f := &c.res.Report.Findings[fi]
		for di := range f.Definitions {
			d := &f.Definitions[di]
			if d.Name == r.Host && d.File == r.File && d.Line == r.Line {
				old := statusLabel(d.Status)
				st := r.Status
				d.Status, d.Detail = &st, r.Detail
				if fi < len(chunks) && di+1 < len(chunks[fi]) {
					l := chunks[fi][di+1]
					if strings.HasSuffix(l, old) {
						chunks[fi][di+1] = l[:len(l)-len(old)] + statusLabel(d.Status)
						changed = true
					}
				}
			}
		}
	}
	if changed {
		var parts []string
		for _, ch := range chunks {
			parts = append(parts, strings.Join(ch, "\n"))
		}
		c.res.Text = strings.Join(parts, "\n\n") + "\n"
	}
}

func (a *App) cleanupReady() bool {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return false
	}
	if a.probe != nil {
		a.setError(probesRunning)
		return false
	}
	if err := a.reloadIfChanged(); err != nil {
		a.setError(TUIError(err))
		return false
	}
	return true
}

func remainingFindings(n int) string {
	switch n {
	case 0:
		return "no findings remain."
	case 1:
		return "1 finding remains."
	}
	return fmt.Sprintf("%d findings remain.", n)
}

func (a *App) cleanupStale(c *Cleanup, err error) bool {
	msg := err.Error()
	if i := strings.Index(msg, " changed since the report; run cleanup again."); i > 0 {
		a.readCleanup(c)
		a.setError(msg[:i] + " changed since the report; the findings are read again.")
		return true
	}
	return false
}

func (a *App) cleanupApply(c *Cleanup, chosen []int) {
	if !a.cleanupReady() {
		return
	}
	params := map[string]any{"report_id": c.res.ReportID}
	if chosen != nil {
		params["findings"] = chosen
	}
	var out struct {
		Written
		Remaining int `json:"remaining"`
	}
	if err := a.core.c.Into("cleanup_apply", params, &out); err != nil {
		if !a.cleanupStale(c, err) {
			a.setError(TUIError(err))
		}
		return
	}
	a.reloadAll("")
	a.showSelectedHost()
	a.readCleanup(c)
	parts := append([]string{}, out.Messages...)
	parts = append(parts, remainingFindings(len(c.findings())))
	a.success(strings.Join(parts, " "))
}

func (a *App) cleanupFold(c *Cleanup) {
	if c.sel >= len(c.findings()) {
		return
	}
	f := c.findings()[c.sel]
	if f.Kind != "same_target" {
		a.setError(fmt.Sprintf("f folds a same-target finding; %s is %s.", strings.Join(f.Names, ", "), f.kindLabel()))
		return
	}
	var hosts []string
	for _, d := range f.Definitions[1:] {
		hosts = append(hosts, d.Name)
	}
	if !a.cleanupReady() {
		return
	}
	var parts []string
	for _, h := range hosts {
		fresh := &Cleanup{results: c.results}
		fresh.res.ReportID = c.res.ReportID
		if err := a.readCleanup(fresh); err != nil {
			a.setError(TUIError(err))
			return
		}
		w, err := a.core.Write("cleanup_fold", map[string]any{"report_id": fresh.res.ReportID, "host": h})
		if err != nil {
			a.setError(TUIError(err))
			a.reloadAll("")
			a.readCleanup(c)
			return
		}
		parts = append(parts, w.Messages...)
	}
	a.reloadAll("")
	a.showSelectedHost()
	a.readCleanup(c)
	parts = append(parts, remainingFindings(len(c.findings())))
	a.success(strings.Join(parts, " "))
}

func (a *App) handleCleanup(c *Cleanup, k Key) {
	a.msg = nil
	if c.help {
		if k.is("esc", "?", "q") {
			c.help = false
		}
		a.mode = mode{kind: modeCleanup, cleanup: c}
		return
	}
	n := len(c.findings())
	last := max(n-1, 0)
	ch := k.ch()
	switch {
	case k.is("esc"):
		if a.probe != nil {
			a.abandonProbe()
			a.info("Probes abandoned; nothing written.")
		}
		return
	case ch == '?':
		c.help = true
	case k.is("down") || ch == 'j':
		c.sel = min(c.sel+1, last)
	case k.is("up") || ch == 'k':
		c.sel = max(c.sel-1, 0)
	case k.is("home") || ch == 'g':
		c.sel = 0
	case k.is("end") || ch == 'G':
		c.sel = last
	case ch == 'p' || ch == 'P':
		switch {
		case a.probe != nil:
			a.info("Probes are already running. Press S to stop them.")
		case n == 0:
			a.info("No duplicates; nothing to probe.")
		default:
			kind := "tcp"
			if ch == 'P' {
				kind = "auth"
			}
			a.probeCleanup(c, kind)
		}
	case ch == 'S' && a.probe != nil:
		a.stopProbe()
	case ch == 'T':
		if a.toggleAutoProbe() && a.probe == nil && c.unprobed() > 0 {
			a.probeCleanup(c, "login")
		}
	case (ch == 'a' || ch == 'A' || ch == 'f') && n == 0:
		a.info("Nothing to apply; " + c.summary())
	case ch == 'a':
		f := c.findings()[c.sel]
		names := strings.Join(f.Names, ", ")
		switch {
		case f.Recommendation.Action != nil && *f.Recommendation.Action == "fold":
			a.info(names + ": same target. Press f to fold; a never folds.")
		case f.Recommendation.Action == nil:
			t := f.Recommendation.Text
			t = strings.ReplaceAll(t, "probe to decide", "probe to decide; press p")
			t = strings.ReplaceAll(t, "probe with --auth to decide", "probe with an ssh login to decide; press P")
			t = strings.ReplaceAll(t, "decide with rustorm reconcile", "decide in the Conflicts view (C)")
			a.setError(fmt.Sprintf("%s: nothing to apply; %s.", names, t))
		default:
			a.cleanupApply(c, []int{c.sel})
		}
	case ch == 'A':
		if len(c.res.Applicable) == 0 {
			a.info("No recommendation to apply. Press p to probe, or f to fold.")
		} else {
			a.cleanupApply(c, nil)
		}
	case ch == 'f':
		a.cleanupFold(c)
	}
	a.mode = mode{kind: modeCleanup, cleanup: c}
}

// cleanupProbed takes the probed report when the probe request answers.
func (a *App) cleanupProbed(c *Cleanup, r rpc.Response, kind string) {
	if r.Err != nil {
		a.setError(TUIError(r.Err))
		return
	}
	var res cleanupResult
	if json.Unmarshal(r.Result, &res) != nil {
		return
	}
	sel := c.sel
	c.res = res
	c.sel = max(0, min(sel, len(res.Report.Findings)-1))
	if kind == "login" {
		a.info("Probed. " + res.Summary)
		return
	}
	a.info(fmt.Sprintf("Probed %s.", plural(c.definitionCount(), "definition", "definitions")))
}

func (a *App) cleanupHelpBar(c *Cleanup) string {
	switch {
	case c.help:
		return "Esc/?:close help"
	case a.probe != nil:
		return "probing  ?:help  Up/Down:move  S:stop  Esc:abandon probes and close"
	case len(c.findings()) == 0:
		return "?:help  Esc:close"
	}
	return "?:help  Up/Down:move  p:probe  P:probe with ssh login  a:apply  A:apply all  f:fold  Esc:close"
}

func (a *App) renderCleanup(b *screen.Buffer, area screen.Rect, c *Cleanup) {
	t := a.opts.Theme
	b.Clear(area)
	title := "Cleanup  " + c.summary()
	if p := a.probe; p != nil && p.view == modeCleanup {
		title += fmt.Sprintf("  probing %d", p.done)
		if p.total > 0 {
			title += fmt.Sprintf("/%d", p.total)
		}
	}
	inner := a.paneBlock(b, area, title, true)
	var lines []screen.Line
	selStart, selEnd := 0, 0
	for ci, chunk := range c.chunks() {
		if ci > 0 {
			lines = append(lines, screen.L(""))
		}
		var f *Finding
		if ci < len(c.findings()) {
			f = &c.findings()[ci]
		}
		selected := f != nil && ci == c.sel
		if selected {
			selStart, selEnd = len(lines), len(lines)+len(chunk)
		}
		base := screen.Plain
		if selected {
			base = bold
		}
		for li, text := range chunk {
			lead := "  "
			if selected && li == 0 {
				lead = "> "
			}
			var d *Definition
			if f != nil && li >= 1 && li-1 < len(f.Definitions) {
				d = &f.Definitions[li-1]
			}
			if d != nil {
				label := statusLabel(d.Status)
				cut := max(len(text)-len(label), 0)
				st := screen.Plain
				if statusWorks(d.Status) {
					st = t.Success()
				} else if statusFails(d.Status) {
					st = t.Error()
				}
				lines = append(lines, screen.Line{screen.S(lead+text[:cut], base), screen.S(text[cut:], base.Patch(st))})
			} else {
				lines = append(lines, screen.LS(lead+text, base))
			}
		}
	}
	top := min(max(selEnd-inner.H, 0), selStart)
	b.Paragraph(inner, lines, top)
}

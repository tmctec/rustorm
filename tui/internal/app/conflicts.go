package app

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/screen"
)

// BlockRef is one side of a pair.
type BlockRef struct {
	File    string  `json:"file"`
	Line    int     `json:"line"`
	Section *string `json:"section"`
	Text    string  `json:"text"`
}

// KeyDiff is one key whose values differ between live and copy.
type KeyDiff struct {
	Key  string   `json:"key"`
	Live []string `json:"live"`
	Copy []string `json:"copy"`
}

// Pair is one host defined in two files.
type Pair struct {
	Name  string    `json:"name"`
	Names []string  `json:"names"`
	Kind  string    `json:"kind"`
	Live  *BlockRef `json:"live"`
	Copy  BlockRef  `json:"copy"`
	Keys  []KeyDiff `json:"keys"`
	Note  *string   `json:"note"`
}

func (p *Pair) answersTo(h string) bool {
	if p.Name == h {
		return true
	}
	for _, n := range p.Names {
		if n == h {
			return true
		}
	}
	return false
}

type reconReport struct {
	ID     int `json:"report_id"`
	Report struct {
		Items   []Pair `json:"items"`
		Orphans int    `json:"orphans"`
	} `json:"report"`
}

// PlanItem is one duplicate set of the automatic plan.
type PlanItem struct {
	Name    string   `json:"name"`
	Names   []string `json:"names"`
	Outcome string   `json:"outcome"`
	Reason  string   `json:"reason"`
	Rule    string   `json:"rule"`
}

type reconPlan struct {
	ID   int `json:"plan_id"`
	Plan struct {
		Items    []PlanItem `json:"items"`
		Resolved int        `json:"resolved"`
		NeedYou  int        `json:"need_you"`
		Probed   bool       `json:"probed"`
	} `json:"plan"`
	Text string `json:"text"`
}

func (p *reconPlan) resolved(host string) (string, bool) {
	for _, it := range p.Plan.Items {
		if it.Outcome != "resolved" {
			continue
		}
		if it.Name == host {
			return it.Reason, true
		}
		for _, n := range it.Names {
			if n == host {
				return it.Reason, true
			}
		}
	}
	return "", false
}

type conflictView int

const (
	viewList conflictView = iota
	viewPair
	viewKeys
)

type item struct {
	report, index int // a pair: item index of report
	file          int // a copy file with nothing left to decide; -1 for a pair
}

// Conflicts is the Conflicts view (C): the automatic plan of every host
// defined in two or more files, and the pairs that need you (docs/cli.md,
// reconcile).
type Conflicts struct {
	reports   []reconReport
	plan      *reconPlan
	rows      []item
	sel       int
	decided   []string
	copyFiles []string
	view      conflictView
	picks     []string
	confirm   int // the file R asks to retire, -1 for none
	help      bool
	needOnly  bool // B: list only what needs you
	autoAt    int  // the first row the plan resolves, len(rows) for none
}

func (c *Conflicts) pairOf(it item) *Pair {
	if it.file >= 0 || it.report >= len(c.reports) {
		return nil
	}
	items := c.reports[it.report].Report.Items
	if it.index >= len(items) {
		return nil
	}
	return &items[it.index]
}

func (c *Conflicts) item() (item, bool) {
	if c.sel < len(c.rows) {
		return c.rows[c.sel], true
	}
	return item{}, false
}

func (c *Conflicts) pair() *Pair {
	if it, ok := c.item(); ok {
		return c.pairOf(it)
	}
	return nil
}

func (c *Conflicts) isDecided(p *Pair) bool {
	for _, d := range c.decided {
		if p.answersTo(d) {
			return true
		}
	}
	return false
}

var metaKeys = []string{"note", "location", "privatekeylocation", "other", "tags"}

func isMetaKey(k string) bool {
	for _, m := range metaKeys {
		if strings.EqualFold(m, k) {
			return true
		}
	}
	return false
}

func (c *Conflicts) class(p *Pair) string {
	switch p.Kind {
	case "identical":
		return "identical"
	case "conflict":
		s := "conflict"
		labels := len(p.Keys) > 0
		for _, k := range p.Keys {
			if !isMetaKey(k.Key) {
				labels = false
			}
		}
		if labels {
			s += ", labels only"
		}
		if c.isDecided(p) {
			s += ", kept live"
		}
		return s
	}
	if c.isDecided(p) {
		return "orphan, left out"
	}
	return "orphan"
}

func (c *Conflicts) remaining() int {
	n := 0
	if len(c.reports) == 0 {
		return n
	}
	for _, p := range c.reports[0].Report.Items {
		if p.Kind == "conflict" && !c.isDecided(&p) {
			n++
		}
	}
	return n
}

func (c *Conflicts) summary() string {
	count := func(k string) int {
		n := 0
		for _, it := range c.rows {
			if p := c.pairOf(it); p != nil && p.Kind == k {
				n++
			}
		}
		return n
	}
	return fmt.Sprintf("%s, %d identical, %s", plural(count("conflict"), "conflict", "conflicts"), count("identical"), plural(count("orphan"), "orphan", "orphans"))
}

// autoLine is "N resolved automatically, M need you."
func (c *Conflicts) autoLine() string {
	if c.plan == nil {
		return ""
	}
	return fmt.Sprintf("%d resolved automatically, %d need you.", c.plan.Plan.Resolved, c.plan.Plan.NeedYou)
}

// ConflictSelected is the highlighted pair's host ("" on a file row),
// while the Conflicts view is open.
func (a *App) ConflictSelected() (string, bool) {
	if a.mode.kind != modeConflicts {
		return "", false
	}
	if p := a.mode.conflicts.pair(); p != nil {
		return p.Name, true
	}
	return "", true
}

func (a *App) openConflicts() {
	c := &Conflicts{confirm: -1}
	a.conflictsReport(c, false)
	a.mode = mode{kind: modeConflicts, conflicts: c}
	if a.autoProbe && c.unprobed() > 0 {
		a.probeConflicts(c, true)
	}
}

// unprobed is the sets whose values contradict and that no login decided.
func (c *Conflicts) unprobed() int {
	n := 0
	if c.plan != nil {
		for _, it := range c.plan.Plan.Items {
			if it.Rule == "not_probed" {
				n++
			}
		}
	}
	return n
}

// probeConflicts logs in to the sets that need you. With carry, the
// results of earlier logins stay and only unprobed sets are probed.
func (a *App) probeConflicts(c *Conflicts, carry bool) {
	params := map[string]any{"probe": true, "timeout": max(int(a.opts.ProbeTimeout.Seconds()), 1)}
	if carry && c.plan != nil {
		params["carry"] = c.plan.ID
	}
	a.startProbe(modeConflicts, "reconcile", params, func(r rpc.Response) {
		if r.Err != nil {
			a.setError(TUIError(r.Err))
			return
		}
		var plan reconPlan
		if json.Unmarshal(r.Result, &plan) == nil {
			var on *Pair
			if p := c.pair(); p != nil {
				copied := *p
				on = &copied
			}
			c.plan = &plan
			a.conflictsReport(c, true)
			for i, it := range c.rows {
				if p := c.pairOf(it); on != nil && p != nil && p.Name == on.Name && p.Copy.File == on.Copy.File {
					c.sel = i
				}
			}
			a.info("Probed. " + c.autoLine())
		}
	})
	a.info("Probing every set that needs you with an ssh login.")
}

// conflictsReport reads the pairs and the automatic plan again, keeping
// the highlight's position and, for unchanged blocks, the login results.
// The pairs that need you come first, then the ones the plan resolves.
func (a *App) conflictsReport(c *Conflicts, keepPlan bool) {
	var main reconReport
	if err := a.core.c.Into("reconcile_list", nil, &main); err != nil {
		a.setError(TUIError(err))
		return
	}
	if !keepPlan || c.plan == nil {
		var plan reconPlan
		params := map[string]any{}
		if c.plan != nil {
			params["carry"] = c.plan.ID
		}
		if err := a.core.c.Into("reconcile", params, &plan); err == nil {
			c.plan = &plan
		}
	}
	for _, p := range main.Report.Items {
		if i := a.fileIndex(p.Copy.File); i > 0 {
			known := false
			for _, f := range c.copyFiles {
				if f == p.Copy.File {
					known = true
				}
			}
			if !known {
				c.copyFiles = append(c.copyFiles, p.Copy.File)
			}
		}
	}
	var files []int
	var kept []string
	for _, f := range c.copyFiles {
		if i := a.fileIndex(f); i >= 0 {
			files = append(files, i)
			kept = append(kept, f)
		}
	}
	c.copyFiles = kept
	reports := []reconReport{main}
	for _, f := range files {
		var r reconReport
		if err := a.core.c.Into("reconcile_list", map[string]any{"files": []string{a.files[f].path}}, &r); err == nil && r.Report.Orphans > 0 {
			reports = append(reports, r)
		}
	}
	auto := func(p *Pair) bool {
		if c.plan == nil || p.Kind == "orphan" || c.isDecided(p) {
			return false
		}
		_, ok := c.plan.resolved(p.Name)
		return ok
	}
	var rows, resolved []item
	for _, kind := range []string{"conflict", "identical", "orphan"} {
		for ri, r := range reports {
			for ii := range r.Report.Items {
				p := &r.Report.Items[ii]
				if p.Kind != kind || (ri == 0) != (kind != "orphan") {
					continue
				}
				it := item{report: ri, index: ii, file: -1}
				if auto(p) {
					resolved = append(resolved, it)
				} else {
					rows = append(rows, it)
				}
			}
		}
	}
	for _, f := range files {
		listed := false
		for _, it := range append(append([]item{}, rows...), resolved...) {
			if p := (&Conflicts{reports: reports}).pairOf(it); p != nil && a.fileIndex(p.Copy.File) == f {
				listed = true
			}
		}
		if !listed {
			rows = append(rows, item{file: f})
		}
	}
	c.autoAt = len(rows)
	if !c.needOnly {
		rows = append(rows, resolved...)
	}
	c.reports, c.rows = reports, rows
	c.sel = max(0, min(c.sel, len(rows)-1))
	if c.pair() == nil {
		c.view = viewList
	}
}

func (c *Conflicts) copyFile(a *App) int {
	it, ok := c.item()
	if !ok {
		return -1
	}
	if it.file >= 0 {
		return it.file
	}
	if p := c.pairOf(it); p != nil {
		return a.fileIndex(p.Copy.File)
	}
	return -1
}

func remainingMessage(n int) string {
	switch n {
	case 0:
		return "no conflicts remain."
	case 1:
		return "1 conflict remains."
	}
	return fmt.Sprintf("%d conflicts remain.", n)
}

type decision struct {
	Host     string `json:"host"`
	Decision any    `json:"decision"`
}

func (a *App) reconcileApply(c *Conflicts, ri int, decisions []decision) {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	if err := a.reloadIfChanged(); err != nil {
		a.setError(TUIError(err))
		return
	}
	var out struct {
		Written
		Decided   []string `json:"decided"`
		Remaining int      `json:"remaining"`
	}
	err := a.core.c.Into("reconcile_decide", map[string]any{"report_id": c.reports[ri].ID, "decisions": decisions}, &out)
	if err != nil {
		if strings.Contains(err.Error(), " changed since the report; reconcile again.") {
			a.conflictsReport(c, false)
			a.setError(err.Error() + " Read the duplicates again.")
			return
		}
		a.setError(TUIError(err))
		return
	}
	a.reloadAll("")
	c.decided = append(c.decided, out.Decided...)
	a.conflictsReport(c, false)
	a.showSelectedHost()
	parts := append([]string{}, out.Messages...)
	if len(parts) > 0 {
		parts = parts[:len(parts)-1]
	}
	parts = append(parts, remainingMessage(c.remaining()))
	for _, w := range out.Warnings {
		parts = append(parts, "Warning: "+w)
	}
	a.success(strings.Join(parts, " "))
}

// conflictsApplyPlan writes every automatic resolution at once, as
// rustorm reconcile --apply does.
func (a *App) conflictsApplyPlan(c *Conflicts) {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	if c.plan == nil || c.plan.Plan.Resolved == 0 {
		a.info("Nothing resolves automatically. Press P to probe with an ssh login, or decide each pair.")
		return
	}
	if err := a.reloadIfChanged(); err != nil {
		a.setError(TUIError(err))
		return
	}
	var out struct {
		Written
		Summary string `json:"summary"`
	}
	if err := a.core.c.Into("reconcile_apply", map[string]any{"plan_id": c.plan.ID}, &out); err != nil {
		a.setError(TUIError(err))
		a.conflictsReport(c, false)
		return
	}
	a.reloadAll("")
	a.conflictsReport(c, false)
	a.showSelectedHost()
	text := out.Text()
	if out.Summary != "" {
		text += " " + out.Summary
	}
	a.success(text)
}

func (a *App) reconcileRetire(c *Conflicts, f int) {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	path := a.files[f].path
	if err := a.reloadIfChanged(); err != nil {
		a.setError(TUIError(err))
		return
	}
	if a.fileIndex(path) < 0 {
		a.conflictsReport(c, false)
		return
	}
	w, err := a.core.Write("retire", map[string]any{"file": path, "decided": c.decided})
	if err != nil {
		a.setError(TUIError(err))
		return
	}
	if err := a.reloadAll(""); err != nil {
		a.setError(TUIError(err))
		return
	}
	a.conflictsReport(c, false)
	a.success(w.Text())
}

func (a *App) handleConflicts(c *Conflicts, k Key) {
	a.msg = nil
	keep := func() { a.mode = mode{kind: modeConflicts, conflicts: c} }
	if c.help {
		if k.is("esc", "?", "q") {
			c.help = false
		}
		keep()
		return
	}
	if a.probing(modeConflicts) {
		// Moving and looking stay available; a decision waits.
		ch := k.ch()
		look := k.is("up", "down", "home", "end", "enter") || ch == 'g' || ch == 'G' || ch == '?' || ch == 's' || c.view == viewPair && k.is("esc")
		if !look {
			switch {
			case k.is("esc"):
				a.abandonProbe()
				a.info("Probes abandoned; nothing written.")
			case ch == 'S':
				a.stopProbe()
			default:
				a.info(probesRunning)
			}
			keep()
			return
		}
	}
	if c.confirm >= 0 {
		f := c.confirm
		c.confirm = -1
		if k.ch() == 'y' || k.ch() == 'Y' {
			a.reconcileRetire(c, f)
		} else {
			a.info("Not retired.")
		}
		keep()
		return
	}
	if c.view == viewKeys {
		a.handleKeyPicks(c, k)
		keep()
		return
	}
	it, _ := c.item()
	p := c.pair()
	ch := k.ch()
	last := max(len(c.rows)-1, 0)
	switch {
	case k.is("esc") && c.view == viewPair:
		c.view = viewList
	case k.is("esc"):
		return
	case ch == '?':
		c.help = true
	case k.is("down"):
		c.sel = min(c.sel+1, last)
	case k.is("up"):
		c.sel = max(c.sel-1, 0)
	case k.is("home") || ch == 'g':
		c.sel = 0
	case k.is("end") || ch == 'G':
		c.sel = last
	case k.is("enter") && p != nil:
		c.view = viewPair
	case ch == 'A':
		c.view = viewList
		a.conflictsApplyPlan(c)
	case ch == 'B':
		c.needOnly = !c.needOnly
		c.view = viewList
		c.sel = 0
		a.conflictsReport(c, true)
	case ch == 'T':
		if a.toggleAutoProbe() && c.unprobed() > 0 {
			a.probeConflicts(c, true)
		}
	case ch == 'P':
		if c.plan == nil || c.plan.Plan.NeedYou == 0 {
			a.info("Nothing to probe; nothing needs you.")
		} else {
			a.probeConflicts(c, false)
		}
	case ch == 's':
		if p != nil {
			c.sel = min(c.sel+1, last)
			a.info(p.Name + " skipped.")
		}
	case ch == 'l' || ch == 'c' || ch == 'a' || ch == 'k':
		if p == nil {
			a.setError("No pair here. Press R to retire the file.")
			break
		}
		n := p.Name
		var d any
		switch {
		case p.Kind == "identical":
			a.info(n + " is identical in both files. Press D to drop the identical copies.")
		case p.Kind == "conflict" && ch == 'k':
			c.view, c.picks = viewKeys, nil
		case p.Kind == "conflict" && ch == 'a':
			a.setError(n + " is not an orphan; only an orphan is added.")
		case p.Kind == "orphan" && (ch == 'c' || ch == 'k'):
			a.setError(n + " is an orphan. Press a to add it or l to leave it out.")
		case ch == 'l':
			d = "keep_live"
		case ch == 'c':
			d = "take_copy"
		default:
			d = "add"
		}
		if d != nil {
			c.view = viewList
			a.reconcileApply(c, it.report, []decision{{n, d}})
		}
	case ch == 'D':
		if f := c.copyFile(a); f >= 0 {
			var ds []decision
			for _, q := range c.reports[0].Report.Items {
				if q.Kind == "identical" && a.fileIndex(q.Copy.File) == f {
					ds = append(ds, decision{q.Name, "drop_identical"})
				}
			}
			if len(ds) == 0 {
				a.info(fmt.Sprintf("No identical copies in %s.", a.showPath(f)))
			} else {
				c.view = viewList
				a.reconcileApply(c, 0, ds)
			}
		}
	case ch == 'R':
		if f := c.copyFile(a); f >= 0 {
			if _, err := a.core.Write("retire", map[string]any{"file": a.files[f].path, "decided": c.decided, "check": true}); err != nil {
				a.setError(TUIError(err))
			} else {
				c.confirm = f
			}
		}
	}
	keep()
}

func (a *App) handleKeyPicks(c *Conflicts, k Key) {
	it, ok := c.item()
	p := c.pair()
	if !ok || p == nil {
		c.view = viewList
		return
	}
	switch {
	case k.is("esc"):
		c.view = viewPair
		return
	case k.is("backspace"):
		if len(c.picks) > 0 {
			c.picks = c.picks[:len(c.picks)-1]
		}
	case k.ch() == 'l':
		c.picks = append(c.picks, "live")
	case k.ch() == 'c':
		c.picks = append(c.picks, "copy")
	}
	if len(c.picks) < len(p.Keys) {
		return
	}
	var keys []map[string]string
	for i, kd := range p.Keys {
		keys = append(keys, map[string]string{"key": kd.Key, "pick": c.picks[i]})
	}
	c.view = viewList
	a.reconcileApply(c, it.report, []decision{{p.Name, map[string]any{"keys": keys}}})
}

func (a *App) conflictsHelpBar(c *Conflicts) string {
	switch {
	case c.help:
		return "Esc/?:close help"
	case a.probing(modeConflicts):
		return "probing  ?:help  Up/Down:move  Enter:pair  S:stop  Esc:abandon probes"
	case c.confirm >= 0:
		return "y:retire  any other key:cancel"
	case c.view == viewPair:
		return "l:keep live  c:take copy  k:key by key  a:add orphan  s:skip to next  D:drop identical  R:retire file  Esc:back to list"
	case c.view == viewKeys:
		return "l:live value  c:copy value  Backspace:undo pick  Esc:back"
	}
	return "?:help  A:apply auto  P:probe  Enter:pair  l:keep live  c:take copy  k:key by key  a:add orphan  s:skip  D:drop identical  R:retire file  Esc:back"
}

func showValues(t Theme, v []string) string {
	if len(v) == 0 {
		return t.Missing()
	}
	return strings.Join(v, ", ")
}

func (a *App) renderConflicts(b *screen.Buffer, area screen.Rect, c *Conflicts) {
	t := a.opts.Theme
	b.Clear(area)
	p := c.pair()
	var title string
	switch {
	case c.view == viewPair && p != nil:
		title = fmt.Sprintf("Duplicates  %s (%s)", p.Name, c.class(p))
	case c.view == viewKeys && p != nil:
		title = fmt.Sprintf("Duplicates  %s key by key", p.Name)
	default:
		title = "Duplicates  " + c.summary()
	}
	if pr := a.probe; pr != nil && pr.view == modeConflicts {
		title += fmt.Sprintf("  probing %d", pr.done)
	}
	inner := a.paneBlock(b, area, title, true)
	var foot []screen.Line
	if p != nil && p.Note != nil {
		foot = append(foot, screen.LS("note: "+*p.Note, t.Muted()))
	}
	if c.confirm >= 0 {
		foot = append(foot, screen.LS(fmt.Sprintf("Retire %s to ~/.ssh/retired/? [y/N]", a.showPath(c.confirm)), bold))
	}
	bodyH := max(inner.H-len(foot), 1)
	b.Paragraph(screen.Rect{X: inner.X, Y: inner.Y + bodyH, W: inner.W, H: len(foot)}, foot, 0)
	body := screen.Rect{X: inner.X, Y: inner.Y, W: inner.W, H: bodyH}
	switch {
	case c.view == viewPair && p != nil:
		a.renderPair(b, body, p)
	case c.view == viewKeys && p != nil:
		lines := []screen.Line{screen.LS("  "+padRight("key", 22)+padRight("live", 40)+padRight("copy", 40)+"pick", bold)}
		for i, kd := range p.Keys {
			pick := ""
			switch {
			case i < len(c.picks):
				pick = c.picks[i]
			case i == len(c.picks):
				pick = "l / c ?"
			}
			marker := " "
			if i == len(c.picks) {
				marker = ">"
			}
			text := marker + " " + padRight(kd.Key, 22) + padRight(elideStart(showValues(t, kd.Live), 38, t.Ellipsis()), 40) + padRight(elideStart(showValues(t, kd.Copy), 38, t.Ellipsis()), 40) + pick
			if i == len(c.picks) {
				lines = append(lines, screen.LS(text, bold))
			} else {
				lines = append(lines, screen.L(text))
			}
		}
		b.Paragraph(body, lines, 0)
	default:
		a.renderConflictList(b, body, c)
	}
}

func (a *App) renderConflictList(b *screen.Buffer, area screen.Rect, c *Conflicts) {
	t := a.opts.Theme
	var head []screen.Line
	if c.plan != nil && len(c.plan.Plan.Items) > 0 {
		head = append(head, screen.LS(c.autoLine(), bold))
		for _, it := range c.plan.Plan.Items {
			if it.Outcome == "resolved" {
				head = append(head, screen.LS("  "+it.Name+": "+it.Reason+".", t.Muted()))
			}
		}
		if c.plan.Plan.Resolved > 0 {
			head = append(head, screen.LS("  A applies every automatic resolution in one write.", t.Muted()))
		}
		head = append(head, screen.L(""))
		if room := area.H / 2; len(head) > room && room > 2 {
			more := len(head) - room + 1
			head = append(head[:room-1], screen.LS(fmt.Sprintf("  … and %d more", more), t.Muted()))
		}
	}
	b.Paragraph(area, head, 0)
	area = screen.Rect{X: area.X, Y: area.Y + len(head), W: area.W, H: max(area.H-len(head), 0)}
	if len(c.rows) == 0 {
		msg := "no host is defined in two workspace files."
		if c.plan != nil && len(c.plan.Plan.Items) > 0 {
			msg = "nothing needs you."
		}
		b.Paragraph(area, []screen.Line{screen.L(msg)}, 0)
		return
	}
	w := func(n int) int { return max(area.W-4, 0) * n / 100 }
	hw, fw := w(20), w(28)
	lines := []screen.Line{screen.LS("  "+padRight("host", hw)+padRight("live", fw)+padRight("copy", fw)+"kind", bold)}
	at := 0 // the highlighted row's line
	cut := func(s string, n int) string { return elideStart(s, max(n-1, 0), t.Ellipsis()) }
	for i := range c.rows {
		if i == c.autoAt {
			if i > 0 {
				lines = append(lines, screen.L(""))
			}
			lines = append(lines, screen.LS("  resolved automatically; decide one only to override it", t.Muted()))
		}
		if i == c.sel {
			at = len(lines)
		}
		it := c.rows[i]
		var text string
		if p := c.pairOf(it); p != nil {
			live := t.Missing()
			if p.Live != nil {
				live = fmt.Sprintf("%s:%d", a.displayPath(p.Live.File), p.Live.Line)
			}
			cp := fmt.Sprintf("%s:%d", a.displayPath(p.Copy.File), p.Copy.Line)
			kind := c.class(p)
			if c.plan != nil {
				for _, pi := range c.plan.Plan.Items {
					if pi.Outcome == "need_you" && p.answersTo(pi.Name) && !c.isDecided(p) {
						kind += "  " + pi.Reason
					}
				}
			}
			text = "  " + padRight(cut(p.Name, hw), hw) + padRight(cut(live, fw), fw) + padRight(cut(cp, fw), fw) + kind
		} else {
			text = "  " + padRight(t.Missing(), hw) + padRight(t.Missing(), fw) + padRight(cut(a.showPath(it.file), fw), fw) + "nothing left to decide; R retires it"
		}
		st := screen.Plain
		if i == c.sel {
			st = st.R()
		}
		lines = append(lines, screen.LS(text, st))
	}
	// The column titles stay; the rows scroll under them.
	b.Paragraph(screen.Rect{X: area.X, Y: area.Y, W: area.W, H: min(area.H, 1)}, lines[:1], 0)
	rest := screen.Rect{X: area.X, Y: area.Y + 1, W: area.W, H: max(area.H-1, 0)}
	b.Paragraph(rest, lines[1:], max(at-1-(rest.H-1), 0))
}

func (a *App) renderPair(b *screen.Buffer, area screen.Rect, p *Pair) {
	t := a.opts.Theme
	keysH := 0
	if len(p.Keys) > 0 {
		keysH = len(p.Keys) + 1
	}
	topH := max(area.H-keysH, 3)
	topH = min(topH, area.H)
	lw, _ := split2(area.W)
	liveText := ""
	if p.Live != nil {
		liveText = p.Live.Text
	}
	side := func(r screen.Rect, title, text, other string, st screen.Style) {
		in := b.Box(r, screen.L(title), false)
		var ls []screen.Line
		for _, m := range markedLines(text, other) {
			if m.differs {
				ls = append(ls, screen.LS(m.line, st))
			} else {
				ls = append(ls, screen.L(m.line))
			}
		}
		b.Paragraph(in, ls, 0)
	}
	left := screen.Rect{X: area.X, Y: area.Y, W: lw, H: topH}
	if p.Live != nil {
		side(left, fmt.Sprintf(" live %s:%d ", a.displayPath(p.Live.File), p.Live.Line), liveText, p.Copy.Text, t.Error())
	} else {
		in := b.Box(left, screen.L(" live "), false)
		b.Paragraph(in, []screen.Line{screen.LS("no other file defines it", t.Muted())}, 0)
	}
	side(screen.Rect{X: area.X + lw, Y: area.Y, W: area.W - lw, H: topH}, fmt.Sprintf(" copy %s:%d ", a.displayPath(p.Copy.File), p.Copy.Line), p.Copy.Text, liveText, t.Success().B())
	if len(p.Keys) > 0 {
		lines := []screen.Line{screen.LS("differs in:", bold)}
		for _, k := range p.Keys {
			lines = append(lines, screen.L(fmt.Sprintf("  %s: %s | %s", k.Key, showValues(t, k.Live), showValues(t, k.Copy))))
		}
		b.Paragraph(screen.Rect{X: area.X, Y: area.Y + topH, W: area.W, H: area.H - topH}, lines, 0)
	}
}

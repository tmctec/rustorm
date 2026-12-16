package app

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/screen"
)

type combineStep int

const (
	stepFiles combineStep = iota
	stepPreview
)

type entryKind int

const (
	entryNone entryKind = iota
	entryAddPath
	entryOutput
	entrySection
)

// PreviewConflict is one host two inputs define, as combine_preview
// reports it.
type PreviewConflict struct {
	Name       string  `json:"name"`
	Decision   *string `json:"decision"`
	Explicit   bool    `json:"explicit"`
	First      string  `json:"first"`
	Second     string  `json:"second"`
	FirstText  string  `json:"first_text"`
	SecondText string  `json:"second_text"`
	Reason     *string `json:"reason"`
	Rule       *string `json:"rule"`
	// Merged is the merged block, when its changes mix the two.
	Merged *string `json:"merged"`
	// Changes counts the runs of differing lines in Rows.
	Changes int       `json:"changes"`
	Rows    []diffRow `json:"rows"`
}

// diffRow is one row of the two blocks side by side: a line of each, or of
// the one side that has it. Change is the run of differing lines it is in.
type diffRow struct {
	Earlier *string    `json:"earlier"`
	Later   *string    `json:"later"`
	Kind    string     `json:"kind"`
	Change  *int       `json:"change"`
	Spans   *[2][2]int `json:"spans"`
}

// The side a change takes its lines from.
const (
	takeEarlier = "earlier"
	takeLater   = "later"
	takeBoth    = "both"
)

type combinePreview struct {
	Conflicts []PreviewConflict `json:"conflicts"`
	Report    struct {
		Added []struct {
			Key   string `json:"key"`
			Value string `json:"value"`
			From  string `json:"from"`
		} `json:"added"`
		Skipped []struct {
			Key   string `json:"key"`
			Value string `json:"value"`
			From  string `json:"from"`
			Kept  string `json:"kept"`
		} `json:"skipped"`
		Includes []struct {
			Pattern string `json:"pattern"`
			File    string `json:"file"`
			Loads   string `json:"loads"`
		} `json:"includes"`
		Resolved []struct {
			Name   string `json:"name"`
			Reason string `json:"reason"`
		} `json:"resolved"`
		NeedYou []struct {
			Name   string `json:"name"`
			Reason string `json:"reason"`
		} `json:"need_you"`
	} `json:"report"`
	Retirable []string `json:"retirable"`
	Text      string   `json:"text"`
}

// Combine is the Combine view (M): the files picked for a merge, the
// output, the per-host decisions and the core's preview (docs/cli.md,
// combine).
type Combine struct {
	candidates []string
	chosen     []int
	sel        int
	output     string
	retire     bool
	decisions  map[string]string // name -> keep | replace
	// takes is the side of each change of a conflict decided change by
	// change; a host is in decisions or here, never both.
	takes     map[string][]string
	sections  map[string]string // file -> the section its hosts join
	change    int               // the highlighted change of the conflict
	preview   *combinePreview
	previewID int
	conflict  int
	scroll    int
	step      combineStep
	entry     entryKind
	text      string
	help      bool
}

func (c *Combine) request() map[string]any {
	var inputs []string
	for _, i := range c.chosen {
		inputs = append(inputs, c.candidates[i])
	}
	var keep, replace []string
	for n, d := range c.decisions {
		if d == "keep" {
			keep = append(keep, n)
		} else {
			replace = append(replace, n)
		}
	}
	sortFold(keep)
	sortFold(replace)
	p := map[string]any{"inputs": inputs, "policy": "auto", "keep": keep, "replace": replace, "retire": c.retire}
	if c.output != "" {
		p["output"] = c.output
	}
	sections := map[string]string{}
	for _, f := range inputs {
		if s := c.sections[f]; s != "" {
			sections[f] = s
		}
	}
	if len(sections) > 0 {
		p["sections"] = sections
	}
	if len(c.takes) > 0 {
		p["takes"] = c.takes
	}
	return p
}

func (c *Combine) role(i int) string {
	for p, x := range c.chosen {
		if x == i {
			if p == 0 {
				return "base"
			}
			return fmt.Sprintf("input %d", p)
		}
	}
	return ""
}

func (c *Combine) toggle() {
	for p, x := range c.chosen {
		if x == c.sel {
			c.chosen = append(c.chosen[:p], c.chosen[p+1:]...)
			return
		}
	}
	if c.sel < len(c.candidates) {
		c.chosen = append(c.chosen, c.sel)
	}
}

func (c *Combine) makeBase() {
	var rest []int
	for _, x := range c.chosen {
		if x != c.sel {
			rest = append(rest, x)
		}
	}
	c.chosen = append([]int{c.sel}, rest...)
}

func (c *Combine) addPath(path string) {
	i := -1
	for j, p := range c.candidates {
		if p == path {
			i = j
		}
	}
	if i < 0 {
		c.candidates = append(c.candidates, path)
		i = len(c.candidates) - 1
	}
	picked := false
	for _, x := range c.chosen {
		if x == i {
			picked = true
		}
	}
	if !picked {
		c.chosen = append(c.chosen, i)
	}
	c.sel = i
}

// outputPath is the file the result goes to: the output, else the base.
func (c *Combine) outputPath() string {
	if c.output != "" {
		return c.output
	}
	if len(c.chosen) > 0 {
		return c.candidates[c.chosen[0]]
	}
	return ""
}

// resolved is the names the preview resolved automatically.
func (c *Combine) resolved() map[string]string {
	out := map[string]string{}
	if c.preview == nil {
		return out
	}
	for _, r := range c.preview.Report.Resolved {
		if _, mine := c.decisions[r.Name]; !mine {
			out[r.Name] = r.Reason
		}
	}
	return out
}

// listed is the conflicts the preview lists to decide: every one not
// resolved automatically.
func (c *Combine) listed() []PreviewConflict {
	if c.preview == nil {
		return nil
	}
	auto := c.resolved()
	var out []PreviewConflict
	for _, k := range c.preview.Conflicts {
		if _, ok := auto[k.Name]; !ok {
			out = append(out, k)
		}
	}
	return out
}

func (c *Combine) undecided() int {
	n := 0
	if c.preview != nil {
		for _, k := range c.preview.Conflicts {
			if k.Decision == nil {
				n++
			}
		}
	}
	return n
}

func (c *Combine) decide(d string) string {
	l := c.listed()
	if c.conflict >= len(l) {
		return ""
	}
	name := l[c.conflict].Name
	c.decisions[name] = d
	delete(c.takes, name)
	return name
}

// highlighted is the conflict the cursor is on, nil for none.
func (c *Combine) highlighted() *PreviewConflict {
	if l := c.listed(); c.conflict < len(l) {
		return &l[c.conflict]
	}
	return nil
}

// takesOf is the side each change of k takes: all earlier under keep, all
// later under replace, the choices of a merged block; nil while undecided.
func (c *Combine) takesOf(k *PreviewConflict) []string {
	if t := c.takes[k.Name]; len(t) == k.Changes {
		return t
	}
	side := ""
	switch c.decisions[k.Name] {
	case "keep":
		side = takeEarlier
	case "replace":
		side = takeLater
	default:
		return nil
	}
	out := make([]string, k.Changes)
	for i := range out {
		out[i] = side
	}
	return out
}

// take takes side for the highlighted change. Every other change keeps its
// side, the earlier one while undecided. One side throughout is keep or
// replace.
func (c *Combine) take(k *PreviewConflict, side string) {
	takes := append([]string{}, c.takesOf(k)...)
	for len(takes) < k.Changes {
		takes = append(takes, takeEarlier)
	}
	takes[c.change] = side
	delete(c.decisions, k.Name)
	delete(c.takes, k.Name)
	switch {
	case countOf(takes, takeEarlier) == len(takes):
		c.decisions[k.Name] = "keep"
	case countOf(takes, takeLater) == len(takes):
		c.decisions[k.Name] = "replace"
	default:
		c.takes[k.Name] = takes
	}
}

func countOf(list []string, s string) int {
	n := 0
	for _, x := range list {
		if x == s {
			n++
		}
	}
	return n
}

// stateText is what k writes, in words: "merged: 1 change from the earlier
// block, 1 from the later".
func (c *Combine) stateText(k *PreviewConflict) string {
	takes := c.takesOf(k)
	switch {
	case c.decisions[k.Name] == "keep":
		return "the earlier block stays"
	case c.decisions[k.Name] == "replace":
		return "the later block replaces the earlier one"
	case takes == nil:
		return "undecided"
	}
	s := fmt.Sprintf("merged: %s from the earlier block, %d from the later",
		plural(countOf(takes, takeEarlier), "change", "changes"), countOf(takes, takeLater))
	if n := countOf(takes, takeBoth); n > 0 {
		s += fmt.Sprintf(", %d from both", n)
	}
	return s
}

// unprobed is the undecided conflicts whose values contradict and that no
// login decided.
func (c *Combine) unprobed() int {
	n := 0
	for _, k := range c.listed() {
		if k.Decision == nil && deref(k.Rule) == "not_probed" {
			n++
		}
	}
	return n
}

// CombineConflict is the highlighted conflict's name in the preview.
func (a *App) CombineConflict() string {
	if a.mode.kind != modeCombine {
		return ""
	}
	c := a.mode.combine
	if l := c.listed(); c.conflict < len(l) {
		return l[c.conflict].Name
	}
	return ""
}

func expandHome(text, home string) string {
	switch {
	case (strings.HasPrefix(text, "~/") || filepath.Separator == '\\' && strings.HasPrefix(text, `~\`)) && home != "":
		return filepath.Join(home, text[2:])
	case text == "~" && home != "":
		return home
	}
	if p, err := filepath.Abs(text); err == nil {
		return p
	}
	return text
}

func (a *App) openCombine() {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	c := &Combine{chosen: []int{0}, decisions: map[string]string{}, takes: map[string][]string{}, sections: map[string]string{}}
	for _, f := range a.files {
		c.candidates = append(c.candidates, f.path)
	}
	a.mode = mode{kind: modeCombine, combine: c}
}

// combinePreview previews the merge with the decisions made. The results
// of earlier logins carry over, except when the probe is asked for again.
func (a *App) combinePreview(c *Combine, probe bool) bool {
	return a.combinePreviewWith(c, probe, !probe)
}

func (a *App) combinePreviewWith(c *Combine, probe, carry bool) bool {
	request := func() map[string]any {
		p := c.request()
		if carry && c.previewID > 0 {
			p["carry"] = c.previewID
		}
		return p
	}
	params := request()
	if probe {
		params["probe"] = true
		params["timeout"] = max(int(a.opts.ProbeTimeout.Seconds()), 1)
		p := a.startProbe(modeCombine, "combine_preview", params, func(r rpc.Response) {
			if r.Err != nil {
				a.setError(TUIError(r.Err))
				return
			}
			if a.takePreview(c, r.Result) {
				a.info("Probed the conflicts. " + c.autoLine())
			}
		})
		p.total = len(c.listed())
		a.info("Probing the conflicts.")
		return true
	}
	raw, err := a.core.c.Call("combine_preview", params)
	if err != nil && len(c.decisions)+len(c.takes) > 0 {
		// A decision that no longer fits a conflict is dropped.
		saved, savedTakes := c.decisions, c.takes
		c.decisions, c.takes = map[string]string{}, map[string][]string{}
		if bare, e2 := a.core.c.Call("combine_preview", request()); e2 == nil {
			var out struct {
				Preview combinePreview `json:"preview"`
			}
			json.Unmarshal(bare, &out)
			for n, d := range saved {
				for _, k := range out.Preview.Conflicts {
					if k.Name == n {
						c.decisions[n] = d
					}
				}
			}
			for n, t := range savedTakes {
				for _, k := range out.Preview.Conflicts {
					if k.Name == n && k.Changes == len(t) {
						c.takes[n] = t
					}
				}
			}
			raw, err = a.core.c.Call("combine_preview", request())
		} else {
			c.decisions, c.takes = saved, savedTakes
		}
	}
	if err != nil {
		a.setError(TUIError(err))
		return false
	}
	return a.takePreview(c, raw)
}

func (a *App) takePreview(c *Combine, raw json.RawMessage) bool {
	var out struct {
		PreviewID int            `json:"preview_id"`
		Preview   combinePreview `json:"preview"`
	}
	if err := json.Unmarshal(raw, &out); err != nil {
		a.setError(err.Error())
		return false
	}
	c.preview = &out.Preview
	c.previewID = out.PreviewID
	c.conflict = max(0, min(c.conflict, len(c.listed())-1))
	if k := c.highlighted(); k != nil {
		c.change = max(0, min(c.change, k.Changes-1))
	}
	return true
}

// autoLine is "N resolved automatically, M need you."
func (c *Combine) autoLine() string {
	if c.preview == nil {
		return ""
	}
	return fmt.Sprintf("%d resolved automatically, %d need you.", len(c.resolved()), c.undecided())
}

func (a *App) combineWrite(c *Combine) bool {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return false
	}
	if c.preview == nil {
		return false
	}
	if u := c.undecided(); u > 0 {
		left := fmt.Sprintf("%d conflicts are", u)
		if u == 1 {
			left = "1 conflict is"
		}
		a.setError(left + " left undecided; nothing written. Press k to keep or r to replace each one.")
		return false
	}
	var out struct {
		Output string `json:"output"`
		Report struct {
			Added []struct {
				Key, Value, From string
			} `json:"added"`
			Skipped []struct {
				Key, Value, From, Kept string
			} `json:"skipped"`
			Includes []struct {
				Pattern, File, Loads string
			} `json:"includes"`
		} `json:"report"`
		Messages []string `json:"messages"`
		Summary  string   `json:"summary"`
		Retired  []struct {
			From    string  `json:"from"`
			To      *string `json:"to"`
			Message string  `json:"message"`
		} `json:"retired"`
	}
	if err := a.core.c.Into("combine_commit", map[string]any{"preview_id": c.previewID}, &out); err != nil {
		msg := err.Error()
		if i := strings.Index(msg, " changed since the preview; preview again."); i > 0 {
			if a.combinePreview(c, false) {
				a.setError(msg[:i] + " changed since the preview; the preview is read again. Check it, then press Enter.")
			}
			return false
		}
		a.setError(TUIError(err))
		return false
	}
	var parts []string
	for _, x := range out.Report.Added {
		parts = append(parts, fmt.Sprintf("Host *: %s %s added from %s.", x.Key, x.Value, x.From))
	}
	for _, x := range out.Report.Skipped {
		parts = append(parts, fmt.Sprintf("Host *: %s %s from %s skipped, keeping %s.", x.Key, x.Value, x.From, x.Kept))
	}
	moved := func(p string) bool {
		for _, r := range out.Retired {
			if r.To != nil && r.From == p {
				return true
			}
		}
		return false
	}
	for _, w := range out.Report.Includes {
		if !moved(w.Loads) {
			parts = append(parts, fmt.Sprintf("Warning: Include %s in %s still loads %s.", w.Pattern, w.File, w.Loads))
		}
	}
	auto := c.resolved()
	for _, m := range out.Messages {
		name := strings.SplitN(m, ":", 2)[0]
		if _, ok := auto[name]; ok {
			parts = append(parts, m)
		}
	}
	parts = append(parts, out.Summary)
	for _, r := range out.Retired {
		parts = append(parts, r.Message)
	}
	if err := a.reloadAll(""); err != nil {
		parts = append(parts, "Warning: "+TUIError(err))
	}
	a.showSelectedHost()
	a.success(strings.Join(parts, " "))
	return true
}

func (a *App) handleCombine(c *Combine, k Key) {
	a.msg = nil
	keep := func() { a.mode = mode{kind: modeCombine, combine: c} }
	if c.help {
		if k.is("esc", "?", "q") {
			c.help = false
		}
		keep()
		return
	}
	if a.probing(modeCombine) {
		// Moving and scrolling stay available; a decision waits.
		ch := k.ch()
		look := k.is("up", "down", "home", "end", "pgup", "pgdown", "tab", "shift+tab") || ch == 'g' || ch == 'G' || ch == '?'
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
	if c.entry != entryNone {
		a.combineEntry(c, k)
		keep()
		return
	}
	ch := k.ch()
	switch c.step {
	case stepFiles:
		last := max(len(c.candidates)-1, 0)
		switch {
		case k.is("esc"):
			a.info("Combine cancelled; nothing written.")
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
		case k.is("space"):
			c.toggle()
		case ch == 'b':
			c.makeBase()
		case ch == 't':
			c.entry, c.text = entryAddPath, ""
		case ch == 's':
			if c.sel < len(c.candidates) && c.role(c.sel) == "" {
				a.setError("Pick the file first. Space picks the highlighted file.")
			} else if c.sel < len(c.candidates) {
				c.entry, c.text = entrySection, c.sections[c.candidates[c.sel]]
			}
		case ch == 'T':
			a.toggleAutoProbe()
		case ch == 'o':
			c.entry, c.text = entryOutput, ""
			if c.output != "" {
				c.text = a.displayPath(c.output)
			}
		case k.is("enter"):
			if len(c.chosen) < 2 {
				a.setError("Pick a base and at least one more file. Space picks the highlighted file.")
			} else if a.combinePreview(c, false) {
				c.step = stepPreview
				c.scroll, c.change = 0, 0
				if a.autoProbe && c.unprobed() > 0 {
					a.combinePreviewWith(c, true, true)
				}
			}
		}
	case stepPreview:
		last := max(len(c.listed())-1, 0)
		was := c.conflict
		defer func() {
			if c.conflict != was {
				c.change = 0
			}
		}()
		switch {
		case k.is("tab"), k.is("shift+tab"):
			if on := c.highlighted(); on != nil && on.Changes > 0 {
				step := 1
				if k.is("shift+tab") {
					step = on.Changes - 1
				}
				c.change = (c.change + step) % on.Changes
			}
		case k.is("left"), k.is("right"), ch == 'b':
			on := c.highlighted()
			if on == nil || on.Changes == 0 {
				a.info("No change to take.")
				break
			}
			side := takeBoth
			if k.is("left") {
				side = takeEarlier
			} else if k.is("right") {
				side = takeLater
			}
			name := on.Name
			c.take(on, side)
			if a.combinePreview(c, false) {
				if on := c.highlighted(); on != nil {
					a.info(name + ": " + c.stateText(on) + ".")
				}
			}
		case ch == 'T':
			if a.toggleAutoProbe() && c.unprobed() > 0 {
				a.combinePreviewWith(c, true, true)
			}
		case k.is("esc"):
			c.step = stepFiles
		case ch == '?':
			c.help = true
		case k.is("down"):
			c.conflict = min(c.conflict+1, last)
		case k.is("up"):
			c.conflict = max(c.conflict-1, 0)
		case k.is("home") || ch == 'g':
			c.conflict = 0
		case k.is("end") || ch == 'G':
			c.conflict = last
		case k.is("pgdown"):
			c.scroll += 10
		case k.is("pgup"):
			c.scroll = max(c.scroll-10, 0)
		case ch == 'k' || ch == 'r':
			d := "keep"
			if ch == 'r' {
				d = "replace"
			}
			if name := c.decide(d); name != "" {
				if a.combinePreview(c, false) {
					if ch == 'k' {
						a.info(name + ": the earlier block stays.")
					} else {
						a.info(name + ": the later block replaces the earlier one.")
					}
				}
			} else {
				a.info("No conflict to decide.")
			}
		case ch == 'P':
			if c.undecided() == 0 {
				a.info("Nothing to probe; every conflict is decided.")
			} else {
				a.combinePreview(c, true)
			}
		case ch == 'R':
			c.retire = !c.retire
			if !a.combinePreview(c, false) {
				break
			}
			var movable []string
			for _, f := range c.preview.Retirable {
				movable = append(movable, a.displayPath(f))
			}
			switch {
			case !c.retire:
				a.info("Retire off: every input stays where it is.")
			case len(movable) == 0:
				a.info("Retire on: no Include loads a later input, so none moves.")
			default:
				a.info("Retire on: " + joinAnd(movable) + " moves to ~/.ssh/retired/ after the write.")
			}
		case k.is("enter"):
			if a.combineWrite(c) {
				return
			}
		}
	}
	keep()
}

func joinAnd(items []string) string {
	switch len(items) {
	case 0:
		return ""
	case 1:
		return items[0]
	case 2:
		return items[0] + " and " + items[1]
	}
	return strings.Join(items[:len(items)-1], ", ") + " and " + items[len(items)-1]
}

func (a *App) combineEntry(c *Combine, k Key) {
	switch {
	case k.is("esc"):
		c.entry = entryNone
	case k.is("backspace"):
		if rs := []rune(c.text); len(rs) > 0 {
			c.text = string(rs[:len(rs)-1])
		}
	case k.is("enter"):
		typed := strings.TrimSpace(c.text)
		if c.entry == entrySection {
			c.entry = entryNone
			f := c.candidates[c.sel]
			c.sections[f] = typed
			if typed == "" {
				a.info(a.displayPath(f) + " keeps its own sections.")
			} else {
				a.info("Every host of " + a.displayPath(f) + " joins section " + typed + ".")
			}
			return
		}
		isOutput := c.entry == entryOutput
		c.entry = entryNone
		if isOutput {
			c.output = ""
			if typed != "" {
				c.output = expandHome(typed, a.opts.Home)
			}
			a.info("Output: " + a.displayPath(c.outputPath()) + ".")
		} else if typed != "" {
			path := expandHome(typed, a.opts.Home)
			if st, err := os.Stat(path); err == nil && st.Mode().IsRegular() {
				c.addPath(path)
			} else {
				a.setError(typed + " is not a file. Type the path of a config file.")
			}
		}
	case k.ch() != 0:
		c.text += string(k.ch())
	}
}

func (a *App) combineHelpBar(c *Combine) string {
	switch {
	case c.help:
		return "Esc/?:close help"
	case a.probing(modeCombine):
		return "probing  ?:help  Up/Down:conflict  PgDn:scroll  S:stop  Esc:abandon probes"
	case c.entry == entrySection:
		return "type a section name  Enter:keep  Esc:cancel"
	case c.entry != entryNone:
		return "type a path  Enter:keep  Esc:cancel"
	case c.step == stepFiles:
		return "?:help  Up/Down:move  Space:pick/unpick  b:make base  t:type a path  s:section  o:output  Enter:preview  Esc:cancel"
	}
	return "?:help  Up/Down:conflict  k:keep  r:replace  Tab:change  Left/Right/b:take earlier/later/both  P:probe  R:retire  PgDn:scroll  Enter:write  Esc:back"
}

// markedLines is each line of text and whether other lacks it (blank
// lines never differ).
func markedLines(text, other string) []struct {
	line    string
	differs bool
} {
	norm := func(l string) string {
		w := strings.Fields(l)
		if len(w) == 0 {
			return ""
		}
		w[0] = strings.ToLower(w[0])
		return strings.Join(w, " ")
	}
	theirs := map[string]bool{}
	for _, l := range splitLines(other) {
		theirs[norm(l)] = true
	}
	var out []struct {
		line    string
		differs bool
	}
	for _, l := range splitLines(text) {
		n := norm(l)
		out = append(out, struct {
			line    string
			differs bool
		}{l, n != "" && !theirs[n]})
	}
	return out
}

// splitLines splits like Rust's str::lines: no trailing empty line.
func splitLines(s string) []string {
	if s == "" {
		return nil
	}
	s = strings.TrimSuffix(s, "\n")
	parts := strings.Split(s, "\n")
	for i, p := range parts {
		parts[i] = strings.TrimSuffix(p, "\r")
	}
	return parts
}

func (a *App) renderCombine(b *screen.Buffer, area screen.Rect, c *Combine) {
	b.Clear(area)
	output := a.displayPath(c.outputPath())
	title := "Combine  pick the base and the files to merge into it"
	if c.step == stepPreview && c.preview != nil {
		title = fmt.Sprintf("Combine  preview into %s  %s, %d undecided", output, plural(len(c.preview.Conflicts), "conflict", "conflicts"), c.undecided())
	}
	if p := a.probe; p != nil && p.view == modeCombine {
		title += fmt.Sprintf("  probing %d", p.done)
	}
	inner := a.paneBlock(b, area, title, true)
	if c.step == stepPreview && c.preview != nil {
		a.renderCombinePreview(b, inner, c)
	} else {
		a.renderCombineFiles(b, inner, c, output)
	}
}

func (a *App) renderCombineFiles(b *screen.Buffer, r screen.Rect, c *Combine, output string) {
	t := a.opts.Theme
	lines := []screen.Line{screen.LS("  "+padRight("role", 10)+"file", bold)}
	for i, p := range c.candidates {
		text := "  " + padRight(c.role(i), 10) + a.displayPath(p)
		if s := c.sections[p]; s != "" && c.role(i) != "" {
			text += "  section: " + s
		}
		if i == c.sel {
			lines = append(lines, screen.LS(text, screen.Plain.R()))
		} else {
			lines = append(lines, screen.L(text))
		}
	}
	lines = append(lines, screen.L(""))
	note := ""
	if c.output == "" {
		note = " (the base)"
	}
	lines = append(lines, screen.L("  "+padRight("output", 10)+output+note))
	switch c.entry {
	case entryAddPath:
		lines = append(lines, screen.LS("  Add file: "+c.text+t.Caret(), bold))
	case entrySection:
		lines = append(lines, screen.LS("  Section for "+a.displayPath(c.candidates[c.sel])+" (empty: its own sections): "+c.text+t.Caret(), bold))
	case entryOutput:
		lines = append(lines, screen.LS("  Output (empty: the base): "+c.text+t.Caret(), bold))
	}
	b.Paragraph(r, lines, 0)
}

func (a *App) renderCombinePreview(b *screen.Buffer, r screen.Rect, c *Combine) {
	t := a.opts.Theme
	p := c.preview
	var lines []screen.Line
	for _, x := range p.Report.Added {
		lines = append(lines, screen.L(fmt.Sprintf("Host *: %s %s added from %s.", x.Key, x.Value, a.displayPath(x.From))))
	}
	for _, x := range p.Report.Skipped {
		lines = append(lines, screen.L(fmt.Sprintf("Host *: %s %s from %s skipped, keeping %s.", x.Key, x.Value, a.displayPath(x.From), x.Kept)))
	}
	retiring := func(f string) bool {
		if !c.retire {
			return false
		}
		for _, x := range p.Retirable {
			if x == f {
				return true
			}
		}
		return false
	}
	for _, w := range p.Report.Includes {
		if !retiring(w.Loads) {
			lines = append(lines, screen.LS(fmt.Sprintf("Warning: Include %s in %s still loads %s.", w.Pattern, a.displayPath(w.File), a.displayPath(w.Loads)), bold))
		}
	}
	var movable []string
	for _, f := range p.Retirable {
		movable = append(movable, a.displayPath(f))
	}
	switch {
	case !c.retire:
		lines = append(lines, screen.L("retire: off"))
	case len(movable) == 0:
		lines = append(lines, screen.L("retire: on; no Include loads a later input, so none moves"))
	default:
		lines = append(lines, screen.L("retire: on; moves "+joinAnd(movable)))
	}
	lines = append(lines, screen.L(c.autoLine()))
	auto := c.resolved()
	for _, k := range p.Conflicts {
		if reason, ok := auto[k.Name]; ok {
			lines = append(lines, screen.LS(fmt.Sprintf("  %s: %s.", k.Name, reason), t.Muted()))
		}
	}
	lines = append(lines, screen.L(""))
	listed := c.listed()
	if len(listed) == 0 {
		if len(p.Conflicts) == 0 {
			lines = append(lines, screen.L("no conflicts."))
		} else {
			lines = append(lines, screen.L("nothing needs you."))
		}
	} else {
		w := func(n int) int { return max(r.W-4, 0) * n / 100 }
		hw, dw, fw := w(20), 12, w(30)
		lines = append(lines, screen.LS("  "+padRight("conflict", hw)+padRight("decision", dw)+padRight("earlier", fw)+"later", bold))
		for i, k := range listed {
			decision := "undecided"
			if k.Decision != nil {
				decision = *k.Decision
			}
			if k.Merged != nil {
				decision = "merged"
			}
			cut := func(s string, n int) string { return elideStart(s, max(n-1, 0), t.Ellipsis()) }
			mark := " "
			if i == c.conflict {
				mark = ">"
			}
			text := mark + " " + padRight(cut(k.Name, hw), hw) + padRight(decision, dw) + padRight(cut(a.displayPath(k.First), fw), fw) + a.displayPath(k.Second)
			st := screen.Plain
			if i == c.conflict {
				st = st.R()
			}
			if k.Decision == nil {
				st = st.Patch(t.Error())
			}
			if k.Decision == nil && k.Reason != nil {
				text += "  " + *k.Reason
			}
			lines = append(lines, screen.LS(text, st))
		}
	}
	half := r.H / 2
	topH := min(len(lines), max(half, 3))
	topH = min(topH, r.H)
	var conflict *PreviewConflict
	if c.conflict < len(listed) {
		conflict = &listed[c.conflict]
	}
	blocksH := 0
	if conflict != nil {
		blocksH = min(len(conflict.Rows)+2, max(r.H-topH, 0)/2)
	}
	b.Paragraph(screen.Rect{X: r.X, Y: r.Y, W: r.W, H: topH}, lines, 0)
	if conflict != nil && blocksH > 0 {
		a.renderConflictSides(b, screen.Rect{X: r.X, Y: r.Y + topH, W: r.W, H: blocksH}, c, conflict)
	}
	rest := screen.Rect{X: r.X, Y: r.Y + topH + blocksH, W: r.W, H: r.H - topH - blocksH}
	if rest.H >= 2 {
		text := splitLines(p.Text)
		total := len(text)
		scroll := min(c.scroll, max(total-1, 0))
		in := b.Box(rest, screen.L(fmt.Sprintf(" merged text, line %d of %d ", scroll+1, total)), false)
		var ls []screen.Line
		for _, l := range text {
			ls = append(ls, screen.L(l))
		}
		b.Paragraph(in, ls, scroll)
	}
}

// renderConflictSides draws the two blocks side by side, a row per line:
// equal lines share a row and a line one block lacks stands opposite a
// gap. The gutter marks the highlighted change with ">" and, once the
// conflict is decided, each differing line "+" (written) or "-" (dropped).
func (a *App) renderConflictSides(b *screen.Buffer, r screen.Rect, c *Combine, k *PreviewConflict) {
	t := a.opts.Theme
	takes := c.takesOf(k)
	title := func(side, file string) string {
		s := " " + side + " " + a.displayPath(file) + " "
		kept := countOf(takes, side) + countOf(takes, takeBoth)
		switch {
		case takes == nil:
		case kept == len(takes) && countOf(takes, takeBoth) == 0:
			s += t.OK() + " written "
		case k.Merged != nil:
			s += fmt.Sprintf(" %d of %d changes written ", kept, len(takes))
		}
		return s
	}
	lw, _ := split2(r.W)
	left := b.Box(screen.Rect{X: r.X, Y: r.Y, W: lw, H: r.H}, screen.L(title(takeEarlier, k.First)), false)
	right := b.Box(screen.Rect{X: r.X + lw, Y: r.Y, W: r.W - lw, H: r.H}, screen.L(title(takeLater, k.Second)), false)
	var earlier, later []screen.Line
	at := 0
	for i, row := range k.Rows {
		if row.Change == nil {
			earlier = append(earlier, screen.L("  "+deref(row.Earlier)))
			later = append(later, screen.L("  "+deref(row.Later)))
			continue
		}
		mark := " "
		if *row.Change == c.change {
			mark = ">"
			if at == 0 {
				at = i + 1
			}
		}
		take := ""
		if *row.Change < len(takes) {
			take = takes[*row.Change]
		}
		side := func(name string, text *string, span int) screen.Line {
			if text == nil {
				return screen.LS(mark, bold)
			}
			sign, st := " ", bold
			switch take {
			case "":
			case name, takeBoth:
				sign, st = "+", st.Patch(t.Success())
			default:
				sign, st = "-", screen.Plain.D()
			}
			line := screen.Line{screen.S(mark+sign, st)}
			if row.Spans == nil {
				return append(line, screen.S(*text, st))
			}
			// The characters that differ are underlined.
			lo, hi := row.Spans[span][0], row.Spans[span][1]
			under := st
			under.Underline = true
			return append(line, screen.S((*text)[:lo], st), screen.S((*text)[lo:hi], under), screen.S((*text)[hi:], st))
		}
		earlier = append(earlier, side(takeEarlier, row.Earlier, 0))
		later = append(later, side(takeLater, row.Later, 1))
	}
	top := max(at-left.H, 0)
	b.Paragraph(left, earlier, top)
	b.Paragraph(right, later, top)
}

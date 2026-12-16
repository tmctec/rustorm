package app

import (
	"fmt"
	"sort"
	"strings"

	"github.com/tmctec/rustorm/tui/internal/screen"
)

func sortFold(s []string) {
	sort.SliceStable(s, func(i, j int) bool { return strings.ToLower(s[i]) < strings.ToLower(s[j]) })
}

func elideStart(text string, width int, ellipsis string) string {
	rs := []rune(text)
	if len(rs) <= width {
		return text
	}
	keep := max(width-len([]rune(ellipsis)), 0)
	return ellipsis + string(rs[len(rs)-keep:])
}

func padRight(s string, w int) string {
	n := screen.Width(s)
	if n >= w {
		return s
	}
	return s + strings.Repeat(" ", w-n)
}

func padLeft(s string, w int) string {
	n := screen.Width(s)
	if n >= w {
		return s
	}
	return strings.Repeat(" ", w-n) + s
}

func take(s string, n int) string {
	rs := []rune(s)
	if len(rs) > n {
		return string(rs[:n])
	}
	return s
}

var bold = screen.Plain.B()

func (a *App) paneBlock(b *screen.Buffer, r screen.Rect, title string, focused bool) screen.Rect {
	if focused {
		return b.Box(r, screen.LS("["+title+"]", bold), true)
	}
	return b.Box(r, screen.L(" "+title+" "), false)
}

// SetSize sets the frame size Render draws.
func (a *App) SetSize(w, h int) {
	if w > 0 && h > 0 {
		a.w, a.h = w, h
	}
}

// Size is the frame size Render draws.
func (a *App) Size() (int, int) { return a.w, a.h }

// Draw renders a frame of the set size.
func (a *App) Draw() *screen.Buffer {
	b := screen.New(a.w, a.h)
	a.Render(b)
	return b
}

// Screen is a frame of the set size as text.
func (a *App) Screen() string { return a.Draw().String() }

func split2(total int) (int, int) {
	first := (total + 1) / 2
	return first, total - first
}

// Render draws the whole screen into b.
func (a *App) Render(b *screen.Buffer) {
	area := b.Area()
	if area.H < 3 || area.W < 4 {
		return
	}
	main := screen.Rect{X: 0, Y: 0, W: area.W, H: area.H - 2}
	status := screen.Rect{X: 0, Y: area.H - 2, W: area.W, H: 1}
	help := screen.Rect{X: 0, Y: area.H - 1, W: area.W, H: 1}
	a.renderStatus(b, status)
	a.renderHelpBar(b, help)
	switch a.mode.kind {
	case modeConflicts:
		c := a.mode.conflicts
		a.renderConflicts(b, main, c)
		if c.help {
			a.renderKeys(b, area, helpRows(a.ld.Multi))
		}
		return
	case modeCombine:
		c := a.mode.combine
		a.renderCombine(b, main, c)
		if c.help {
			a.renderKeys(b, area, combineHelp)
		}
		return
	case modeCleanup:
		c := a.mode.cleanup
		a.renderCleanup(b, main, c)
		if c.help {
			a.renderKeys(b, area, cleanupHelp)
		}
		return
	}
	topH, botH := split2(main.H)
	top := screen.Rect{X: 0, Y: 0, W: main.W, H: topH}
	bottom := screen.Rect{X: 0, Y: topH, W: main.W, H: botH}
	x := 0
	if a.ld.Multi {
		w := min(a.filesWidth(), max(top.W-x, 0))
		a.renderFiles(b, screen.Rect{X: x, Y: top.Y, W: w, H: top.H})
		x += w
	}
	if len(a.sections) > 0 {
		w := min(22, max(top.W-x-20, 0))
		if w > 0 {
			a.renderSections(b, screen.Rect{X: x, Y: top.Y, W: w, H: top.H})
			x += w
		}
	}
	a.renderTable(b, screen.Rect{X: x, Y: top.Y, W: top.W - x, H: top.H})
	a.renderEditor(b, bottom)
	switch a.mode.kind {
	case modeHelp:
		a.renderKeys(b, area, helpRows(a.ld.Multi))
	case modeForm:
		a.renderForm(b, area, a.mode.form)
	case modeSettings:
		a.renderSettings(b, area, a.mode.settings)
	case modePrompt:
		a.renderPrompt(b, area, a.mode.prompt)
	}
}

func (a *App) filesWidth() int {
	longest := 0
	for _, e := range a.ld.Files {
		longest = max(longest, len([]rune(a.displayPath(e.Path))))
	}
	return max(24, min(longest+9, 32))
}

// list draws items in r's inside with the selection highlighted, keeping
// it in view from *off.
func (a *App) list(b *screen.Buffer, inner screen.Rect, items []screen.Line, sel int, off *int, focused bool) {
	h := inner.H
	if h <= 0 {
		return
	}
	if sel < *off {
		*off = sel
	}
	if sel >= *off+h {
		*off = sel - h + 1
	}
	*off = max(0, min(*off, max(len(items)-h, 0)))
	hl := bold
	if focused {
		hl = screen.Plain.R()
	}
	for i := 0; i < h; i++ {
		j := *off + i
		if j >= len(items) {
			break
		}
		if j == sel {
			for x := 0; x < inner.W; x++ {
				b.At(inner.X+x, inner.Y+i).St = hl
			}
			b.PutLineStyled(inner.X, inner.Y+i, inner.W, items[j], hl)
		} else {
			b.PutLine(inner.X, inner.Y+i, inner.W, items[j])
		}
	}
}

func (a *App) renderFiles(b *screen.Buffer, r screen.Rect) {
	t := a.opts.Theme
	focused := a.focus == FocusFiles
	inner := a.paneBlock(b, r, "Files", focused)
	iw := max(r.W-2, 0)
	var items []screen.Line
	for _, e := range a.ld.Files {
		path := a.displayPath(e.Path)
		if e.Loaded != nil {
			i := *e.Loaded
			hosts := 0
			for _, row := range a.rows {
				if row.FileIndex == i {
					hosts++
				}
			}
			w := max(iw-7, 0)
			p := elideStart(path, w, t.Ellipsis())
			marker := " "
			if a.isDirty(i) {
				marker = t.Dirty()
			}
			items = append(items, screen.Line{screen.S(marker, bold), screen.S(" "+padRight(p, w)+padLeft(fmt.Sprint(hosts), 4), screen.Plain)})
		} else {
			w := max(iw-14, 0)
			p := elideStart(path, w, t.Ellipsis())
			items = append(items, screen.Line{screen.S("  "+padRight(p, w), screen.Plain), screen.S(" cannot read", t.Muted())})
		}
	}
	a.list(b, inner, items, a.filesSel, &a.filesOff, focused)
}

func (a *App) renderSections(b *screen.Buffer, r screen.Rect) {
	focused := a.focus == FocusSections
	inner := a.paneBlock(b, r, "Sections", focused)
	items := []screen.Line{screen.L(padRight("All", 14) + padLeft(fmt.Sprint(len(a.rows)), 4))}
	for _, s := range a.sections {
		label := s.name
		if s.shared {
			label = s.name + " " + a.fileName(s.file)
		}
		items = append(items, screen.L(padRight(take(label, 14), 14)+padLeft(fmt.Sprint(s.hosts), 4)))
	}
	a.list(b, inner, items, a.sectionSel, &a.secOff, focused)
}

// columnWidths lays out the table columns in w cells with one space
// between, the Fill column taking what is left.
func columnWidths(multi bool, w int) []int {
	var widths []int
	fill := 0
	if multi {
		widths = []int{10, 12, 14, 10, 18, 5, 0, 10}
		fill = 6
	} else {
		widths = []int{14, 16, 12, 22, 6, 0, 14}
		fill = 5
	}
	used := len(widths) - 1
	for _, x := range widths {
		used += x
	}
	widths[fill] = max(w-used, 0)
	return widths
}

func (a *App) renderTable(b *screen.Buffer, r screen.Rect) {
	t := a.opts.Theme
	focused := a.focus == FocusTable
	inner := a.paneBlock(b, r, fmt.Sprintf("Hosts %d/%d", len(a.vis), len(a.rows)), focused)
	cols := Shown(a.ld.Multi)
	var header []string
	for _, c := range cols {
		s := c.Title()
		if a.sort != nil && a.sort.Column == c {
			s += t.Arrow(a.sort.Ascending)
		}
		if a.filt.Get(c) != "" {
			s += "*"
		}
		header = append(header, s)
	}
	if inner.H <= 0 {
		return
	}
	if len(a.vis) == 0 {
		// One full-width column: its header shows the first title only.
		b.Put(inner.X, inner.Y, inner.W, header[0], bold)
		line := ""
		if a.filt.Empty() {
			line = fmt.Sprintf("no hosts in %s. Press a to add one.", a.showPath(0))
		} else {
			line = "no hosts match filter: " + a.filt.Describe()
		}
		if inner.H > 1 {
			b.Put(inner.X, inner.Y+1, inner.W, line, screen.Plain)
		}
		return
	}
	widths := columnWidths(a.ld.Multi, inner.W)
	x := inner.X
	for i, h := range header {
		if x >= inner.X+inner.W {
			break
		}
		b.Put(x, inner.Y, min(widths[i], inner.X+inner.W-x), h, bold)
		x += widths[i] + 1
	}
	rowsH := inner.H - 1
	if rowsH <= 0 {
		return
	}
	sel := a.sel
	if sel >= 0 {
		if sel < a.tblOff {
			a.tblOff = sel
		}
		if sel >= a.tblOff+rowsH {
			a.tblOff = sel - rowsH + 1
		}
	}
	a.tblOff = max(0, min(a.tblOff, max(len(a.vis)-rowsH, 0)))
	for i := 0; i < rowsH; i++ {
		j := a.tblOff + i
		if j >= len(a.vis) {
			break
		}
		row := &a.rows[a.vis[j]]
		y := inner.Y + 1 + i
		base := screen.Plain
		if j == sel {
			base = screen.Plain.R()
			for xx := 0; xx < inner.W; xx++ {
				b.At(inner.X+xx, y).St = base
			}
		}
		x := inner.X
		for ci, c := range cols {
			if x >= inner.X+inner.W {
				break
			}
			w := min(widths[ci], inner.X+inner.W-x)
			if v := row.Get(c); v != nil {
				b.Put(x, y, w, *v, base)
			} else {
				b.Put(x, y, w, t.Missing(), base.Patch(t.Muted()))
			}
			x += widths[ci] + 1
		}
	}
}

func (a *App) renderEditor(b *screen.Buffer, r screen.Rect) {
	e := a.files[a.cur].editor
	row, col := e.Cursor()
	modified := ""
	if a.IsEditorModified() {
		modified = " [modified]"
	}
	focused := a.focus == FocusEditor
	inner := a.paneBlock(b, r, fmt.Sprintf("Editor %s%s  ln %d col %d", a.showPath(a.cur), modified, row+1, col+1), focused)
	e.Render(b, inner, a.opts.Theme, focused, a.core)
}

func (a *App) renderStatus(b *screen.Buffer, r screen.Rect) {
	t := a.opts.Theme
	line := screen.Line{screen.S(" ", screen.Plain)}
	switch a.mode.kind {
	case modeFilter:
		label, text := "any column", a.filt.Global
		if c := a.mode.column; c != nil {
			label, text = c.Key(), a.filt.Get(*c)
		}
		line = append(line, screen.S(fmt.Sprintf("Filter %s: %s%s", label, text, t.Caret()), bold), screen.S("  Enter: keep  Esc: undo", t.Muted()))
	case modePickFilter:
		s := "Filter which column? 1 section 2 host 3 user 4 hostname 5 port 6 proxy 7 jump"
		if a.ld.Multi {
			s = "Filter which column? 1 file 2 section 3 host 4 user 5 hostname 6 port 7 proxy 8 jump"
		}
		line = append(line, screen.S(s, bold))
	default:
		switch {
		case a.msg != nil && a.msg.kind == msgError:
			line = append(line, screen.S("Error: "+a.msg.text, t.Error()))
		case a.msg != nil && a.msg.kind == msgSuccess:
			line = append(line, screen.S(t.OK()+" "+a.msg.text, t.Success()))
		case a.msg != nil:
			line = append(line, screen.S(a.msg.text, screen.Plain))
		default:
			if row := a.selectedRow(); row != nil {
				line = append(line, screen.S(row.Target, screen.Plain))
				if m := row.MetaSummary(); m != "" {
					line = append(line, screen.S("   "+m, t.Muted()))
				}
			}
		}
		if !a.filt.Empty() {
			line = append(line, screen.S("   filter: "+a.filt.Describe(), t.Muted()))
		}
	}
	b.PutLine(r.X, r.Y, r.W, line)
}

func (a *App) helpBarText() string {
	multi := a.ld.Multi
	m := a.mode
	switch m.kind {
	case modeForm:
		return "Enter:submit  Tab:next field  Shift-Tab:previous  Esc:cancel"
	case modeSettings:
		return "Enter:save  Up/Down:move  Space/Left/Right:cycle  Ctrl-U:clear  Ctrl-T:filled/all  PgUp/PgDn:group  Esc:cancel"
	case modePrompt:
		return "answer the prompt  Esc:cancel"
	case modeFilter, modePickFilter:
		return "type to filter  Enter:keep  Esc:undo"
	case modeHelp:
		return "Esc/?:close help"
	case modeConflicts:
		return a.conflictsHelpBar(m.conflicts)
	case modeCombine:
		return a.combineHelpBar(m.combine)
	case modeCleanup:
		return a.cleanupHelpBar(m.cleanup)
	}
	switch {
	case a.focus == FocusTable && multi:
		return "?:help  q:quit  Tab:focus  F:files  C:conflicts  1-8:sort  / f:filter  x:clear  a:add  e:edit  Enter:settings  d:delete  c:clone  m:move  o:editor"
	case a.focus == FocusSections && multi:
		return "?:help  q:quit  Tab:focus  F:files  Enter:filter to section  R:rename section  n:new section"
	case a.focus == FocusFiles:
		return "?:help  q:quit  Tab:focus  j/k:move  Enter:show in editor  Esc:back to table"
	case a.focus == FocusTable:
		return "?:help  q:quit  Tab:focus  1-7:sort  / f:filter  x:clear  a:add  e:edit  Enter:settings  d:delete  c:clone  m:move  n:new section  o:editor"
	case a.focus == FocusSections:
		return "?:help  q:quit  Tab:focus  Enter:filter to section  R:rename section  n:new section"
	}
	return "Ctrl-S:save  Ctrl-R:discard  Space:accept keyword  Ctrl-Space:swap value  Esc:back to table  Tab:focus  Ctrl-C:quit"
}

func (a *App) renderHelpBar(b *screen.Buffer, r screen.Rect) {
	b.Put(r.X, r.Y, r.W, " "+a.helpBarText(), a.opts.Theme.Muted())
}

type helpRow struct{ k, ctx, act string }

var help = []helpRow{
	{"q", "table, sections", "quit"},
	{"Ctrl-C", "any", "quit"},
	{"?", "table, sections", "toggle this help"},
	{"Tab / Shift-Tab", "panes", "cycle focus"},
	{"Up Down / j k", "table, sections", "move"},
	{"g G / Home End", "table, sections", "first / last"},
	{"1-7", "table", "sort by column; again flips"},
	{"0", "table", "file order"},
	{"/", "table", "global filter"},
	{"f then 1-7", "table", "column filter"},
	{"x", "table", "clear filters"},
	{"Enter", "sections", "filter to section"},
	{"a", "table", "add host"},
	{"e", "table", "edit host (quick form)"},
	{"Enter", "table", "all settings of host"},
	{"d", "table", "delete host"},
	{"c", "table", "clone host"},
	{"m", "table", "move or rename host"},
	{"R", "sections", "rename section"},
	{"n", "table, sections", "new empty section"},
	{"o", "table", "open editor at host"},
	{"Space", "editor", "accept keyword completion"},
	{"Ctrl-Space", "editor", "swap yes/no or choice value"},
	{"Ctrl-T", "settings form", "filled / all settings"},
	{"Ctrl-S", "editor", "save"},
	{"Ctrl-R", "editor", "discard edits"},
	{"Esc", "editor, form, prompt", "back / cancel"},
}

var conflictHelp = []helpRow{
	{"C", "table", "hosts defined in two files"},
	{"A", "conflicts", "apply every automatic resolution"},
	{"P / S / T", "conflicts", "probe by ssh login / stop / probe on open"},
	{"B", "conflicts", "list every pair / only what needs you"},
	{"Enter", "conflicts", "live and copy side by side"},
	{"l / c", "conflicts", "keep live / take copy"},
	{"k", "conflicts", "pick key by key: l / c each"},
	{"a", "conflicts", "add orphan to the root"},
	{"s", "conflicts", "skip to the next"},
	{"D", "conflicts", "drop identical copies in file"},
	{"R", "conflicts", "retire the copy file"},
}

var combineHelp = []helpRow{
	{"Up Down / g G", "combine", "move"},
	{"Space", "combine files", "pick or unpick the file"},
	{"b", "combine files", "make the file the base"},
	{"t", "combine files", "type a path to add"},
	{"s", "combine files", "type the section the file's hosts join"},
	{"o", "combine files", "type the output; empty: the base"},
	{"Enter", "combine files", "preview the merge"},
	{"k / r", "combine preview", "keep earlier / replace with later"},
	{"Tab / Shift-Tab", "combine preview", "next / previous change"},
	{"Left Right b", "combine preview", "take earlier / later / both lines"},
	{"P / S / T", "combine preview", "probe by ssh login / stop / probe on open"},
	{"R", "combine preview", "retire merged inputs on / off"},
	{"PgUp PgDn", "combine preview", "scroll the merged text"},
	{"Enter", "combine preview", "write, once every conflict is decided"},
	{"Esc", "combine", "back; from the files, close"},
}

var cleanupHelp = []helpRow{
	{"Up Down / j k", "cleanup", "move"},
	{"g G / Home End", "cleanup", "first / last finding"},
	{"p", "cleanup", "probe each definition (TCP connect)"},
	{"P / S / T", "cleanup", "probe by ssh login / stop / probe on open"},
	{"a", "cleanup", "apply the finding's recommendation"},
	{"A", "cleanup", "apply every recommendation but folds"},
	{"f", "cleanup", "fold a same-target finding"},
	{"Esc", "cleanup", "close; abandons running probes"},
}

func helpRows(multi bool) []helpRow {
	if !multi {
		return help
	}
	var rows []helpRow
	for _, r := range help {
		switch r.k {
		case "1-7":
			rows = append(rows, helpRow{"1-8", r.ctx, r.act})
		case "f then 1-7":
			rows = append(rows, helpRow{"f then 1-8", r.ctx, r.act})
		default:
			rows = append(rows, r)
		}
		if r.k == "Tab / Shift-Tab" {
			rows = append(rows, helpRow{"F", "table, sections", "file list"}, helpRow{"Enter", "files", "show file in editor"})
		}
		if r.k == "o" {
			rows = append(rows, helpRow{"M / X", "table", "combine files / clean up duplicates"})
			rows = append(rows, conflictHelp...)
		}
	}
	return rows
}

func (a *App) renderKeys(b *screen.Buffer, area screen.Rect, rows []helpRow) {
	var lines []screen.Line
	widest := 0
	for _, r := range rows {
		s := " " + padRight(r.k, 17) + padRight(r.ctx, 22) + r.act
		widest = max(widest, screen.Width(s))
		lines = append(lines, screen.L(s))
	}
	rect := area.Centered(max(widest+3, 72), len(rows)+2)
	b.Clear(rect)
	inner := a.paneBlock(b, rect, "Keys", true)
	b.Paragraph(inner, lines, 0)
}

func (a *App) renderForm(b *screen.Buffer, area screen.Rect, f *form) {
	t := a.opts.Theme
	var lines []screen.Line
	for i, fl := range f.fields {
		if i == f.focus {
			lines = append(lines, screen.Line{screen.S("> "+fl.label+": ", bold), screen.S(fl.value+t.Caret(), screen.Plain)})
		} else {
			lines = append(lines, screen.L("  "+fl.label+": "+fl.value))
		}
	}
	lines = append(lines, screen.L(""))
	if f.err != "" {
		lines = append(lines, screen.LS("Error: "+f.err, t.Error()))
	}
	lines = append(lines, screen.LS("Enter: submit  Tab: next field  Esc: cancel", t.Muted()))
	rect := area.Centered(80, len(lines)+2)
	b.Clear(rect)
	inner := a.paneBlock(b, rect, f.title, true)
	b.Paragraph(inner, lines, 0)
}

func (a *App) renderSettings(b *screen.Buffer, area screen.Rect, f *SettingsForm) {
	t := a.opts.Theme
	width := max(20, min(area.W-4, 110))
	height := max(area.H-2, 8)
	rect := area.Centered(width, height)
	room := max(height-4, 0)
	type ln struct {
		l       screen.Line
		focused bool
	}
	var lines []ln
	group := ""
	for _, i := range f.Shown() {
		r := &f.Rows[i]
		if r.Group != group {
			group = r.Group
			lines = append(lines, ln{screen.LS("── "+r.Title+" ", bold), false})
		}
		focused := i == f.Focus
		marker := "  "
		if focused {
			marker = "> "
		} else if r.Changed() {
			marker = "* "
		}
		kst := screen.Plain
		if focused {
			kst = bold
		}
		key := screen.S(marker+padRight(r.Key, 32), kst)
		var val screen.Span
		switch {
		case r.Value == "" && r.Inherited != nil:
			val = screen.S("("+*r.Inherited+" from Host *)", t.Muted())
		case r.Value == "" && focused:
			val = screen.S(t.Caret(), screen.Plain)
		case r.Value == "":
			val = screen.S(t.Missing(), t.Muted())
		case focused && f.Fresh:
			val = screen.S(r.Value, screen.Plain.R())
		case focused:
			val = screen.S(r.Value+t.Caret(), screen.Plain)
		default:
			val = screen.S(r.Value, screen.Plain)
		}
		lines = append(lines, ln{screen.Line{key, val}, focused})
	}
	if !f.All {
		lines = append(lines, ln{screen.L(""), false})
		lines = append(lines, ln{a.addSettingLine(f), f.Focus < 0})
	}
	at := 0
	for i, l := range lines {
		if l.focused {
			at = i
			break
		}
	}
	top := max(0, min(at-room/2, len(lines)-room))
	var shown []screen.Line
	for i := top; i < len(lines) && i < top+room; i++ {
		shown = append(shown, lines[i].l)
	}
	known := a.KnownTags()
	switch {
	case f.Error != "" && f.Focus >= 0:
		shown = append(shown, screen.LS("Error: "+f.Error, t.Error()))
	case f.Error == "" && f.Focus >= 0 && f.Rows[f.Focus].Key == "tags" && len(known) > 0:
		shown = append(shown, screen.LS("tags in use: "+strings.Join(known, ", "), t.Muted()))
	default:
		shown = append(shown, screen.L(""))
	}
	shown = append(shown, screen.LS("Enter: save  Space/Left/Right: cycle  Ctrl-U: clear  Ctrl-T: filled/all  PgUp/PgDn: group  Esc: cancel", t.Muted()))
	view := "filled"
	if f.All {
		view = "all"
	}
	b.Clear(rect)
	inner := a.paneBlock(b, rect, fmt.Sprintf("Settings %s (%s)", f.Host, view), true)
	b.Paragraph(inner, shown, 0)
}

func (a *App) addSettingLine(f *SettingsForm) screen.Line {
	t := a.opts.Theme
	focused := f.Focus < 0
	marker := "  "
	st := screen.Plain
	if focused {
		marker, st = "> ", bold
	}
	line := screen.Line{screen.S(marker+padRight("Add setting", 32), st)}
	if !focused {
		return append(line, screen.S("type a keyword", t.Muted()))
	}
	line = append(line, screen.S(f.Adding, screen.Plain))
	m := f.Matches()
	switch {
	case f.Adding == "":
		line = append(line, screen.S(t.Caret(), screen.Plain), screen.S(" type a keyword, Tab adds it", t.Muted()))
	case len(m) == 0:
		line = append(line, screen.S(t.Caret(), screen.Plain), screen.S("  no matching keyword", t.Error()))
	default:
		first := m[0]
		ghost := ""
		if strings.HasPrefix(strings.ToLower(first), strings.ToLower(f.Adding)) {
			ghost = string([]rune(first)[len([]rune(f.Adding)):])
		} else {
			ghost = " → " + first
		}
		line = append(line, screen.S(t.Caret(), screen.Plain), screen.S(ghost, t.Muted()))
		if len(m) > 1 {
			line = append(line, screen.S("   also: "+strings.Join(m[1:], ", "), t.Muted()))
		}
	}
	return line
}

func (a *App) promptText(p *prompt) string {
	switch p.kind {
	case promptDelete:
		return fmt.Sprintf("Delete host %s from %s? [y/N]", p.name, a.showPath(p.file))
	case promptOverwrite:
		return fmt.Sprintf("%s changed on disk since it was loaded. Overwrite it? [y/N]", p.name)
	case promptQuit:
		return "The editor has unsaved changes. [s]ave / [d]iscard / [c]ancel"
	case promptQuitAll:
		var paths []string
		for _, i := range p.files {
			paths = append(paths, a.showPath(i))
		}
		return fmt.Sprintf("Unsaved changes in %s. [s]ave all / [d]iscard all / [c]ancel", strings.Join(paths, ", "))
	case promptEditorConflict:
		return "The file changed on disk. [r]eload (drop your edits) / [o]verwrite / [c]ancel"
	case promptDiscard:
		return "Discard the editor's changes? [y/N]"
	}
	return ""
}

func (a *App) renderPrompt(b *screen.Buffer, area screen.Rect, p *prompt) {
	text := " " + a.promptText(p)
	n := len([]rune(text))
	width := max(min(n+3, area.W-4), 10)
	wrapped := screen.Wrap(text, max(width-2, 1))
	rect := area.Centered(width, len(wrapped)+2)
	b.Clear(rect)
	inner := a.paneBlock(b, rect, "Confirm", true)
	var lines []screen.Line
	for _, w := range wrapped {
		lines = append(lines, screen.L(w))
	}
	b.Paragraph(inner, lines, 0)
}

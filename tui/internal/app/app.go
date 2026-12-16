// Package app is the rustorm TUI state machine and its rendering
// (docs/tui.md). App takes key presses through Handle and draws through
// Render, so tests and --script drive it without a terminal. Every read
// and write goes through `rustorm rpc`.
package app

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// Options are the startup settings.
type Options struct {
	NoBackup bool
	// AutoProbe logs in with ssh when Conflicts, Combine or Cleanup opens
	// on hosts whose values contradict.
	AutoProbe bool
	Theme     Theme
	// Home is the home directory for ~/ in displayed and typed paths;
	// empty means $HOME.
	Home string
	// ProbeTimeout bounds each Cleanup probe; 0 means 5 seconds.
	ProbeTimeout time.Duration
}

// Focus is the focused pane.
type Focus int

// The panes.
const (
	FocusFiles Focus = iota
	FocusSections
	FocusTable
	FocusEditor
)

func (f Focus) String() string {
	return [...]string{"files", "sections", "table", "editor"}[f]
}

type msgKind int

const (
	msgSuccess msgKind = iota
	msgError
	msgInfo
)

type message struct {
	kind msgKind
	text string
}

type formKind int

const (
	formAdd formKind = iota
	formEdit
	formClone
	formMove
	formRenameSection
	formAddSection
)

type field struct {
	label, value string
}

type form struct {
	kind     formKind
	title    string
	fields   []field
	focus    int
	err      string
	name     string  // host or section the form is about
	identity string  // edit: the identity as loaded
	section  *string // edit, move: the section as loaded
	file     string  // rename section: the file, when shared
}

type op struct {
	method string
	params map[string]any
	target string // the existing host it rewrites, for the conflict check
	focus  string // the host to keep selected after
	msg    func(Written) string
}

type promptKind int

const (
	promptDelete promptKind = iota
	promptOverwrite
	promptQuit
	promptQuitAll
	promptEditorConflict
	promptDiscard
)

type prompt struct {
	kind  promptKind
	name  string
	file  int
	op    *op
	files []int
}

type modeKind int

const (
	modeNormal modeKind = iota
	modeHelp
	modeForm
	modeSettings
	modePrompt
	modePickFilter
	modeFilter
	modeConflicts
	modeCombine
	modeCleanup
)

type mode struct {
	kind      modeKind
	form      *form
	settings  *SettingsForm
	prompt    *prompt
	column    *Column
	previous  string
	conflicts *Conflicts
	combine   *Combine
	cleanup   *Cleanup
}

type stamp struct {
	ok    bool
	mod   time.Time
	size  int64
	exist bool
}

func stampOf(path string) stamp {
	st, err := os.Stat(path)
	if err != nil {
		return stamp{}
	}
	return stamp{ok: true, mod: st.ModTime(), size: st.Size(), exist: true}
}

type file struct {
	path     string
	original string
	stamp    stamp
	editor   *Editor
}

type sectionRow struct {
	name   string
	hosts  int
	file   int
	shared bool
}

// DIRTY is the refusal while a buffer holds unsaved text.
const DIRTY = "Save or discard the editor's changes first."

func plural(n int, one, many string) string {
	if n == 1 {
		return fmt.Sprintf("%d %s", n, one)
	}
	return fmt.Sprintf("%d %s", n, many)
}

// App is the whole TUI: the workspace as rpc reports it, the view state
// and the mode it is in.
type App struct {
	core   *Core
	opts   Options
	root   string
	ld     Loaded
	files  []file
	rows   []Row
	vis    []int
	sort   *Sort
	filt   Filters
	sel    int // index into vis, -1 for none
	tblOff int

	sections   []sectionRow
	sectionSel int
	secOff     int
	filesSel   int
	filesOff   int

	focus    Focus
	mode     mode
	cur      int
	detached bool
	msg      *message
	quit     bool

	probe *probeRun
	// autoProbe logs in with ssh when a view opens on hosts whose values
	// contradict. T switches it; S, which stops a run, turns it off.
	autoProbe bool

	w, h int
}

// New loads the workspace rooted at config through core. A missing file
// loads empty and creates nothing.
func New(core *Core, config string, opts Options) (*App, error) {
	if opts.ProbeTimeout == 0 {
		opts.ProbeTimeout = 5 * time.Second
	}
	if opts.Home == "" {
		opts.Home, _ = os.UserHomeDir()
	}
	a := &App{core: core, opts: opts, autoProbe: opts.AutoProbe, root: config, sel: -1, focus: FocusTable, w: 150, h: 60}
	if err := a.readWorkspace(); err != nil {
		return nil, err
	}
	a.syncFiles()
	a.refresh("")
	return a, nil
}

// ----- queries for the binary, --script and tests -----

// ShouldQuit is true once the user has quit.
func (a *App) ShouldQuit() bool { return a.quit }

// Focus is the focused pane.
func (a *App) Focus() Focus { return a.focus }

// VisibleRows is the rows the table shows, in display order.
func (a *App) VisibleRows() []Row {
	out := make([]Row, len(a.vis))
	for i, j := range a.vis {
		out[i] = a.rows[j]
	}
	return out
}

// Selected is the selected host's name, "" for none.
func (a *App) Selected() string {
	if r := a.selectedRow(); r != nil {
		return r.Name
	}
	return ""
}

// Message is the status message as the status line shows it, "" for none.
func (a *App) Message() string {
	if a.msg == nil {
		return ""
	}
	switch a.msg.kind {
	case msgSuccess:
		return a.opts.Theme.OK() + " " + a.msg.text
	case msgError:
		return "Error: " + a.msg.text
	}
	return a.msg.text
}

// EditorText is the buffer of the file on screen.
func (a *App) EditorText() string { return a.files[a.cur].editor.Text() }

// EditorCursor is the editor cursor (row, col), zero-based.
func (a *App) EditorCursor() (int, int) { return a.files[a.cur].editor.Cursor() }

// EditorSelection is the editor's selection, when there is one.
func (a *App) EditorSelection() (r0, c0, r1, c1 int, ok bool) {
	s, e, ok := a.files[a.cur].editor.Selection()
	return s.row, s.col, e.row, e.col, ok
}

// IsEditorModified is true when the buffer on screen differs from its
// file as loaded.
func (a *App) IsEditorModified() bool { return a.isDirty(a.cur) }

// IsMulti is true on a workspace of several files.
func (a *App) IsMulti() bool { return a.ld.Multi }

// ShownFile is the path of the file the editor shows.
func (a *App) ShownFile() string { return a.files[a.cur].path }

// Files is every loaded file's path, root first, in load order.
func (a *App) Files() []string {
	out := make([]string, len(a.files))
	for i, f := range a.files {
		out[i] = f.path
	}
	return out
}

// DirtyFiles is the paths of the files whose buffers have unsaved edits.
func (a *App) DirtyFiles() []string {
	var out []string
	for _, i := range a.dirty() {
		out = append(out, a.files[i].path)
	}
	return out
}

// SettingsRow is the settings form's focused keyword and value; on the
// Add setting row, "Add setting" and its text.
func (a *App) SettingsRow() (key, value string, ok bool) {
	if a.mode.kind != modeSettings {
		return "", "", false
	}
	f := a.mode.settings
	if r := f.Row(); r != nil {
		return r.Key, r.Value, true
	}
	return "Add setting", f.Adding, true
}

// SettingsValueSelected is true when the focused value is premade and
// selected, so typing replaces it.
func (a *App) SettingsValueSelected() bool {
	return a.mode.kind == modeSettings && a.mode.settings.Fresh
}

// Filters is the active filters.
func (a *App) Filters() Filters { return a.filt }

// KnownTags is every tag any host carries, once, sorted ignoring case.
func (a *App) KnownTags() []string {
	var out []string
	seen := map[string]bool{}
	for _, r := range a.rows {
		for _, t := range r.Meta.Tags {
			if !seen[strings.ToLower(t)] {
				seen[strings.ToLower(t)] = true
				out = append(out, t)
			}
		}
	}
	sortFold(out)
	return out
}

// ViewName is the open view over the panes: "combine files", "combine
// preview", "cleanup", "conflicts", or "".
func (a *App) ViewName() string {
	switch a.mode.kind {
	case modeCombine:
		if a.mode.combine.step == stepFiles {
			return "combine files"
		}
		return "combine preview"
	case modeCleanup:
		return "cleanup"
	case modeConflicts:
		return "conflicts"
	}
	return ""
}

// IsProbing is true while probes run.
func (a *App) IsProbing() bool { return a.probe != nil }

// ----- state helpers -----

func (a *App) selectedRow() *Row {
	if a.sel < 0 || a.sel >= len(a.vis) {
		return nil
	}
	return &a.rows[a.vis[a.sel]]
}

func (a *App) recompute() {
	a.vis = a.vis[:0]
	for i := range a.rows {
		if a.filt.Matches(&a.rows[i]) {
			a.vis = append(a.vis, i)
		}
	}
	if a.sort != nil {
		sortRows(a.vis, a.rows, *a.sort)
	}
}

func (a *App) viewChanged() {
	a.recompute()
	if len(a.vis) == 0 {
		a.sel = -1
	} else {
		a.sel = 0
	}
}

// EditHost selects the host whose primary name is host and puts the editor
// on its Host line, focused: what `rustorm editor NAME` opens on.
func (a *App) EditHost(host string) error {
	a.selectName(host)
	if a.Selected() != host {
		return fmt.Errorf("%s does not exist.", host)
	}
	a.showSelectedHost()
	a.focus = FocusEditor
	return nil
}

func (a *App) selectName(name string) {
	prev := max(a.sel, 0)
	if len(a.vis) == 0 {
		a.sel = -1
		return
	}
	if name != "" {
		for p, i := range a.vis {
			if a.rows[i].Name == name {
				a.sel = p
				return
			}
		}
	}
	a.sel = min(prev, len(a.vis)-1)
}

func (a *App) isDirty(i int) bool { return a.files[i].editor.Text() != a.files[i].original }

func (a *App) dirty() []int {
	var out []int
	for i := range a.files {
		if a.isDirty(i) {
			out = append(out, i)
		}
	}
	return out
}

// displayPath is path as text output prints it (~/...).
func (a *App) displayPath(path string) string {
	abs := path
	if p, err := filepath.Abs(path); err == nil {
		abs = p
	}
	if h := a.opts.Home; h != "" {
		h = filepath.Clean(h)
		if abs == h {
			return "~"
		}
		if strings.HasPrefix(abs, h+string(filepath.Separator)) {
			return "~/" + filepath.ToSlash(abs[len(h)+1:])
		}
	}
	return abs
}

// showPath is file i's path as the screen shows it.
func (a *App) showPath(i int) string { return a.displayPath(a.files[i].path) }

func (a *App) fileName(i int) string { return filepath.Base(a.files[i].path) }

func (a *App) fileIndex(path string) int {
	for i, f := range a.files {
		if f.path == path {
			return i
		}
	}
	return -1
}

func (a *App) showFile(i int) {
	a.cur = i
	for p, e := range a.ld.Files {
		if e.Loaded != nil && *e.Loaded == i {
			a.filesSel = p
		}
	}
}

func (a *App) showSelectedHost() {
	r := a.selectedRow()
	if r == nil {
		return
	}
	name, fi := r.Name, r.FileIndex
	a.showFile(fi)
	a.detached = false
	if line, ok := a.files[fi].editor.FindHostLine(name); ok {
		a.files[fi].editor.ShowAtTop(line)
	}
}

func (a *App) follow(filesSel int, host string) {
	if a.filesSel != filesSel && a.focus == FocusFiles {
		if a.filesSel < len(a.ld.Files) {
			if e := a.ld.Files[a.filesSel]; e.Loaded != nil && *e.Loaded != a.cur {
				a.cur = *e.Loaded
				a.detached = true
			}
		}
		return
	}
	sel := a.Selected()
	if sel == "" {
		return
	}
	if host != sel || (a.detached && a.focus == FocusTable) {
		a.showSelectedHost()
	}
}

// readWorkspace reads the load order from rpc; a changed file set gets
// fresh buffers.
func (a *App) readWorkspace() error {
	ld, err := a.core.Load()
	if err != nil {
		return err
	}
	var paths []string
	for _, e := range ld.Files {
		if e.Loaded != nil {
			for len(paths) <= *e.Loaded {
				paths = append(paths, "")
			}
			paths[*e.Loaded] = e.Path
		}
	}
	if len(paths) == 0 {
		paths = []string{ld.Root}
	}
	same := len(paths) == len(a.files)
	for i := range paths {
		if same && a.files[i].path != paths[i] {
			same = false
		}
	}
	if !same {
		files := make([]file, len(paths))
		for i, p := range paths {
			text := readText(p)
			files[i] = file{path: p, original: text, stamp: stampOf(p), editor: NewEditor(text)}
		}
		a.files = files
		a.cur = min(a.cur, len(files)-1)
	}
	a.ld = ld
	return nil
}

func readText(p string) string {
	b, err := os.ReadFile(p)
	if err != nil {
		return ""
	}
	return string(b)
}

// syncFiles reads every file again and puts its text in its buffer.
func (a *App) syncFiles() {
	for i := range a.files {
		f := &a.files[i]
		f.original = readText(f.path)
		f.stamp = stampOf(f.path)
		f.editor.SetText(f.original)
	}
}

func (a *App) refresh(sel string) {
	keep := sel
	if keep == "" {
		keep = a.Selected()
	}
	rows, err := a.core.Rows(a.ld.Multi)
	if err == nil {
		a.rows = rows
	}
	secs, err := a.core.Sections()
	if err == nil {
		a.sections = a.sectionRows(secs)
	}
	a.sectionSel = min(a.sectionSel, len(a.sections))
	a.filesSel = min(a.filesSel, max(len(a.ld.Files)-1, 0))
	if !a.ld.Multi && a.focus == FocusFiles {
		a.focus = FocusTable
	}
	if len(a.sections) == 0 && a.focus == FocusSections {
		a.focus = FocusTable
	}
	a.recompute()
	a.selectName(keep)
}

func (a *App) sectionRows(secs []WSection) []sectionRow {
	out := make([]sectionRow, len(secs))
	// rpc sections carries the file's path, not its index.
	for i := range secs {
		if j := a.fileIndex(secs[i].File); j >= 0 {
			secs[i].Index = j
		}
	}
	for i, s := range secs {
		shared := false
		if a.ld.Multi {
			for _, o := range secs {
				if o.Index != s.Index && strings.EqualFold(o.Name, s.Name) {
					shared = true
				}
			}
		}
		idx := s.Index
		if !a.ld.Multi {
			idx = 0
		}
		out[i] = sectionRow{name: s.Name, hosts: s.Hosts, file: idx, shared: shared}
	}
	return out
}

// reloadAll reads the workspace and every file again, buffers included.
func (a *App) reloadAll(sel string) error {
	if err := a.readWorkspace(); err != nil {
		return err
	}
	a.syncFiles()
	a.refresh(sel)
	return nil
}

func (a *App) reloadFile(i int) {
	f := &a.files[i]
	f.original = readText(f.path)
	f.stamp = stampOf(f.path)
	f.editor.SetText(f.original)
	a.refresh("")
}

func (a *App) setError(s string) { a.msg = &message{msgError, s} }
func (a *App) info(s string)     { a.msg = &message{msgInfo, s} }
func (a *App) success(s string)  { a.msg = &message{msgSuccess, s} }

func (a *App) diskChanged(i int) bool { return stampOf(a.files[i].path) != a.files[i].stamp }

func (a *App) anyDiskChanged() bool {
	for i := range a.files {
		if a.diskChanged(i) {
			return true
		}
	}
	return false
}

func (a *App) hostText(name string) (string, bool) {
	for _, r := range a.rows {
		if r.Name == name {
			return r.Text, true
		}
	}
	return "", false
}

// reloadIfChanged reads the workspace again when a file changed on disk.
func (a *App) reloadIfChanged() error {
	if a.anyDiskChanged() {
		return a.reloadAll("")
	}
	return nil
}

// ----- writes -----

// runOp runs o: reload-then-apply when a file changed on disk, a prompt
// when the target host itself changed. The error is the form's message.
func (a *App) runOp(o *op, force bool) (bool, string) {
	if !force && a.anyDiskChanged() {
		var before string
		var had bool
		if o.target != "" {
			before, had = a.hostText(o.target)
		}
		if err := a.reloadAll(""); err != nil {
			return false, TUIError(err)
		}
		if o.target != "" {
			after, has := a.hostText(o.target)
			if had != has || before != after {
				a.mode = mode{kind: modePrompt, prompt: &prompt{kind: promptOverwrite, op: o, name: o.target}}
				return false, ""
			}
		}
	}
	params := map[string]any{}
	for k, v := range o.params {
		params[k] = v
	}
	w, err := a.core.Write(o.method, params)
	if err != nil {
		return false, TUIError(err)
	}
	a.reloadAll(o.focus)
	text := w.Text()
	if o.msg != nil {
		text = o.msg(w)
	}
	a.showSelectedHost()
	a.success(text)
	return true, ""
}

// saveEditor saves buffer i to its file alone; a refused save shows that
// file in the editor.
func (a *App) saveEditor(i int, force bool) bool {
	text := a.files[i].editor.Text()
	problem, line, out, err := a.core.CheckText(text)
	if err != nil {
		a.showFile(i)
		a.setError("Not saved: " + TUIError(err))
		return false
	}
	if problem != "" {
		a.showFile(i)
		if line > 0 {
			a.files[i].editor.Jump(line - 1)
			a.focus = FocusEditor
		}
		a.setError("Not saved: " + problem)
		return false
	}
	if !force && a.diskChanged(i) {
		a.showFile(i)
		a.mode = mode{kind: modePrompt, prompt: &prompt{kind: promptEditorConflict, file: i}}
		return false
	}
	if _, err := a.core.Write("save_text", map[string]any{"file": a.files[i].path, "text": out}); err != nil {
		a.showFile(i)
		a.setError("Not saved: " + TUIError(err))
		return false
	}
	f := &a.files[i]
	f.original = readText(f.path)
	f.stamp = stampOf(f.path)
	f.editor.SetText(out)
	if err := a.readWorkspace(); err == nil {
		a.refresh("")
	}
	a.success("Saved " + a.showPath(i) + ".")
	return true
}

func (a *App) requestQuit() {
	d := a.dirty()
	switch len(d) {
	case 0:
		a.quit = true
	case 1:
		a.mode = mode{kind: modePrompt, prompt: &prompt{kind: promptQuit}}
	default:
		a.mode = mode{kind: modePrompt, prompt: &prompt{kind: promptQuitAll, files: d}}
	}
}

// ----- forms -----

func (a *App) rowNamed(name string) *Row {
	for i := range a.rows {
		if a.rows[i].Name == name {
			return &a.rows[i]
		}
	}
	return nil
}

func (a *App) openForm(f *form) {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	switch f.kind {
	case formAdd:
		f.title = "Add host"
		f.fields = []field{{"Name", ""}, {"Connection URI ([user@]host[:port])", ""}, {"Identity file (optional)", ""}, {"Section (optional)", ""}}
	case formEdit:
		uri := ""
		if r := a.rowNamed(f.name); r != nil {
			host := deref(r.HostName)
			if strings.Contains(host, ":") {
				host = "[" + host + "]"
			}
			if r.User != nil {
				uri += *r.User + "@"
			}
			uri += host
			if r.Port != nil {
				uri += ":" + *r.Port
			}
		}
		f.title = "Edit host " + f.name
		f.fields = []field{{"Connection URI", uri}, {"Identity file", f.identity}, {"Section", deref(f.section)}}
	case formClone:
		sec := ""
		if r := a.rowNamed(f.name); r != nil {
			sec = deref(r.Section)
		}
		f.title = "Clone host " + f.name
		f.fields = []field{{"New name", ""}, {"Section", sec}}
	case formMove:
		f.title = "Move host " + f.name
		f.fields = []field{{"Name", f.name}, {"Section", deref(f.section)}}
	case formRenameSection:
		f.title = "Rename section " + f.name
		f.fields = []field{{"New name", f.name}}
	case formAddSection:
		f.title = "New section"
		f.fields = []field{{"Name", ""}}
	}
	a.mode = mode{kind: modeForm, form: f}
}

func deref(s *string) string {
	if s == nil {
		return ""
	}
	return *s
}

func (a *App) formOp(f *form) (*op, string) {
	v := func(i int) string { return strings.TrimSpace(f.fields[i].value) }
	switch f.kind {
	case formAdd:
		if v(0) == "" || v(1) == "" {
			return nil, "Name and Connection URI are required."
		}
		p := map[string]any{"name": v(0), "uri": v(1)}
		if v(2) != "" {
			p["identity"] = v(2)
		}
		if v(3) != "" {
			p["section"] = v(3)
		}
		had := len(a.sections) > 0
		return &op{method: "add", params: p, focus: v(0), msg: func(w Written) string {
			// The call that created the catch-all says where the
			// unsectioned hosts went.
			if !had && !a.ld.Multi && len(a.sections) > 0 {
				return w.Text() + " Hosts without a section moved to " + a.sections[len(a.sections)-1].name + "."
			}
			return w.Text()
		}}, ""
	case formEdit:
		if v(0) == "" {
			return nil, "Connection URI is required."
		}
		p := map[string]any{"name": f.name, "uri": v(0)}
		removeIdentity := false
		switch id := v(1); {
		case id == f.identity:
		case id == "":
			removeIdentity = true
		default:
			p["identity"] = id
		}
		if s := v(2); s != "" && (f.section == nil || !strings.EqualFold(*f.section, s)) {
			p["section"] = s
		}
		if removeIdentity {
			p["remove_identity"] = true
		}
		return &op{method: "edit", params: p, target: f.name, focus: f.name}, ""
	case formClone:
		if v(0) == "" {
			return nil, "New name is required."
		}
		p := map[string]any{"name": f.name, "new_name": v(0)}
		var own *string
		if r := a.rowNamed(f.name); r != nil {
			own = r.Section
		}
		if s := v(1); s != "" && (own == nil || !strings.EqualFold(*own, s)) {
			p["section"] = s
		}
		return &op{method: "clone", params: p, focus: v(0)}, ""
	case formMove:
		p := map[string]any{"name": f.name}
		newName := v(0)
		if newName == f.name {
			newName = ""
		}
		sec := v(1)
		if sec != "" && f.section != nil && strings.EqualFold(*f.section, sec) {
			sec = ""
		}
		if newName == "" && sec == "" {
			return nil, "Change the name, the section, or both."
		}
		if newName != "" {
			p["new_name"] = newName
		}
		if sec != "" {
			p["section"] = sec
		}
		focus := f.name
		if newName != "" {
			focus = newName
		}
		return &op{method: "move", params: p, target: f.name, focus: focus}, ""
	case formRenameSection:
		if v(0) == "" || v(0) == f.name {
			return nil, "Give the section a new name."
		}
		p := map[string]any{"old": f.name, "new": v(0)}
		if f.file != "" {
			p["file"] = f.file
		}
		return &op{method: "rename_section", params: p}, ""
	case formAddSection:
		if v(0) == "" {
			return nil, "Section name is required."
		}
		return &op{method: "add_section", params: map[string]any{"name": v(0)}}, ""
	}
	return nil, ""
}

func (a *App) handleForm(f *form, k Key) {
	switch {
	case k.is("esc"):
		a.info("Cancelled.")
		return
	case k.is("tab", "down"):
		f.focus = (f.focus + 1) % len(f.fields)
	case k.is("shift+tab", "up"):
		f.focus = (f.focus + len(f.fields) - 1) % len(f.fields)
	case k.is("backspace"):
		if rs := []rune(f.fields[f.focus].value); len(rs) > 0 {
			f.fields[f.focus].value = string(rs[:len(rs)-1])
		}
	case k.is("enter"):
		o, e := a.formOp(f)
		if o == nil {
			f.err = e
			a.mode = mode{kind: modeForm, form: f}
			return
		}
		if ok, e := a.runOp(o, false); !ok && e != "" {
			f.err = e
			if a.mode.kind == modeNormal {
				a.mode = mode{kind: modeForm, form: f}
			}
		}
		return
	case k.ch() != 0:
		f.fields[f.focus].value += string(k.ch())
	}
	a.mode = mode{kind: modeForm, form: f}
}

func (a *App) openSettings() {
	if len(a.dirty()) > 0 {
		a.setError(DIRTY)
		return
	}
	r := a.selectedRow()
	if r == nil {
		return
	}
	host, rows, err := a.core.Settings(r.Name)
	if err != nil {
		a.setError(TUIError(err))
		return
	}
	a.mode = mode{kind: modeSettings, settings: newSettingsForm(a.core, host, rows)}
}

func (a *App) handleSettings(f *SettingsForm, k Key) {
	adding := f.Focus < 0
	if !(k.ch() != 0 || k.is("backspace")) {
		f.Fresh = false
	}
	switch {
	case k.is("esc") && adding && f.Adding != "":
		f.Adding = ""
		f.Error = ""
	case k.is("esc"):
		a.info("Cancelled.")
		return
	case k.is("ctrl+t"):
		f.toggle()
	case k.is("tab") && adding && f.Adding != "":
		f.accept()
	case k.is("down", "tab"):
		f.moveBy(1)
	case k.is("up", "shift+tab"):
		f.moveBy(-1)
	case k.is("pgdown"):
		f.jumpGroup(true)
	case k.is("pgup"):
		f.jumpGroup(false)
	case k.is("home"):
		f.first()
	case k.is("end"):
		f.last()
	case k.is("right"):
		f.cycle(true)
	case k.is("left"):
		f.cycle(false)
	case k.is("space"):
		f.space()
	case k.is("ctrl+u"):
		f.clear()
	case k.is("backspace"):
		f.backspace()
	case k.is("enter"):
		changes := f.Changes()
		if len(changes) == 0 {
			a.info("No changes.")
			return
		}
		o := &op{method: "apply_settings", params: map[string]any{"name": f.Host, "changes": changes}, target: f.Host, focus: f.Host}
		if ok, e := a.runOp(o, false); !ok && e != "" {
			f.Error = e
			if a.mode.kind == modeNormal {
				a.mode = mode{kind: modeSettings, settings: f}
			}
		}
		return
	case k.ch() != 0:
		f.typeChar(k.ch())
	}
	f.grow()
	a.mode = mode{kind: modeSettings, settings: f}
}

// ----- key handling -----

// Handle takes one key press.
func (a *App) Handle(k Key) {
	filesSel := a.filesSel
	host := a.Selected()
	a.handleKey(k)
	a.follow(filesSel, host)
}

// Press is Handle of a key name.
func (a *App) Press(name string) { a.Handle(K(name)) }

// Type presses one key per character of text, "\n" as Enter.
func (a *App) Type(text string) {
	for _, k := range Keys(text) {
		a.Handle(k)
	}
}

func (a *App) handleKey(k Key) {
	m := a.mode
	a.mode = mode{}
	if k.is("ctrl+c") {
		if m.kind == modePrompt && (m.prompt.kind == promptQuit || m.prompt.kind == promptQuitAll) {
			a.mode = m
		} else {
			if a.probe != nil {
				a.abandonProbe()
			}
			a.requestQuit()
		}
		return
	}
	switch m.kind {
	case modeNormal:
		a.msg = nil
		switch a.focus {
		case FocusEditor:
			a.handleEditor(k)
		case FocusFiles:
			a.handleFiles(k)
		case FocusTable:
			a.handleTable(k)
		case FocusSections:
			a.handleSections(k)
		}
	case modeHelp:
		if !k.is("esc", "?", "q") {
			a.mode = m
		}
	case modeForm:
		a.handleForm(m.form, k)
	case modeSettings:
		a.handleSettings(m.settings, k)
	case modePrompt:
		a.handlePrompt(m.prompt, k)
	case modeConflicts:
		a.handleConflicts(m.conflicts, k)
	case modeCombine:
		a.handleCombine(m.combine, k)
	case modeCleanup:
		a.handleCleanup(m.cleanup, k)
	case modePickFilter:
		if c := k.ch(); c != 0 {
			if col, ok := FromDigit(c, a.ld.Multi); ok {
				a.mode = mode{kind: modeFilter, column: &col, previous: a.filt.Get(col)}
			} else if a.ld.Multi {
				a.setError("Press 1-8 to pick a column.")
			} else {
				a.setError("Press 1-7 to pick a column.")
			}
		}
	case modeFilter:
		text := &a.filt.Global
		if m.column != nil {
			text = &a.filt.Columns[*m.column]
		}
		switch {
		case k.is("enter"):
		case k.is("esc"):
			*text = m.previous
			a.viewChanged()
		case k.is("backspace"):
			if rs := []rune(*text); len(rs) > 0 {
				*text = string(rs[:len(rs)-1])
			}
			a.viewChanged()
			a.mode = m
		case k.ch() != 0:
			*text += string(k.ch())
			a.viewChanged()
			a.mode = m
		default:
			a.mode = m
		}
	}
}

func (a *App) handlePrompt(p *prompt, k Key) {
	ch := rune(0)
	if c := k.ch(); c != 0 {
		ch = []rune(strings.ToLower(string(c)))[0]
	}
	switch p.kind {
	case promptDelete:
		if ch == 'y' {
			o := &op{method: "delete", params: map[string]any{"names": []string{p.name}}, target: p.name}
			if ok, e := a.runOp(o, false); !ok && e != "" {
				a.setError(e)
			}
		} else {
			a.info("Delete cancelled.")
		}
	case promptOverwrite:
		if ch == 'y' {
			if ok, e := a.runOp(p.op, true); !ok && e != "" {
				a.setError(e)
			}
		} else {
			a.info(fmt.Sprintf("Not saved. Kept the version of %s on disk.", p.name))
		}
	case promptQuit:
		switch ch {
		case 's':
			i := a.cur
			if d := a.dirty(); len(d) > 0 {
				i = d[0]
			}
			if a.saveEditor(i, false) {
				a.quit = true
			}
		case 'd':
			a.quit = true
		}
	case promptQuitAll:
		switch ch {
		case 's':
			for _, i := range p.files {
				if a.isDirty(i) && !a.saveEditor(i, false) {
					return
				}
			}
			a.quit = true
		case 'd':
			a.quit = true
		}
	case promptEditorConflict:
		switch ch {
		case 'r':
			a.reloadFile(p.file)
			a.info("Reloaded the file from disk.")
		case 'o':
			a.saveEditor(p.file, true)
		default:
			a.info("Not saved.")
		}
	case promptDiscard:
		if ch == 'y' {
			a.reloadFile(a.cur)
			a.info("Discarded the editor's changes.")
		}
	}
}

func (a *App) cycleFocus(back bool) {
	order := []Focus{FocusTable, FocusEditor}
	if len(a.sections) > 0 {
		order = append([]Focus{FocusSections}, order...)
	}
	if a.ld.Multi {
		order = append([]Focus{FocusFiles}, order...)
	}
	i := 0
	for j, f := range order {
		if f == a.focus {
			i = j
		}
	}
	n := len(order)
	if back {
		a.focus = order[(i+n-1)%n]
	} else {
		a.focus = order[(i+1)%n]
	}
}

func (a *App) handleEditor(k Key) {
	e := a.files[a.cur].editor
	switch {
	case k.is("ctrl+s"):
		a.saveEditor(a.cur, false)
	case k.is("ctrl+r"):
		if a.IsEditorModified() {
			a.mode = mode{kind: modePrompt, prompt: &prompt{kind: promptDiscard}}
		}
	case k.is("esc"):
		a.focus = FocusTable
	case k.is("tab"):
		a.cycleFocus(false)
	case k.is("shift+tab"):
		a.cycleFocus(true)
	case k.is("ctrl+space", "ctrl+@"):
		e.SwapValue(a.core)
	case k.is("space") && e.AcceptCompletion(a.core):
	default:
		e.Input(k)
	}
}

func moveSel(delta, n, cur int) int {
	if n == 0 {
		return 0
	}
	return max(0, min(cur+delta, n-1))
}

func (a *App) needHost() string {
	n := a.Selected()
	if n == "" {
		a.setError("No host selected.")
	}
	return n
}

func (a *App) handleTable(k Key) {
	n := len(a.vis)
	cur := max(a.sel, 0)
	sel := func(i int) {
		if n == 0 {
			a.sel = -1
		} else {
			a.sel = i
		}
	}
	c := k.ch()
	switch {
	case c == 'q':
		a.requestQuit()
	case c == '?':
		a.mode = mode{kind: modeHelp}
	case k.is("tab"):
		a.cycleFocus(false)
	case k.is("shift+tab"):
		a.cycleFocus(true)
	case c == 'n':
		a.openForm(&form{kind: formAddSection})
	case c == 'F' && a.ld.Multi:
		a.focus = FocusFiles
	case c == 'C' && a.ld.Multi:
		a.openConflicts()
	case c == 'M':
		a.openCombine()
	case c == 'X':
		a.openCleanup()
	case k.is("down") || c == 'j':
		sel(moveSel(1, n, cur))
	case k.is("up") || c == 'k':
		sel(moveSel(-1, n, cur))
	case k.is("home") || c == 'g':
		sel(0)
	case k.is("end") || c == 'G':
		sel(n - 1)
	case c == '0':
		a.sort = nil
		a.viewChanged()
	case c != 0 && isColumnDigit(c, a.ld.Multi):
		col, _ := FromDigit(c, a.ld.Multi)
		if a.sort != nil && a.sort.Column == col {
			a.sort = &Sort{col, !a.sort.Ascending}
		} else {
			a.sort = &Sort{col, true}
		}
		a.viewChanged()
	case c == '/':
		a.mode = mode{kind: modeFilter, previous: a.filt.Global}
	case c == 'f':
		a.mode = mode{kind: modePickFilter}
	case c == 'x':
		a.filt = Filters{}
		a.viewChanged()
	case c == 'a':
		a.openForm(&form{kind: formAdd})
	case k.is("enter"):
		if a.needHost() != "" {
			a.openSettings()
		}
	case c == 'e':
		if name := a.needHost(); name != "" {
			r := a.selectedRow()
			a.openForm(&form{kind: formEdit, name: name, identity: r.Identity, section: r.Section})
		}
	case c == 'd':
		if name := a.needHost(); name != "" {
			if len(a.dirty()) > 0 {
				a.setError(DIRTY)
			} else {
				a.mode = mode{kind: modePrompt, prompt: &prompt{kind: promptDelete, name: name, file: a.selectedRow().FileIndex}}
			}
		}
	case c == 'c':
		if name := a.needHost(); name != "" {
			a.openForm(&form{kind: formClone, name: name})
		}
	case c == 'm':
		if name := a.needHost(); name != "" {
			a.openForm(&form{kind: formMove, name: name, section: a.selectedRow().Section})
		}
	case c == 'o':
		if a.needHost() != "" {
			a.showSelectedHost()
			a.focus = FocusEditor
		}
	}
}

func isColumnDigit(c rune, multi bool) bool {
	_, ok := FromDigit(c, multi)
	return ok
}

func (a *App) handleSections(k Key) {
	n := len(a.sections) + 1
	c := k.ch()
	switch {
	case c == 'q':
		a.requestQuit()
	case c == '?':
		a.mode = mode{kind: modeHelp}
	case k.is("tab"):
		a.cycleFocus(false)
	case k.is("shift+tab"):
		a.cycleFocus(true)
	case k.is("down") || c == 'j':
		a.sectionSel = moveSel(1, n, a.sectionSel)
	case k.is("up") || c == 'k':
		a.sectionSel = moveSel(-1, n, a.sectionSel)
	case k.is("home") || c == 'g':
		a.sectionSel = 0
	case k.is("end") || c == 'G':
		a.sectionSel = n - 1
	case c == 'F' && a.ld.Multi:
		a.focus = FocusFiles
	case k.is("enter"):
		section := ""
		var picked *sectionRow
		if a.sectionSel > 0 {
			picked = &a.sections[a.sectionSel-1]
			section = picked.name
		}
		if a.ld.Multi {
			a.filt.Columns[ColFile] = ""
			if picked != nil {
				a.filt.Columns[ColFile] = a.fileName(picked.file)
			}
		}
		a.filt.Columns[ColSection] = section
		a.viewChanged()
	case c == 'R':
		if a.sectionSel == 0 {
			a.setError("Pick a section to rename.")
		} else {
			s := a.sections[a.sectionSel-1]
			f := &form{kind: formRenameSection, name: s.name}
			if s.shared {
				f.file = a.files[s.file].path
			}
			a.openForm(f)
		}
	case c == 'n':
		a.openForm(&form{kind: formAddSection})
	}
}

func (a *App) handleFiles(k Key) {
	n := len(a.ld.Files)
	c := k.ch()
	switch {
	case c == 'q':
		a.requestQuit()
	case c == '?':
		a.mode = mode{kind: modeHelp}
	case k.is("tab"):
		a.cycleFocus(false)
	case k.is("shift+tab"):
		a.cycleFocus(true)
	case k.is("esc"):
		a.focus = FocusTable
	case k.is("down") || c == 'j':
		a.filesSel = moveSel(1, n, a.filesSel)
	case k.is("up") || c == 'k':
		a.filesSel = moveSel(-1, n, a.filesSel)
	case k.is("home") || c == 'g':
		a.filesSel = 0
	case k.is("end") || c == 'G':
		a.filesSel = n - 1
	case k.is("enter"):
		e := a.ld.Files[a.filesSel]
		if e.Loaded != nil {
			a.showFile(*e.Loaded)
			a.focus = FocusEditor
		} else {
			a.setError(fmt.Sprintf("Cannot open %s: cannot read (%s).", a.displayPath(e.Path), e.Unreadable))
		}
	}
}

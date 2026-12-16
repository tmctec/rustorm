package app

// The file list editor on a workspace of several files
// (docs/tui.md, Files).
// Catalog cases: inc-tui-1 .. inc-tui-4, follow-tui-1 .. follow-tui-13.

import (
	"math/rand/v2"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/testhome"
)

// filesGolden compares actual with testdata/name, the frame of a config
// without Include lines.
func filesGolden(t *testing.T, name, actual string) {
	t.Helper()
	want, err := os.ReadFile(filepath.Join("testdata", name))
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != actual {
		t.Fatalf("%s differs from the pre-plan frame\n--- want\n%s\n--- got\n%s", name, want, actual)
	}
}

// filesNormalized is the screen with the fixture path replaced by
// <CONFIG> and the border run after it trimmed.
func filesNormalized(a *App, f *Fixture, w, h int) string {
	shown := []string{f.Path}
	if home := os.Getenv("HOME"); home != "" {
		if rel, err := filepath.Rel(home, f.Path); err == nil && !strings.HasPrefix(rel, "..") {
			shown = append(shown, "~/"+rel)
		}
	}
	var out []string
	for _, l := range drawSized(a, w, h).Lines() {
		for _, p := range shown {
			if p != "" && strings.Contains(l, p) {
				l = strings.TrimRight(strings.ReplaceAll(l, p, "<CONFIG>"), "─┐═╗")
				break
			}
		}
		out = append(out, l)
	}
	return strings.Join(out, "\n")
}

// filesShortFixture is a fixture at /tmp/.tmpXXXXXX/config, or
// C:\t\.tmpXXXXXX\config on Windows: the 22 columns of the golden's path.
// The Keys overlay cuts the editor title, so the path's length shows in the
// frame.
func filesShortFixture(t *testing.T, text string) *Fixture {
	t.Helper()
	const letters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
	base := "/tmp"
	if runtime.GOOS == "windows" {
		base = `C:\t`
		if os.Mkdir(base, 0o700) == nil {
			t.Cleanup(func() { os.Remove(base) })
		}
	}
	if _, err := os.Stat(base); err != nil {
		t.Skip("no /tmp for the fixed-length fixture path")
	}
	var dir string
	for {
		b := make([]byte, 6)
		for i := range b {
			b[i] = letters[rand.IntN(len(letters))]
		}
		dir = filepath.Join(base, ".tmp"+string(b))
		if os.Mkdir(dir, 0o700) == nil {
			break
		}
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	p := filepath.Join(dir, "config")
	if err := os.WriteFile(p, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
	return &Fixture{Dir: dir, Path: p}
}

func focusName(f Focus) string {
	return [...]string{"Files", "Sections", "Table", "Editor"}[f]
}

// inc-tui-4: a config without Include opens exactly as before the plan:
// no file list, no file column, the same help bar, keys and overlay.
func Test_inc_tui_4_no_include_frame_matches_pre_plan(t *testing.T) {
	f := filesShortFixture(t, threeHosts(t))
	a := f.app(t)
	filesGolden(t, "three_hosts_150x40.txt", filesNormalized(a, f, 150, 40))
	var bars []string
	for i := 0; i < 3; i++ {
		press(a, "tab")
		bars = append(bars, focusName(a.Focus()))
		ls := drawSized(a, 150, 40).Lines()
		bars = append(bars, ls[len(ls)-1])
	}
	press(a, "esc")
	press(a, "?")
	bars = append(bars, filesNormalized(a, f, 150, 40))
	filesGolden(t, "three_hosts_keys.txt", strings.Join(bars, "\n"))
	// F is not a key on a single file: it neither moves focus nor opens anything.
	press(a, "?")
	before := filesNormalized(a, f, 150, 40)
	press(a, "F")
	eq(t, filesNormalized(a, f, 150, 40), before)
	notContains(t, scr(a), "Files")
	notContains(t, strings.Join(tableLines(draw(a)), "\n"), "File ")
}

func Test_inc_tui_4_no_include_six_hosts_frame_matches_pre_plan(t *testing.T) {
	f := newFixture(t, sixHosts(t))
	a := f.app(t)
	filesGolden(t, "six_hosts_150x60.txt", filesNormalized(a, f, W, H))
}

var ansiRe = regexp.MustCompile(`\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[()][A-Za-z0-9]|\x1b[=>78DEHM]`)

// inc-tui-4 on a real pty: the no-Include fixture draws the text of the
// recorded frame. Bubble Tea's renderer sends only changed cells, so the
// frame is compared as text.
// Skipped when expect is not installed.
func Test_inc_tui_4_pty_no_include_frame_matches_pre_plan(t *testing.T) {
	if _, err := exec.LookPath("expect"); err != nil {
		t.Skip("expect not installed; skipping the pty run")
	}
	bin := filesBuildTUI(t)
	f := newFixture(t, threeHosts(t))
	cmd := exec.Command("expect", "-f", filepath.Join("testdata", "pty_frame.exp"), bin, f.Path)
	cmd.Env = append(append(os.Environ(), testhome.Env(f.Dir)...), "TERM=xterm-256color", "LANG=en_US.UTF-8", "LC_ALL=", "LC_CTYPE=", "NO_COLOR=", "RUSTORM_CONFIG=", "RUSTORM_BIN="+rustormBin(t), "USER=tester")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("pty run failed: %v\n%s", err, out)
	}
	raw := string(out)
	start := strings.Index(raw, "\x1b[?1049h")
	if start < 0 {
		t.Fatalf("alternate screen not entered:\n%q", raw)
	}
	end := strings.Index(raw[start:], "\x1b[?1049l")
	if end < 0 {
		t.Fatalf("alternate screen not left:\n%q", raw)
	}
	if !strings.Contains(raw, "EXIT=0") {
		t.Fatalf("q did not exit 0:\n%s", raw)
	}
	frame := ansiRe.ReplaceAllString(raw[start:start+end], " ")
	want, _ := os.ReadFile(filepath.Join("testdata", "three_hosts_150x40.txt"))
	for _, l := range strings.Split(string(want), "\n") {
		if strings.Contains(l, "<CONFIG>") {
			continue
		}
		for _, w := range strings.FieldsFunc(l, func(r rune) bool { return strings.ContainsRune(" │║┌┐└┘╔╗╚╝─═", r) }) {
			if !strings.Contains(frame, w) {
				t.Fatalf("pty frame lacks %q (golden line %q)", w, l)
			}
		}
	}
	eq(t, f.read(t), threeHosts(t))
}

// filesBuildTUI builds the Go rustorm-tui into a temp dir.
func filesBuildTUI(t *testing.T) string {
	t.Helper()
	bin := filepath.Join(t.TempDir(), "rustorm-tui")
	cmd := exec.Command("go", "build", "-o", bin, "../..")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("go build: %v\n%s", err, out)
	}
	return bin
}

// ----- a workspace of three files -----

// filesMulti is a root that includes config.d/*, which holds cypress and
// ranch; both hold a section lab.
type filesMulti struct {
	dir, root, cypress, ranch string
}

func filesSectioned(t *testing.T, base string, hosts [][2]string) string {
	f := newFixture(t, base)
	for _, h := range hosts {
		cli(t, "", f.Path, "add", h[0], h[1], "-s", "lab")
	}
	return f.read(t)
}

func newFilesMulti(t *testing.T) *filesMulti {
	dir := t.TempDir()
	d := filepath.Join(dir, "config.d")
	os.Mkdir(d, 0o700)
	m := &filesMulti{dir: dir, root: filepath.Join(dir, "config"), cypress: filepath.Join(d, "cypress"), ranch: filepath.Join(d, "ranch")}
	os.WriteFile(m.root, []byte("# root\nInclude "+d+"/*\n\nHost github\n    HostName github.com\n    User git\n"), 0o600)
	os.WriteFile(m.cypress, []byte(filesSectioned(t, "Host cypressPro\n    HostName 10.0.0.2\n    User travis\n", [][2]string{{"cypress-lab", "root@lab.cypress.example.com"}})), 0o600)
	os.WriteFile(m.ranch, []byte(filesSectioned(t, "", [][2]string{{"dcevant", "admin@dcevant.example.com"}, {"ranch-nas", "nas@10.1.0.9:2222"}})), 0o600)
	return m
}

func (m *filesMulti) app(t *testing.T) *App { return openApp(t, m.root, "", FullTheme()) }

// snapshot is every file under the temp dir, hidden ones included.
func (m *filesMulti) snapshot() map[string]string {
	out := map[string]string{}
	filepath.Walk(m.dir, func(p string, info os.FileInfo, err error) error {
		if err == nil && !info.IsDir() {
			b, _ := os.ReadFile(p)
			out[p] = string(b)
		}
		return nil
	})
	return out
}

// backupOf is where the core backs up path: <file>~, or <dir>/.<name>~
// when the Include pattern config.d/* would match <file>~.
func (m *filesMulti) backupOf(path string) string {
	if filepath.Dir(path) == filepath.Join(m.dir, "config.d") {
		return filepath.Join(filepath.Dir(path), "."+filepath.Base(path)+"~")
	}
	return path + "~"
}

func filesRead(t *testing.T, p string) string {
	t.Helper()
	b, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func filesExists(p string) bool {
	_, err := os.Stat(p)
	return err == nil
}

// filesOpen focuses the file list and shows the file at pos in load order.
func filesOpen(t *testing.T, a *App, pos int) {
	t.Helper()
	press(a, "F")
	eq(t, a.Focus(), FocusFiles)
	press(a, "g")
	for i := 0; i < pos; i++ {
		press(a, "j")
	}
	press(a, "enter")
	eq(t, a.Focus(), FocusEditor)
}

func editorTitle(t *testing.T, s string) string {
	t.Helper()
	for _, l := range strings.Split(s, "\n") {
		if strings.Contains(l, "Editor ") {
			return l
		}
	}
	t.Fatalf("no editor title:\n%s", s)
	return ""
}

func filesChanged(before, after map[string]string) []string {
	var out []string
	for p, v := range after {
		if b, ok := before[p]; !ok || b != v {
			out = append(out, p)
		}
	}
	for p := range before {
		if _, ok := after[p]; !ok {
			out = append(out, p)
		}
	}
	sort.Strings(out)
	return out
}

func mapsEqual(a, b map[string]string) bool {
	if len(a) != len(b) {
		return false
	}
	for k, v := range a {
		if b[k] != v {
			return false
		}
	}
	return true
}

// inc-tui-1: selecting a file in the file list loads it into the editor
// with its path in the title; Ctrl-S writes that file and its backup and
// nothing else, while another file's unsaved buffer keeps its edits.
func Test_inc_tui_1_file_list_selects_file_and_ctrl_s_writes_only_it(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	eq(t, a.IsMulti(), true)
	eqs(t, a.Files(), []string{m.root, m.cypress, m.ranch})
	contains(t, scr(a), "Files")
	table := strings.Join(tableLines(draw(a)), "\n")
	contains(t, table, "File")
	for _, n := range []string{"cypress", "ranch", "github", "ranch-nas"} {
		contains(t, table, n)
	}

	// An unsaved edit in the root stays unsaved throughout.
	filesOpen(t, a, 0)
	eq(t, a.ShownFile(), m.root)
	typ(a, "# root edit\n")
	press(a, "esc")
	eqs(t, a.DirtyFiles(), []string{m.root})

	before := m.snapshot()
	cypressOld := filesRead(t, m.cypress)
	filesOpen(t, a, 1)
	eq(t, a.ShownFile(), m.cypress)
	eq(t, a.EditorText(), cypressOld)
	s := scr(a)
	contains(t, editorTitle(t, s), "cypress")
	dirtyMarked := false
	for _, l := range strings.Split(s, "\n") {
		if strings.Contains(l, "• ") && strings.Contains(l, "config ") {
			dirtyMarked = true
		}
	}
	if !dirtyMarked {
		t.Fatalf("root not marked dirty:\n%s", s)
	}

	eq(t, a.Focus(), FocusEditor)
	typ(a, "# cypress edit\n")
	press(a, "ctrl+s")
	msg := a.Message()
	if !strings.HasPrefix(msg, "✔ Saved ") || !strings.Contains(msg, "cypress") {
		t.Fatalf("message %q", msg)
	}

	after := m.snapshot()
	backup := m.backupOf(m.cypress)
	eq(t, backup, filepath.Join(m.dir, "config.d/.cypress~"))
	want := []string{m.cypress, backup}
	sort.Strings(want)
	eqs(t, filesChanged(before, after), want)
	if !strings.HasPrefix(filesRead(t, m.cypress), "# cypress edit\n") {
		t.Fatal("cypress not written")
	}
	eq(t, filesRead(t, backup), cypressOld)
	eqs(t, a.DirtyFiles(), []string{m.root})
	if _, ok := after[filepath.Join(m.dir, "config~")]; ok {
		t.Fatal("root backup written")
	}
}

// inc-tui-2: o on a host from an included file shows that file with the
// cursor on its Host line.
func Test_inc_tui_2_o_opens_the_file_holding_the_host_at_its_host_line(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	eq(t, a.ShownFile(), m.root)
	selectHost(t, a, "ranch-nas")
	press(a, "o")
	eq(t, a.Focus(), FocusEditor)
	eq(t, a.ShownFile(), m.ranch)
	line := filesHostLine(filesRead(t, m.ranch), "ranch-nas")
	r, c := a.EditorCursor()
	eq(t, [2]int{r, c}, [2]int{line, 0})
	contains(t, editorTitle(t, scr(a)), "ranch")
	// A root host goes back to the root.
	press(a, "esc")
	selectHost(t, a, "github")
	press(a, "o")
	eq(t, a.ShownFile(), m.root)
	r, c = a.EditorCursor()
	eq(t, [2]int{r, c}, [2]int{3, 0})
}

func filesTwoDirty(t *testing.T, m *filesMulti) *App {
	a := m.app(t)
	filesOpen(t, a, 0)
	typ(a, "# root edit\n")
	press(a, "esc")
	filesOpen(t, a, 2)
	typ(a, "# ranch edit\n")
	press(a, "esc")
	eqs(t, a.DirtyFiles(), []string{m.root, m.ranch})
	press(a, "q")
	eq(t, a.ShouldQuit(), false)
	s := scr(a)
	// The prompt wraps where the temp path's length puts it.
	var words []string
	for _, l := range strings.Split(s, "\n") {
		if cells := strings.Split(l, "║"); len(cells) > 2 {
			words = append(words, strings.Fields(cells[1])...)
		}
	}
	prompt := strings.Join(words, " ")
	contains(t, prompt, "Unsaved changes in ")
	contains(t, prompt, "[s]ave all / [d]iscard all / [c]ancel")
	contains(t, prompt, "config,")
	contains(t, prompt, "ranch.")
	return a
}

// inc-tui-3: q with two dirty buffers asks once, listing both; s saves
// both and quits.
func Test_inc_tui_3_quit_with_two_dirty_files_save_all_writes_both(t *testing.T) {
	m := newFilesMulti(t)
	rootOld, ranchOld, cypressOld := filesRead(t, m.root), filesRead(t, m.ranch), filesRead(t, m.cypress)
	a := filesTwoDirty(t, m)
	press(a, "s")
	eq(t, a.ShouldQuit(), true)
	eq(t, filesRead(t, m.root), "# root edit\n"+rootOld)
	eq(t, filesRead(t, m.ranch), "# ranch edit\n"+ranchOld)
	eq(t, filesRead(t, m.cypress), cypressOld)
	eq(t, filesRead(t, m.backupOf(m.root)), rootOld)
	eq(t, filesRead(t, m.backupOf(m.ranch)), ranchOld)
}

// inc-tui-3: d discards both and writes neither; c returns.
func Test_inc_tui_3_quit_with_two_dirty_files_discard_all_writes_neither(t *testing.T) {
	m := newFilesMulti(t)
	before := m.snapshot()
	a := filesTwoDirty(t, m)
	press(a, "c")
	eq(t, a.ShouldQuit(), false)
	eq(t, len(a.DirtyFiles()), 2)
	press(a, "q")
	press(a, "d")
	eq(t, a.ShouldQuit(), true)
	if !mapsEqual(m.snapshot(), before) {
		t.Fatal("files changed")
	}
}

// inc-tui-3: a save refused during save-all leaves the TUI open on that file.
func Test_inc_tui_3_refused_save_keeps_the_tui_open_on_that_file(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	filesOpen(t, a, 1)
	typ(a, "Host\n")
	press(a, "esc")
	filesOpen(t, a, 2)
	typ(a, "# ranch edit\n")
	press(a, "esc")
	before := m.snapshot()
	press(a, "q")
	press(a, "s")
	eq(t, a.ShouldQuit(), false)
	eq(t, a.ShownFile(), m.cypress)
	eq(t, a.Focus(), FocusEditor)
	if !strings.HasPrefix(a.Message(), "Error: Not saved: line 1") {
		t.Fatalf("message %q", a.Message())
	}
	if !mapsEqual(m.snapshot(), before) {
		t.Fatal("files changed")
	}
}

// One dirty file in a workspace of several keeps the single-file prompt.
func Test_quit_with_one_dirty_file_uses_the_single_prompt(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	filesOpen(t, a, 1)
	typ(a, "# c\n")
	press(a, "esc")
	press(a, "q")
	contains(t, scr(a), "The editor has unsaved changes. [s]ave / [d]iscard / [c]ancel")
	press(a, "s")
	eq(t, a.ShouldQuit(), true)
	if !strings.HasPrefix(filesRead(t, m.cypress), "# c\n") {
		t.Fatal("cypress not saved")
	}
}

func Test_file_column_sorts_with_1_and_filters_with_f_1(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	all := []string{"github", "cypressPro", "cypress-lab", "dcevant", "ranch-nas"}
	eq(t, drawnOrder(a, all)[0], "github")
	press(a, "1")
	press(a, "1")
	eqs(t, drawnOrder(a, all)[:2], []string{"dcevant", "ranch-nas"})
	press(a, "0")
	press(a, "f")
	press(a, "1")
	typ(a, "ranch\n")
	eqs(t, drawnOrder(a, all), []string{"dcevant", "ranch-nas"})
	contains(t, scr(a), "filter: file~ranch")
	// 8 sorts by jump; the section column moved to 2.
	press(a, "x")
	press(a, "8")
	contains(t, strings.Join(tableLines(draw(a)), ""), "Jump▲")
}

func Test_shared_section_shows_once_per_file_and_add_to_it_is_refused(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	s := scr(a)
	contains(t, s, "lab cypress")
	contains(t, s, "lab ranch")
	before := m.snapshot()
	press(a, "a")
	typ(a, "newbox")
	press(a, "tab")
	typ(a, "root@newbox.example.com")
	press(a, "tab")
	press(a, "tab")
	typ(a, "lab\n")
	contains(t, scr(a), "Error: section lab exists in ")
	if !mapsEqual(m.snapshot(), before) {
		t.Fatal("files changed")
	}
}

func Test_edit_routes_to_the_file_holding_the_host_and_names_it(t *testing.T) {
	m := newFilesMulti(t)
	rootOld, cypressOld := filesRead(t, m.root), filesRead(t, m.cypress)
	a := m.app(t)
	selectHost(t, a, "ranch-nas")
	press(a, "e")
	backspace(a, 40)
	typ(a, "nas@10.1.0.10:2222\n")
	msg := a.Message()
	if !strings.HasPrefix(msg, "✔ ranch-nas updated in ") || !strings.HasSuffix(msg, "ranch.") {
		t.Fatalf("message %q", msg)
	}
	contains(t, filesRead(t, m.ranch), "HostName 10.1.0.10")
	eq(t, filesRead(t, m.root), rootOld)
	eq(t, filesRead(t, m.cypress), cypressOld)
	eq(t, filesExists(m.backupOf(m.ranch)), true)
	// The editor buffer of that file shows the new text.
	selectHost(t, a, "ranch-nas")
	press(a, "o")
	contains(t, a.EditorText(), "HostName 10.1.0.10")
}

func Test_forms_refuse_while_any_buffer_is_dirty(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	filesOpen(t, a, 2)
	typ(a, "# x\n")
	press(a, "esc")
	filesOpen(t, a, 0)
	press(a, "esc")
	eq(t, a.IsEditorModified(), false)
	press(a, "a")
	eq(t, a.Message(), "Error: Save or discard the editor's changes first.")
}

// filesPrivate adds an unreadable config.d/private; false when the test
// runs as root and can read it anyway.
func filesPrivate(t *testing.T, m *filesMulti) (string, bool) {
	p := filepath.Join(m.dir, "config.d/private")
	os.WriteFile(p, []byte("Host secret\n"), 0o600)
	if runtime.GOOS == "windows" {
		// A mode does not stop a read there; an entry that denies Everyone does.
		if out, err := exec.Command("icacls", p, "/deny", "*S-1-1-0:(R)").CombinedOutput(); err != nil {
			t.Fatalf("icacls: %v\n%s", err, out)
		}
		t.Cleanup(func() { exec.Command("icacls", p, "/remove:d", "*S-1-1-0").Run() })
	} else {
		os.Chmod(p, 0)
		t.Cleanup(func() { os.Chmod(p, 0o600) })
	}
	if _, err := os.ReadFile(p); err == nil {
		return p, false
	}
	return p, true
}

func Test_unreadable_include_is_listed_and_cannot_be_opened(t *testing.T) {
	m := newFilesMulti(t)
	private, ok := filesPrivate(t, m)
	if !ok {
		t.Skip("running as root")
	}
	a := m.app(t)
	contains(t, scr(a), "cannot read")
	press(a, "F")
	press(a, "g")
	for i := 0; i < 2; i++ {
		press(a, "j")
	}
	press(a, "enter")
	eq(t, a.Focus(), FocusFiles)
	if !strings.HasPrefix(a.Message(), "Error: Cannot open ") {
		t.Fatalf("message %q", a.Message())
	}
	if a.ShownFile() == private {
		t.Fatal("unreadable file shown")
	}
}

func Test_tab_cycle_includes_the_file_list_first(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	var seen []Focus
	for i := 0; i < 4; i++ {
		press(a, "tab")
		seen = append(seen, a.Focus())
	}
	eq(t, len(seen), 4)
	for i, f := range []Focus{FocusEditor, FocusFiles, FocusSections, FocusTable} {
		eq(t, seen[i], f)
	}
	press(a, "?")
	s := scr(a)
	contains(t, s, "file list")
	contains(t, s, "1-8")
}

// ----- the editor follows the browsing panes (R-editor-follows) -----

func filesHostLine(text, name string) int {
	for i, l := range strings.Split(text, "\n") {
		if strings.TrimSpace(l) == "Host "+name {
			return i
		}
	}
	return -1
}

func cursorIs(t *testing.T, a *App, row, col int) {
	t.Helper()
	r, c := a.EditorCursor()
	if r != row || c != col {
		t.Fatalf("cursor (%d, %d), want (%d, %d)", r, c, row, col)
	}
}

// follow-tui-1: moving the file-list highlight shows that file at once;
// focus stays on the list.
func Test_follow_tui_1_file_list_highlight_shows_the_file(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	press(a, "F")
	press(a, "j")
	eq(t, a.ShownFile(), m.cypress)
	eq(t, a.Focus(), FocusFiles)
	press(a, "down")
	eq(t, a.ShownFile(), m.ranch)
	eq(t, a.Focus(), FocusFiles)
	contains(t, editorTitle(t, scr(a)), "ranch")
}

// follow-tui-2: every movement key follows.
func Test_follow_tui_2_every_movement_key_follows(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	press(a, "F")
	press(a, "G")
	eq(t, a.ShownFile(), m.ranch)
	press(a, "k")
	eq(t, a.ShownFile(), m.cypress)
	press(a, "g")
	eq(t, a.ShownFile(), m.root)
	press(a, "end")
	eq(t, a.ShownFile(), m.ranch)
	press(a, "up")
	eq(t, a.ShownFile(), m.cypress)
	press(a, "home")
	eq(t, a.ShownFile(), m.root)
	eq(t, a.Focus(), FocusFiles)
}

// follow-tui-3: highlighting an unreadable file keeps the previous file
// and says nothing until Enter.
func Test_follow_tui_3_unreadable_highlight_keeps_the_previous_file(t *testing.T) {
	m := newFilesMulti(t)
	if _, ok := filesPrivate(t, m); !ok {
		t.Skip("running as root")
	}
	a := m.app(t)
	press(a, "F")
	press(a, "j")
	eq(t, a.ShownFile(), m.cypress)
	press(a, "j")
	eq(t, a.ShownFile(), m.cypress)
	eq(t, a.Message(), "")
	press(a, "enter")
	if !strings.HasPrefix(a.Message(), "Error: Cannot open ") {
		t.Fatalf("message %q", a.Message())
	}
	press(a, "j")
	eq(t, a.ShownFile(), m.ranch)
}

// follow-tui-4: browsing away and back keeps a buffer's edits and cursor.
func Test_follow_tui_4_browsing_keeps_edits_and_cursor(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	filesOpen(t, a, 0)
	typ(a, "# root edit\n")
	press(a, "down")
	text := a.EditorText()
	r, c := a.EditorCursor()
	press(a, "esc")
	press(a, "F")
	press(a, "j")
	press(a, "j")
	eq(t, a.ShownFile(), m.ranch)
	press(a, "g")
	eq(t, a.ShownFile(), m.root)
	eq(t, a.EditorText(), text)
	cursorIs(t, a, r, c)
	eq(t, a.IsEditorModified(), true)
}

// follow-tui-5: Enter on a file still shows it and focuses the editor.
func Test_follow_tui_5_enter_on_a_file_focuses_the_editor(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	filesOpen(t, a, 2)
	eq(t, a.ShownFile(), m.ranch)
	eq(t, a.Focus(), FocusEditor)
}

// follow-tui-6: a single-file workspace has no file list; browsing the
// table stays in the one file, cursor on each host's Host line.
func Test_follow_tui_6_single_file_follows_within_the_file(t *testing.T) {
	f := newFixture(t, threeHosts(t))
	a := f.app(t)
	eq(t, a.IsMulti(), false)
	press(a, "F")
	eq(t, a.Focus(), FocusTable)
	text := f.read(t)
	for _, name := range []string{"web", "db"} {
		selectHost(t, a, name)
		eq(t, a.ShownFile(), f.Path)
		cursorIs(t, a, filesHostLine(text, name), 0)
	}
}

// follow-tui-7: moving to a host in an included file shows that file at
// the host's Host line; focus stays on the table.
func Test_follow_tui_7_host_selection_shows_its_file_and_line(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	selectHost(t, a, "ranch-nas")
	eq(t, a.Focus(), FocusTable)
	eq(t, a.ShownFile(), m.ranch)
	cursorIs(t, a, filesHostLine(filesRead(t, m.ranch), "ranch-nas"), 0)
	selectHost(t, a, "cypressPro")
	eq(t, a.ShownFile(), m.cypress)
	cursorIs(t, a, filesHostLine(filesRead(t, m.cypress), "cypressPro"), 0)
}

// follow-tui-8: G, g, k, a sort and a filter all move the editor to the
// newly selected host.
func Test_follow_tui_8_every_selection_change_follows(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	check := func() {
		t.Helper()
		name := a.Selected()
		cursorIs(t, a, filesHostLine(a.EditorText(), name), 0)
	}
	press(a, "G")
	check()
	press(a, "k")
	check()
	press(a, "g")
	check()
	// Sort by host descending: the first row changes.
	press(a, "3")
	press(a, "3")
	eq(t, a.Selected(), "ranch-nas")
	check()
	press(a, "/")
	typ(a, "dcevant\n")
	eq(t, a.Selected(), "dcevant")
	eq(t, a.ShownFile(), m.ranch)
	check()
}

// follow-tui-9: the cursor lands on the Host line in the buffer, not on
// disk, when unsaved edits moved it.
func Test_follow_tui_9_follows_the_buffer_line(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	filesOpen(t, a, 2)
	press(a, "g")
	typ(a, "# one\n# two\n")
	press(a, "esc")
	selectHost(t, a, "github")
	selectHost(t, a, "ranch-nas")
	line := filesHostLine(a.EditorText(), "ranch-nas")
	eq(t, line, filesHostLine(filesRead(t, m.ranch), "ranch-nas")+2)
	cursorIs(t, a, line, 0)
}

// follow-tui-10: a filter matching nothing leaves the editor alone.
func Test_follow_tui_10_empty_table_leaves_the_editor(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	selectHost(t, a, "cypress-lab")
	file := a.ShownFile()
	r, c := a.EditorCursor()
	press(a, "/")
	typ(a, "zzz\n")
	eq(t, a.Selected(), "")
	eq(t, a.ShownFile(), file)
	cursorIs(t, a, r, c)
	press(a, "j")
	cursorIs(t, a, r, c)
}

// follow-tui-11: tabbing away and back without a new selection keeps a
// cursor the user placed.
func Test_follow_tui_11_tab_round_trip_keeps_the_cursor(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	selectHost(t, a, "ranch-nas")
	press(a, "tab")
	eq(t, a.Focus(), FocusEditor)
	press(a, "down")
	press(a, "down")
	r, c := a.EditorCursor()
	for i := 0; i < 4; i++ {
		press(a, "tab")
	}
	eq(t, a.Focus(), FocusEditor)
	eq(t, a.ShownFile(), m.ranch)
	cursorIs(t, a, r, c)
}

// follow-tui-12: o still opens the editor at the host and focuses it.
func Test_follow_tui_12_o_still_focuses_the_editor(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	selectHost(t, a, "dcevant")
	press(a, "o")
	eq(t, a.Focus(), FocusEditor)
	eq(t, a.ShownFile(), m.ranch)
	cursorIs(t, a, filesHostLine(filesRead(t, m.ranch), "dcevant"), 0)
}

// follow-tui-13: after the file list moves the editor to another file,
// returning to the table puts it back on the selected host.
func Test_follow_tui_13_back_to_table_resyncs_the_host(t *testing.T) {
	m := newFilesMulti(t)
	a := m.app(t)
	selectHost(t, a, "cypressPro")
	press(a, "F")
	press(a, "G")
	eq(t, a.ShownFile(), m.ranch)
	press(a, "esc")
	eq(t, a.Focus(), FocusTable)
	eq(t, a.ShownFile(), m.cypress)
	cursorIs(t, a, filesHostLine(filesRead(t, m.cypress), "cypressPro"), 0)
}

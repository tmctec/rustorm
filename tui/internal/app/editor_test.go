package app

// The embedded editor: highlighting, save through the
// core, the discard-or-save prompt, refusal of invalid edits, external
// changes. Catalog cases: ed-1, ed-3, ed-4, ed-5.

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/screen"
)

// edHighlightFixture is a comment, Host *, a host with an alias, a proxy
// and a jump, under a section banner (the CLI's add-section).
func edHighlightFixture(t *testing.T) string {
	t.Helper()
	f := newFixture(t, "# plain comment\nHost *\n    User me\n\nHost a b\n    HostName a.example.com\n    ProxyCommand ssh -W %h:%p gw\n    ProxyJump jumpbox\n")
	cli(t, "", f.Path, "add-section", "bob")
	return f.read(t)
}

// edStyleOf is the style of the first cell of needle inside the editor
// pane.
func edStyleOf(t *testing.T, b *screen.Buffer, needle string) screen.Style {
	t.Helper()
	all := b.Lines()
	start := -1
	for i, l := range all {
		if strings.Contains(l, "Editor ") {
			start = i
			break
		}
	}
	for y := start + 1; y < len(all); y++ {
		if bx := strings.Index(all[y], needle); bx >= 0 {
			return b.At(len([]rune(all[y][:bx])), y).St
		}
	}
	t.Fatalf("%s not in editor pane", needle)
	return screen.Style{}
}

// ed-1
func Test_ed_1_distinct_styles_per_span_kind(t *testing.T) {
	a := newFixture(t, edHighlightFixture(t)).app(t)
	b := drawSized(a, W, 100)
	comment := edStyleOf(t, b, "# plain comment")
	banner := edStyleOf(t, b, "#-----")
	label := edStyleOf(t, b, "section: bob")
	hostKw := edStyleOf(t, b, "Host a b")
	hostName := edStyleOf(t, b, "a b")
	key := edStyleOf(t, b, "HostName a.example")
	value := edStyleOf(t, b, "a.example.com")
	proxy := edStyleOf(t, b, "ssh -W %h:%p gw")
	jump := edStyleOf(t, b, "jumpbox")
	eq(t, comment.FG, screen.DarkGray)
	eq(t, comment.Italic, true)
	eq(t, banner.FG, screen.Magenta)
	eq(t, label, banner)
	eq(t, hostKw.FG, screen.Yellow)
	eq(t, hostName.FG, screen.Green)
	eq(t, key.FG, screen.Cyan)
	eq(t, proxy.FG, screen.LightRed)
	eq(t, proxy.Underline, true)
	eq(t, jump.FG, screen.LightBlue)
	eq(t, jump.Bold && jump.Underline, true)
	all := []screen.Style{comment, banner, hostKw, hostName, key, value, proxy, jump}
	for i := range all {
		for j := i + 1; j < len(all); j++ {
			if all[i] == all[j] {
				t.Fatalf("styles %d and %d are the same: %+v", i, j, all[i])
			}
		}
	}
}

func Test_ed_1_styles_stay_distinct_without_color(t *testing.T) {
	f := newFixture(t, edHighlightFixture(t))
	a := openApp(t, f.Path, "", PlainTheme())
	b := drawSized(a, W, 100)
	styles := []screen.Style{
		edStyleOf(t, b, "# plain comment"),
		edStyleOf(t, b, "#-----"),
		edStyleOf(t, b, "Host a b"),
		edStyleOf(t, b, "ssh -W %h:%p gw"),
		edStyleOf(t, b, "jumpbox"),
	}
	for _, s := range styles {
		eq(t, s.FG, screen.Default)
	}
	for i := range styles {
		for j := i + 1; j < len(styles); j++ {
			if styles[i] == styles[j] {
				t.Fatalf("styles %d and %d are the same", i, j)
			}
		}
	}
}

// edOpenAt focuses the editor at name's Host line.
func edOpenAt(t *testing.T, a *App, name string) {
	t.Helper()
	selectHost(t, a, name)
	press(a, "o")
	eq(t, a.Focus(), FocusEditor)
}

// ed-3
func Test_ed_3_edit_value_and_save_through_core(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	edOpenAt(t, a, "vps")
	press(a, "down")
	press(a, "down") // "    User root"
	press(a, "end")
	backspace(a, 4)
	typ(a, "admin")
	eq(t, a.IsEditorModified(), true)
	contains(t, scr(a), "[modified]")
	press(a, "ctrl+s")
	eq(t, f.read(t), strings.Replace(orig, "    User root\n", "    User admin\n", 1))
	b, _ := f.backup()
	eq(t, b, orig)
	eq(t, a.IsEditorModified(), false)
	contains(t, scr(a), fmt.Sprintf("✔ Saved %s.", f.Path))
	contains(t, strings.Join(tableLines(draw(a)), "\n"), "admin")
}

// ed-3: a save re-sorts hosts inside each section.
func Test_ed_3_save_resorts_sections(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	edOpenAt(t, a, "db")
	press(a, "end")
	backspace(a, 2)
	typ(a, "zz")
	press(a, "ctrl+s")
	edited := strings.Replace(orig, "Host db\n", "Host zz\n", 1)
	// The core parses, sorts the sections and renders, as check_text does.
	c, err := rpc.Start(rpc.Options{Bin: rustormBin(t), Config: f.Path, Env: testEnv("")})
	if err != nil {
		t.Fatal(err)
	}
	defer func() { c.Close(); c.Wait() }()
	_, _, expected, err := NewCore(c).CheckText(edited)
	if err != nil {
		t.Fatal(err)
	}
	now := f.read(t)
	eq(t, now, expected)
	if strings.Index(now, "Host web") > strings.Index(now, "Host zz") {
		t.Fatal(now)
	}
}

// ed-4
func Test_ed_4_quit_with_unsaved_edits_asks_discard_or_save(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	edOpenAt(t, a, "web")
	typ(a, "# note\n")
	press(a, "esc")
	press(a, "q")
	contains(t, scr(a), "The editor has unsaved changes. [s]ave / [d]iscard / [c]ancel")
	eq(t, a.ShouldQuit(), false)
	press(a, "c")
	eq(t, a.ShouldQuit(), false)
	eq(t, f.read(t), orig)
	// Ctrl-C takes the same path; d quits without writing.
	press(a, "ctrl+c")
	contains(t, scr(a), "[s]ave / [d]iscard / [c]ancel")
	press(a, "d")
	eq(t, a.ShouldQuit(), true)
	eq(t, f.read(t), orig)
	_, ok := f.backup()
	eq(t, ok, false)
}

// ed-4: s saves, then quits.
func Test_ed_4_quit_prompt_save_writes_then_quits(t *testing.T) {
	f := newFixture(t, threeHosts(t))
	a := f.app(t)
	edOpenAt(t, a, "web")
	typ(a, "# note\n")
	press(a, "ctrl+c")
	press(a, "s")
	eq(t, a.ShouldQuit(), true)
	contains(t, f.read(t), "# note\n")
}

func Test_quit_without_edits_exits_immediately(t *testing.T) {
	a := newFixture(t, threeHosts(t)).app(t)
	press(a, "q")
	eq(t, a.ShouldQuit(), true)
}

// ed-5
func Test_ed_5_invalid_edit_refused_with_line_number(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	edOpenAt(t, a, "web")
	row, _ := a.EditorCursor()
	typ(a, "Host\n")
	press(a, "ctrl+s")
	msg := fmt.Sprintf("Error: Not saved: line %d: cannot parse: Host", row+1)
	eq(t, a.Message(), msg)
	contains(t, scr(a), msg)
	eq(t, f.read(t), orig)
	_, ok := f.backup()
	eq(t, ok, false)
	r, c := a.EditorCursor()
	eq(t, r, row)
	eq(t, c, 0)
}

// Reload-then-apply for the editor: an external change prompts; reload
// takes the disk text, overwrite saves the buffer.
func Test_editor_save_after_external_change_prompts(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	edOpenAt(t, a, "web")
	typ(a, "# mine\n")
	hand := orig + "# hand edit\n"
	os.WriteFile(f.Path, []byte(hand), 0o600)
	press(a, "ctrl+s")
	contains(t, scr(a), "The file changed on disk. [r]eload (drop your edits) / [o]verwrite / [c]ancel")
	press(a, "r")
	eq(t, a.EditorText(), hand)
	eq(t, f.read(t), hand)
	// Overwrite path.
	eq(t, a.Focus(), FocusEditor)
	typ(a, "# mine\n")
	os.WriteFile(f.Path, []byte(hand+"# again\n"), 0o600)
	press(a, "ctrl+s")
	press(a, "o")
	contains(t, f.read(t), "# mine\n")
	notContains(t, f.read(t), "# again")
}

func Test_discard_reloads_from_disk(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	edOpenAt(t, a, "web")
	typ(a, "junk")
	press(a, "ctrl+r")
	contains(t, scr(a), "Discard the editor's changes? [y/N]")
	press(a, "y")
	eq(t, a.EditorText(), orig)
	eq(t, a.IsEditorModified(), false)
}

func Test_help_overlay_lists_keys(t *testing.T) {
	a := newFixture(t, threeHosts(t)).app(t)
	press(a, "?")
	s := scr(a)
	for _, k := range []string{"Ctrl-S", "f then 1-7", "move or rename host", "rename section"} {
		contains(t, s, k)
	}
	press(a, "esc")
	notContains(t, scr(a), "f then 1-7")
}

func Test_missing_config_shows_empty_table_and_creates_nothing(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "nope", "config")
	a := openApp(t, path, "", FullTheme())
	s := scr(a)
	contains(t, s, "[Hosts 0/0]")
	contains(t, s, "no hosts in")
	press(a, "q")
	if _, err := os.Stat(path); err == nil {
		t.Fatal("config created")
	}
	if _, err := os.Stat(filepath.Dir(path)); err == nil {
		t.Fatal("config dir created")
	}
}

// F4: a 103-column banner in a narrow pane scrolls with the cursor
// instead of wrapping.
func Test_editor_scrolls_horizontally_without_wrapping(t *testing.T) {
	text := threeHosts(t)
	// Shown as ~/config, so the 60-column title keeps its ln/col part.
	dir, err := os.MkdirTemp("", "r")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	path := filepath.Join(dir, "config")
	os.WriteFile(path, []byte(text), 0o600)
	a := openApp(t, path, dir, FullTheme())
	press(a, "tab")
	rule := -1
	for i, l := range splitLines(a.EditorText()) {
		if strings.HasPrefix(l, "#---") {
			rule = i
			break
		}
	}
	for i := 0; i < rule; i++ {
		press(a, "down")
	}
	press(a, "end")
	b := drawSized(a, 60, 40)
	s := b.String()
	contains(t, s, fmt.Sprintf("ln %d col 104", rule+1))
	all := b.Lines()
	start := -1
	for i, l := range all {
		if strings.Contains(l, "Editor ") {
			start = i
			break
		}
	}
	found := false
	for _, l := range all[start+1:] {
		if strings.Contains(l, "-----#") {
			found = true
		}
	}
	if !found {
		t.Fatal(s)
	}
	eq(t, a.EditorText(), text)
}

package app

// Keyword completion in the editor. Catalog cases: ed-1 .. ed-11
// (R-editor-autocomplete).

import (
	"strings"
	"testing"
)

const acLab = `# lab config

Host lab
    HostName lab.example.com
    User travis
    StrictHostKeyChecking ask

Host other
    HostName other.example.com
`

// acNewLineIn opens the editor at host and starts a new line after its
// Host line.
func acNewLineIn(t *testing.T, a *App, host string) {
	t.Helper()
	selectHost(t, a, host)
	press(a, "o")
	eq(t, a.Focus(), FocusEditor)
	press(a, "end")
	press(a, "enter")
}

// acEndOf puts the editor cursor at the end of the line reading text.
func acEndOf(t *testing.T, a *App, text string) {
	t.Helper()
	selectHost(t, a, "lab")
	press(a, "o")
	row := -1
	for i, l := range splitLines(a.EditorText()) {
		if l == text {
			row = i
			break
		}
	}
	if row < 0 {
		t.Fatalf("no line %q", text)
	}
	for r, _ := a.EditorCursor(); r < row; r, _ = a.EditorCursor() {
		press(a, "down")
	}
	press(a, "end")
}

func acLine(a *App, row int) string {
	ls := splitLines(a.EditorText())
	if row < len(ls) {
		return ls[row]
	}
	return ""
}

// acSelected is the selected text, "" with none (one line only).
func acSelected(t *testing.T, a *App) (string, bool) {
	t.Helper()
	r0, c0, r1, c1, ok := a.EditorSelection()
	if !ok {
		return "", false
	}
	eq(t, r0, r1)
	return string([]rune(acLine(a, r0))[c0:c1]), true
}

func acNoSelection(t *testing.T, a *App) {
	t.Helper()
	if s, ok := acSelected(t, a); ok {
		t.Fatalf("unexpected selection %q", s)
	}
}

func acSelection(t *testing.T, a *App, want string) {
	t.Helper()
	s, ok := acSelected(t, a)
	if !ok || s != want {
		t.Fatalf("selection %q (%v), want %q", s, ok, want)
	}
}

func acCursor(t *testing.T, a *App, row, col int) {
	t.Helper()
	r, c := a.EditorCursor()
	if r != row || c != col {
		t.Fatalf("cursor (%d, %d), want (%d, %d)", r, c, row, col)
	}
}

func Test_ed_1_ghost_text_then_space_completes(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    hostk")
	b := draw(a)
	all := b.Lines()
	y := -1
	for i, l := range all {
		if strings.Contains(l, "    hostkeyAlias") {
			y = i
			break
		}
	}
	if y < 0 {
		t.Fatal(strings.Join(all, "\n"))
	}
	bx := strings.Index(all[y], "hostkeyAlias") + len("hostk")
	x := len([]rune(all[y][:bx]))
	for dx := 0; dx < len("eyAlias"); dx++ {
		if !b.At(x+dx, y).St.Dim {
			t.Fatalf("%d: %+v", dx, *b.At(x+dx, y))
		}
	}
	eq(t, acLine(a, 3), "    hostk")
	press(a, "space")
	eq(t, acLine(a, 3), "    HostKeyAlias ")
	acCursor(t, a, 3, 17)
	acNoSelection(t, a)
	typ(a, "alias1")
	eq(t, acLine(a, 3), "    HostKeyAlias alias1")
}

func Test_ed_2_premade_port_is_selected_and_replaced(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    por ")
	eq(t, acLine(a, 3), "    Port 22")
	acSelection(t, a, "22")
	typ(a, "2222")
	eq(t, acLine(a, 3), "    Port 2222")
	acNoSelection(t, a)
}

func Test_ed_3_ctrl_space_swaps_yes_and_no(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    compr ")
	eq(t, acLine(a, 3), "    Compression yes")
	acSelection(t, a, "yes")
	press(a, "ctrl+space")
	eq(t, acLine(a, 3), "    Compression no")
	acSelection(t, a, "no")
	press(a, "ctrl+space")
	eq(t, acLine(a, 3), "    Compression yes")
}

func Test_ed_4_ctrl_space_next_choice(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acEndOf(t, a, "    StrictHostKeyChecking ask")
	press(a, "ctrl+space")
	eq(t, acLine(a, 5), "    StrictHostKeyChecking accept-new")
}

func Test_ed_5_values_are_not_completed(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    User tra")
	s := scr(a)
	if !strings.Contains(s, "    User tra▏") && !strings.Contains(s, "    User tra ") {
		t.Fatal(s)
	}
	typ(a, "vis ")
	eq(t, acLine(a, 3), "    User travis ")
	acNoSelection(t, a)
}

func Test_ed_6_exact_keyword_is_canonicalized(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    port ")
	eq(t, acLine(a, 3), "    Port 22")
	acSelection(t, a, "22")
}

func Test_ed_7_unknown_word_gets_a_plain_space(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    zzz ")
	eq(t, acLine(a, 3), "    zzz ")
	acNoSelection(t, a)
}

func Test_ed_8_host_at_column_zero(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	selectHost(t, a, "lab")
	press(a, "o")
	press(a, "up")
	acCursor(t, a, 1, 0)
	typ(a, "ho")
	s := scr(a)
	found := false
	for _, l := range strings.Split(s, "\n") {
		if strings.Contains(l, "║host ") {
			found = true
		}
	}
	if !found {
		t.Fatal(s)
	}
	press(a, "space")
	eq(t, acLine(a, 1), "Host ")
	acCursor(t, a, 1, 5)
	acNoSelection(t, a)
}

func Test_ed_9_comment_gets_a_plain_space(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    # por ")
	eq(t, acLine(a, 3), "    # por ")
	acNoSelection(t, a)
}

func Test_ed_10_free_text_value_does_not_swap(t *testing.T) {
	a := newFixture(t, acLab).app(t)
	acEndOf(t, a, "    User travis")
	press(a, "ctrl+space")
	eq(t, a.EditorText(), acLab)
	eq(t, a.IsEditorModified(), false)
}

func Test_ed_11_accepted_completion_saves(t *testing.T) {
	f := newFixture(t, acLab)
	a := f.app(t)
	acNewLineIn(t, a, "lab")
	typ(a, "    compr ")
	eq(t, a.IsEditorModified(), true)
	contains(t, scr(a), "[modified]")
	press(a, "ctrl+s")
	eq(t, a.IsEditorModified(), false)
	contains(t, f.read(t), "Host lab\n    Compression yes\n    HostName lab.example.com\n")
}

package app

// Following a host puts its Host line on the editor pane's first row.
// Catalog cases: top-1 .. top-8.

import (
	"fmt"
	"strings"
	"testing"
)

// topNames is the hosts in file order: alphabetical, as the table lists
// them, except that cypressMelissa sits directly above cypressMBP.
var topNames = []string{
	"acacia", "alder", "ash", "aspen", "balsa", "banyan", "beech", "birch", "boxwood", "buckeye",
	"butternut", "catalpa", "cedar", "cherry", "chestnut", "cottonwood", "cypressMelissa", "cypressMBP", "cypressMini", "cypressNAS",
	"deodar", "dogwood", "ebony", "elm", "fig", "fir", "ginkgo", "gum", "hazel", "hemlock",
	"hickory", "holly", "ilex", "ironwood", "jacaranda", "juniper", "katsura", "larch", "linden", "maple",
}

// topFixture is about 40 host blocks of 3 to 6 lines; cypressMelissa's is
// short so cypressMBP shows a few lines below it, and the last block is
// short so the file ends well inside one pane height of it.
func topFixture() string {
	var s strings.Builder
	s.WriteString("# lab hosts\n\n")
	for i, n := range topNames {
		fmt.Fprintf(&s, "Host %s\n    HostName %s.example.com\n", n, n)
		if n == "cypressMelissa" || i == len(topNames)-1 {
			s.WriteString("\n")
			continue
		}
		s.WriteString("    User admin\n")
		for k := 0; k < i%4; k++ {
			fmt.Fprintf(&s, "    LocalForward %d localhost:80\n", 8000+k)
		}
		s.WriteString("\n")
	}
	return s.String()
}

// topStep handles key and draws, as the real loop does after every key.
func topStep(a *App, key string) {
	press(a, key)
	draw(a)
}

// topWalkTo moves the table selection to name one row at a time, drawing
// each.
func topWalkTo(t *testing.T, a *App, name string) {
	t.Helper()
	var order []string
	for _, r := range a.VisibleRows() {
		order = append(order, r.Name)
	}
	idx := func(n string) int {
		for i, x := range order {
			if x == n {
				return i
			}
		}
		return -1
	}
	to := idx(name)
	for range order {
		at := idx(a.Selected())
		if at == to {
			return
		}
		if at < to {
			topStep(a, "j")
		} else {
			topStep(a, "k")
		}
	}
	eq(t, a.Selected(), name)
}

// topPane is the rows inside the editor pane's border, trimmed.
func topPane(a *App) []string {
	all := draw(a).Lines()
	title := 0
	for i, l := range all {
		if strings.Contains(l, "Editor ") {
			title = i
			break
		}
	}
	var out []string
	for _, l := range all[title+1 : len(all)-3] {
		out = append(out, strings.TrimRight(strings.Trim(l, "│║"), " "))
	}
	return out
}

func topFirstRow(a *App) string { return topPane(a)[0] }

func topAssertFirst(t *testing.T, a *App, name string) {
	t.Helper()
	rows := topPane(a)
	want := "Host " + name
	at := -1
	for i, l := range rows {
		if l == want {
			at = i
			break
		}
	}
	if at != 0 {
		t.Fatalf("%s is on pane row %d of %d (0 = first); pane: %q", want, at, len(rows), rows)
	}
}

func topHostLineRow(name string) int {
	for i, l := range splitLines(topFixture()) {
		if l == "Host "+name {
			return i
		}
	}
	return -1
}

func Test_top_1_selection_down_puts_host_line_first(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	draw(a)
	if topHostLineRow("fir") < len(topPane(a)) {
		t.Fatal("fir is already visible")
	}
	topWalkTo(t, a, "fir")
	topAssertFirst(t, a, "fir")
}

func Test_top_2_selection_up_puts_host_line_first(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	topWalkTo(t, a, "maple")
	topWalkTo(t, a, "hazel")
	topAssertFirst(t, a, "hazel")
}

func Test_top_3_visible_next_host_still_scrolls_to_first_row(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	draw(a)
	topWalkTo(t, a, "cypressMelissa")
	found := false
	for _, l := range topPane(a) {
		if l == "Host cypressMBP" {
			found = true
		}
	}
	if !found {
		t.Fatalf("%q", topPane(a))
	}
	// The table lists cypressMBP above cypressMelissa.
	topStep(a, "k")
	eq(t, a.Selected(), "cypressMBP")
	topAssertFirst(t, a, "cypressMBP")
}

func Test_top_4_host_near_end_of_file_is_first_row(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	draw(a)
	topWalkTo(t, a, "maple")
	topAssertFirst(t, a, "maple")
	rows := topPane(a)
	for _, l := range rows[4:] {
		if l != "" {
			t.Fatalf("%q", rows)
		}
	}
}

func Test_top_5_o_opens_editor_with_host_line_first(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	draw(a)
	topWalkTo(t, a, "hickory")
	topStep(a, "tab")
	eq(t, a.Focus(), FocusEditor)
	for i := 0; i < topHostLineRow("hickory"); i++ {
		topStep(a, "up")
	}
	eq(t, topFirstRow(a), "# lab hosts")
	topStep(a, "esc")
	topStep(a, "o")
	eq(t, a.Focus(), FocusEditor)
	topAssertFirst(t, a, "hickory")
}

func Test_top_6_arrow_keys_scroll_one_line_at_a_time(t *testing.T) {
	text := topFixture()
	all := splitLines(text)
	a := newFixture(t, text).app(t)
	topStep(a, "tab")
	eq(t, a.Focus(), FocusEditor)
	r, c := a.EditorCursor()
	eq(t, r, 0)
	eq(t, c, 0)
	h := len(topPane(a))
	for i := 0; i < h-1; i++ {
		topStep(a, "down")
	}
	eq(t, topFirstRow(a), all[0])
	for _, line := range all[1:4] {
		topStep(a, "down")
		eq(t, topFirstRow(a), line)
	}
}

func Test_top_7_write_puts_host_line_first(t *testing.T) {
	f := newFixture(t, topFixture())
	a := f.app(t)
	draw(a)
	topWalkTo(t, a, "ebony")
	topStep(a, "e")
	typ(a, "1")
	topStep(a, "enter")
	contains(t, f.read(t), "HostName ebony.example.com1")
	eq(t, a.Selected(), "ebony")
	topAssertFirst(t, a, "ebony")
}

func Test_top_8_unchanged_selection_never_rescrolls(t *testing.T) {
	text := topFixture()
	a := newFixture(t, text).app(t)
	draw(a)
	eq(t, a.Selected(), "acacia")
	// Scroll the editor to the end of the file, then select alder, the
	// second host in the file, from the table.
	topStep(a, "tab")
	for range splitLines(text) {
		topStep(a, "down")
	}
	topStep(a, "esc")
	topWalkTo(t, a, "alder")
	topAssertFirst(t, a, "alder")
	before := topPane(a)
	topStep(a, "tab")
	eq(t, a.Focus(), FocusEditor)
	topStep(a, "tab")
	eq(t, a.Focus(), FocusTable)
	eqs(t, topPane(a), before)
	eq(t, a.Selected(), "alder")
}

// edit-1: rustorm-tui --edit HOST (what rustorm editor HOST runs) opens
// with HOST selected, its Host line first in the editor pane, and the
// editor focused.
func Test_edit_1_edit_host_opens_editor_on_host_line(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	if err := a.EditHost("fir"); err != nil {
		t.Fatal(err)
	}
	if a.Selected() != "fir" {
		t.Fatalf("selected %q, want fir", a.Selected())
	}
	if a.Focus() != FocusEditor {
		t.Fatalf("focus %v, want the editor", a.Focus())
	}
	topAssertFirst(t, a, "fir")
}

// edit-2: an unknown HOST is an error and leaves the selection alone.
func Test_edit_2_edit_host_unknown_is_an_error(t *testing.T) {
	a := newFixture(t, topFixture()).app(t)
	before := a.Selected()
	err := a.EditHost("nope")
	if err == nil || err.Error() != "nope does not exist." {
		t.Fatalf("err %v, want nope does not exist.", err)
	}
	if a.Selected() != before || a.Focus() == FocusEditor {
		t.Fatalf("selection %q focus %v changed", a.Selected(), a.Focus())
	}
}

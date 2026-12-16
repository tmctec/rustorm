package app

// Initial render, sorting and filtering. Catalog cases: ui-1, web-tui-1,
// sort-*, filter-*.

import (
	"fmt"
	"strings"
	"testing"
)

func sorted(t *testing.T, key string, twice bool) []string {
	a := newFixture(t, sixHosts(t)).app(t)
	press(a, key)
	if twice {
		press(a, key)
	}
	return drawnOrder(a, six)
}

// ui-1 (render half; the pty half is pty_test.go) and web-tui-1.
func Test_ui_1_initial_render_of_three_sectioned_hosts(t *testing.T) {
	a := newFixture(t, threeHosts(t)).app(t)
	s := scr(a)
	contains(t, s, "[Hosts 3/3]")
	for _, h := range []string{"Section", "Host", "User", "HostName", "Port", "Proxy", "Jump"} {
		contains(t, s, h)
	}
	contains(t, s, "Sections")
	for _, r := range []struct {
		n string
		c int
	}{{"All", 3}, {"bob", 1}, {"other", 2}} {
		contains(t, s, fmt.Sprintf("%-14s%4d", r.n, r.c))
	}
	table := strings.Join(tableLines(draw(a)), "\n")
	contains(t, table, "vps.example.com")
	contains(t, table, "ssh -W %h:%p bastion")
	contains(t, table, "db.internal")
	eqs(t, drawnOrder(a, []string{"vps", "db", "web", "*"}), []string{"vps", "db", "web"})
	for _, l := range strings.Split(table, "\n") {
		if strings.Contains(l, " * ") && strings.Contains(l, "ServerAlive") {
			t.Fatalf("Host * is a row: %s", l)
		}
	}
	contains(t, s, "Editor ")
	contains(t, s, "# my ssh config")
	contains(t, s, "vps -> root@vps.example.com:2222")
	contains(t, s, "?:help  q:quit")
}

func Test_web_tui_1_hosts_sorted_by_name_without_defaults(t *testing.T) {
	a := newFixture(t, "Host *\n    User x\n\nHost b\n    HostName b.example.com\n\nHost a\n    HostName a.example.com\n").app(t)
	eqs(t, drawnOrder(a, []string{"a", "b", "*"}), []string{"a", "b"})
	contains(t, scr(a), "[Hosts 2/2]")
}

func Test_sort_section(t *testing.T) {
	eqs(t, sorted(t, "1", false), []string{"ant", "fox", "bee", "cat", "dog", "eel", "gnu"})
	eqs(t, sorted(t, "1", true), []string{"dog", "eel", "bee", "cat", "ant", "fox", "gnu"})
}

func Test_sort_host(t *testing.T) {
	eqs(t, sorted(t, "2", false), []string{"ant", "bee", "cat", "dog", "eel", "fox", "gnu"})
	eqs(t, sorted(t, "2", true), []string{"gnu", "fox", "eel", "dog", "cat", "bee", "ant"})
}

func Test_sort_user(t *testing.T) {
	eqs(t, sorted(t, "3", false), []string{"eel", "gnu", "ant", "bee", "cat", "fox", "dog"})
	eqs(t, sorted(t, "3", true), []string{"fox", "cat", "ant", "bee", "gnu", "eel", "dog"})
}

func Test_sort_port_numeric_missing_last(t *testing.T) {
	eqs(t, sorted(t, "5", false), []string{"bee", "ant", "eel", "cat", "dog", "fox", "gnu"})
	eqs(t, sorted(t, "5", true), []string{"eel", "ant", "bee", "cat", "dog", "fox", "gnu"})
}

func Test_sort_proxy(t *testing.T) {
	eqs(t, sorted(t, "6", false), []string{"fox", "cat", "ant", "bee", "dog", "eel", "gnu"})
	eqs(t, sorted(t, "6", true), []string{"ant", "cat", "fox", "bee", "dog", "eel", "gnu"})
}

func Test_sort_jump(t *testing.T) {
	eqs(t, sorted(t, "7", false), []string{"dog", "fox", "bee", "ant", "cat", "eel", "gnu"})
	eqs(t, sorted(t, "7", true), []string{"bee", "fox", "dog", "ant", "cat", "eel", "gnu"})
}

func Test_sort_header_marker_and_file_order_restore(t *testing.T) {
	a := newFixture(t, sixHosts(t)).app(t)
	press(a, "2")
	contains(t, scr(a), "Host▲")
	press(a, "2")
	contains(t, scr(a), "Host▼")
	press(a, "0")
	eqs(t, drawnOrder(a, six), []string{"gnu", "ant", "fox", "bee", "cat", "dog", "eel"})
}

func colFilter(a *App, col, text string) {
	press(a, "f")
	press(a, col)
	typ(a, text)
	press(a, "enter")
}

func filterCase(t *testing.T, col, text, header string, expect []string) {
	a := newFixture(t, sixHosts(t)).app(t)
	colFilter(a, col, text)
	eqs(t, drawnOrder(a, six), expect)
	s := scr(a)
	contains(t, s, header+"*")
	contains(t, s, fmt.Sprintf("[Hosts %d/7]", len(expect)))
	// Clearing the filter restores every row (restore-state).
	press(a, "f")
	press(a, col)
	backspace(a, len(text))
	press(a, "enter")
	eq(t, len(drawnOrder(a, six)), 7)
	contains(t, scr(a), "[Hosts 7/7]")
}

func Test_filter_section(t *testing.T) { filterCase(t, "1", "BO", "Section", []string{"bee", "cat"}) }
func Test_filter_host(t *testing.T)    { filterCase(t, "2", "e", "Host", []string{"bee", "eel"}) }
func Test_filter_user(t *testing.T)    { filterCase(t, "3", "de", "User", []string{"ant", "bee"}) }
func Test_filter_proxy(t *testing.T)   { filterCase(t, "6", "gw", "Proxy", []string{"ant", "cat"}) }
func Test_filter_jump(t *testing.T)    { filterCase(t, "7", "bastion", "Jump", []string{"fox", "bee"}) }

func Test_filter_combo_section_and_user(t *testing.T) {
	a := newFixture(t, sixHosts(t)).app(t)
	colFilter(a, "1", "bob")
	colFilter(a, "3", "deploy")
	eqs(t, drawnOrder(a, six), []string{"bee"})
	contains(t, scr(a), "filter: section~bob user~deploy")
	press(a, "x")
	eq(t, len(drawnOrder(a, six)), 7)
}

func Test_filter_global_any_column(t *testing.T) {
	a := newFixture(t, sixHosts(t)).app(t)
	press(a, "/")
	typ(a, "corkscrew")
	press(a, "enter")
	eqs(t, drawnOrder(a, six), []string{"fox"})
	// Esc on a filter edit restores the previous text.
	press(a, "/")
	typ(a, "zz")
	press(a, "esc")
	eq(t, a.Filters().Global, "corkscrew")
}

func Test_filter_none_shows_no_hosts_match(t *testing.T) {
	a := newFixture(t, sixHosts(t)).app(t)
	press(a, "/")
	typ(a, "zzz")
	press(a, "enter")
	s := scr(a)
	contains(t, s, "no hosts match filter: any~zzz")
	contains(t, s, "[Hosts 0/7]")
	eq(t, len(drawnOrder(a, six)), 0)
	// Row actions report the empty selection instead of acting (F7).
	press(a, "d")
	eq(t, a.Message(), "Error: No host selected.")
	contains(t, scr(a), "Error: No host selected.")
}

func Test_section_list_enter_filters_to_section(t *testing.T) {
	a := newFixture(t, sixHosts(t)).app(t)
	press(a, "shift+tab")
	eq(t, a.Focus(), FocusSections)
	press(a, "j")
	press(a, "j") // All, alpha, bob
	press(a, "enter")
	eqs(t, drawnOrder(a, six), []string{"bee", "cat"})
	press(a, "g")
	press(a, "enter")
	eq(t, len(drawnOrder(a, six)), 7)
}

func Test_plain_theme_uses_ascii_markers(t *testing.T) {
	f := newFixture(t, sixHosts(t))
	a := openApp(t, f.Path, "", PlainTheme())
	press(a, "2")
	s := scr(a)
	contains(t, s, "Host^")
	notContains(t, s, "·")
}

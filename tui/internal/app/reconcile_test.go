package app

// The Conflicts view (C)
// (rct-1 .. rct-10). The view opens on the automatic plan (D39-D41,
// auto-13, auto-14): `N resolved automatically, M need you`, one reason
// line per resolved host and A to apply them all. The pairs that need you
// are listed first, then, under their own heading, the pairs the plan
// resolves (the identical cypressPro-ext and the metadata-only lab-1).

import (
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/rpc"
)

const rctRoot = "Include ~/.ssh/config.d/*\n\nHost github\n    HostName github.com\n    User git\n"
const rctCypress = "Host cypressPro\n    HostName 10.10.0.2\n    User travis\n\nHost cypressPro-ext\n    HostName cypress.example.com\n    User travis\n    Port 2222\n\n# location: Austin DC, rack 4\nHost lab-1\n    HostName 10.10.0.30\n    User travis\n"
const rctBak = "Host cypressPro\n    HostName 10.10.0.9\n    User travis\n\n# old box\nHost cypressPro-ext\n    hostname   cypress.example.com\n    User travis\n    Port 2222\n\nHost lab-1\n    HostName 10.10.0.30\n    User travis\n\nHost printer\n    HostName 192.168.1.20\n"

// Home is a temporary home with ~/.ssh/config and its included files.
type Home struct{ dir string }

func newHome(t testing.TB, files map[string]string) *Home {
	t.Helper()
	h := &Home{dir: t.TempDir()}
	for rel, text := range files {
		h.write(t, rel, text)
	}
	return h
}

func rctHome(t testing.TB, bak string) *Home {
	return newHome(t, map[string]string{".ssh/config": rctRoot, ".ssh/config.d/cypress": rctCypress, ".ssh/config.d/cypress.bak": bak})
}

func (h *Home) path(rel string) string { return filepath.Join(h.dir, rel) }

func (h *Home) write(t testing.TB, rel, text string) {
	t.Helper()
	p := h.path(rel)
	os.MkdirAll(filepath.Dir(p), 0o700)
	if err := os.WriteFile(p, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
}

func (h *Home) read(t testing.TB, rel string) string {
	t.Helper()
	b, err := os.ReadFile(h.path(rel))
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func (h *Home) exists(rel string) bool {
	_, err := os.Stat(h.path(rel))
	return err == nil
}

func (h *Home) app(t testing.TB) *App {
	return openApp(t, h.path(".ssh/config"), h.dir, FullTheme())
}

// snapshot is every file under the home with its bytes, by relative path.
func (h *Home) snapshot(t testing.TB) string {
	t.Helper()
	var parts []string
	filepath.Walk(h.dir, func(p string, info os.FileInfo, err error) error {
		if err == nil && !info.IsDir() {
			b, _ := os.ReadFile(p)
			rel, _ := filepath.Rel(h.dir, p)
			parts = append(parts, rel+"\x00"+string(b))
		}
		return nil
	})
	sort.Strings(parts)
	return strings.Join(parts, "\x01")
}

// session is a rustorm rpc session on the home, for computing what the
// core writes.
func (h *Home) session(t testing.TB) *rpc.Client {
	t.Helper()
	c, err := rpc.Start(rpc.Options{Bin: rustormBin(t), Config: h.path(".ssh/config"), Env: testEnv(h.dir)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close(); c.Wait() })
	return c
}

// coreDecide applies decisions through the core's reconcile, as the CLI
// does.
func (h *Home) coreDecide(t testing.TB, decisions []decision) {
	t.Helper()
	c := h.session(t)
	var r struct {
		ID int `json:"report_id"`
	}
	if err := c.Into("reconcile_list", nil, &r); err != nil {
		t.Fatal(err)
	}
	if err := c.Into("reconcile_decide", map[string]any{"report_id": r.ID, "decisions": decisions}, nil); err != nil {
		t.Fatal(err)
	}
}

func rctOpen(t testing.TB, a *App) {
	t.Helper()
	press(a, "C")
	if _, ok := a.ConflictSelected(); !ok {
		t.Fatal("C opens the Conflicts view")
	}
}

func rctGoto(t testing.TB, a *App, host string) {
	t.Helper()
	press(a, "g")
	for i := 0; i < 20; i++ {
		if n, _ := a.ConflictSelected(); n == host {
			return
		}
		press(a, "down")
	}
	t.Fatalf("%s not in the Conflicts view:\n%s", host, scr(a))
}

type listedRow struct{ host, kind string }

// rctListed is the listed rows: host and kind, in screen order.
func rctListed(a *App) []listedRow {
	var out []listedRow
	for _, l := range strings.Split(scr(a), "\n") {
		inner := strings.Trim(l, "║│ ")
		toks := strings.Fields(inner)
		if len(toks) >= 4 && strings.HasPrefix(toks[2], "~/.ssh/") {
			_, kind, _ := strings.Cut(inner, toks[2])
			out = append(out, listedRow{toks[0], strings.TrimSpace(kind)})
		}
	}
	return out
}

func hasRow(rows []listedRow, host, kind string) bool {
	for _, r := range rows {
		if r.host == host && (kind == "" || strings.HasPrefix(r.kind, kind)) {
			return true
		}
	}
	return false
}

// rct-1: C opens on the automatic plan and lists every pair: the conflict
// and the orphan that need you, then the ones the plan resolves. B lists
// only what needs you.
func Test_rct_1_list_shows_pairs_and_classification(t *testing.T) {
	h := rctHome(t, rctBak)
	a := h.app(t)
	rctOpen(t, a)
	text := scr(a)
	contains(t, text, "Duplicates  2 conflicts, 1 identical, 1 orphan")
	contains(t, text, "2 resolved automatically, 1 need you.")
	contains(t, text, "cypressPro-ext: identical")
	contains(t, text, "lab-1: metadata only")
	rows := rctListed(a)
	eq(t, len(rows), 4)
	eq(t, rows[0].host, "cypressPro")
	contains(t, rows[0].kind, "conflict")
	contains(t, rows[0].kind, "need you: HostName differs")
	eq(t, rows[1], listedRow{"printer", "orphan"})
	eq(t, rows[2], listedRow{"lab-1", "conflict, labels only"})
	eq(t, rows[3], listedRow{"cypressPro-ext", "identical"})
	if strings.Index(text, "resolved automatically; decide one only to override it") < strings.LastIndex(text, "printer") {
		t.Fatalf("the resolved pairs are not under their heading:\n%s", text)
	}
	contains(t, text, "~/.ssh/config.d/cypress:1")
	contains(t, text, "~/.ssh/config.d/cypress.bak:1")
	press(a, "B")
	eq(t, len(rctListed(a)), 2)
	press(a, "B")
	eq(t, len(rctListed(a)), 4)
}

// rct-2: Enter shows the live block left and the copy right on the same
// rows; the differing HostName lines stand out, the shared User line not.
func Test_rct_2_enter_shows_blocks_side_by_side(t *testing.T) {
	h := rctHome(t, rctBak)
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "cypressPro")
	press(a, "enter")
	b := draw(a)
	rows := b.Lines()
	y := -1
	for i, l := range rows {
		if strings.Contains(l, "HostName 10.10.0.2") {
			y = i
			break
		}
	}
	if y < 0 {
		t.Fatalf("live HostName not shown:\n%s", b)
	}
	row := rows[y]
	l, r := strings.Index(row, "HostName 10.10.0.2"), strings.Index(row, "HostName 10.10.0.9")
	if r < 0 || l >= r {
		t.Fatalf("live left, copy right: %s", row)
	}
	all := b.String()
	contains(t, all, " live ~/.ssh/config.d/cypress:1 ")
	contains(t, all, " copy ~/.ssh/config.d/cypress.bak:1 ")
	contains(t, all, "HostName: 10.10.0.2 | 10.10.0.9")
	col := func(line, s string) int { return len([]rune(line[:strings.Index(line, s)])) }
	eq(t, b.At(col(row, "HostName 10.10.0.2"), y).St.Bold, true)
	eq(t, b.At(col(row, "HostName 10.10.0.9"), y).St.Bold, true)
	uy := -1
	for i, l := range rows {
		if strings.Contains(l, "User travis") {
			uy = i
			break
		}
	}
	eq(t, b.At(col(rows[uy], "User travis"), uy).St.Bold, false)
	press(a, "esc")
	eq(t, len(rctListed(a)), 4)
}

// rct-3: c writes the copy's body into the live file, byte-equal to the
// core's reconcile decision on an identical fixture, after a backup.
func Test_rct_3_take_copy_matches_core(t *testing.T) {
	h, want := rctHome(t, rctBak), rctHome(t, rctBak)
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "cypressPro")
	press(a, "c")
	want.coreDecide(t, []decision{{"cypressPro", "take_copy"}})
	snapEqual(t, h, want)
	contains(t, h.read(t, ".ssh/config.d/cypress"), "HostName 10.10.0.9")
	eq(t, a.Message(), "✔ cypressPro: took the copy from ~/.ssh/config.d/cypress.bak into ~/.ssh/config.d/cypress. 1 conflict remains.")
	// The pair is identical now, so the plan resolves it.
	contains(t, scr(a), "cypressPro: identical")
	if !hasRow(rctListed(a), "cypressPro", "identical") {
		t.Fatalf("cypressPro is not listed as identical:\n%s", scr(a))
	}
	var hn string
	for _, r := range a.VisibleRows() {
		if r.Name == "cypressPro" {
			hn = deref(r.HostName)
			break
		}
	}
	eq(t, hn, "10.10.0.9")
}

// snapEqual compares two homes file by file, ignoring the home path.
func snapEqual(t testing.TB, h, want *Home) {
	t.Helper()
	got := strings.ReplaceAll(h.snapshot(t), h.dir, "<HOME>")
	exp := strings.ReplaceAll(want.snapshot(t), want.dir, "<HOME>")
	if got != exp {
		t.Fatalf("trees differ\n--- got\n%s\n--- want\n%s", strings.ReplaceAll(got, "\x01", "\n=====\n"), strings.ReplaceAll(exp, "\x01", "\n=====\n"))
	}
}

// rct-4: l keeps the live definition: every file stays byte-identical and
// the row says kept live.
func Test_rct_4_keep_live_writes_nothing(t *testing.T) {
	h := rctHome(t, rctBak)
	before := h.snapshot(t)
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "lab-1")
	press(a, "l")
	eq(t, h.snapshot(t), before)
	eq(t, a.Message(), "✔ lab-1: kept ~/.ssh/config.d/cypress. 1 conflict remains.")
	if !hasRow(rctListed(a), "lab-1", "conflict, labels only, kept live") {
		t.Fatalf("kept live row missing:\n%s", scr(a))
	}
}

// rct-5: k steps through the differing keys; each l / c picks a side and
// the last pick writes, byte-equal to the core's per-key decision.
func Test_rct_5_key_by_key_matches_core(t *testing.T) {
	bak := strings.Replace(rctBak, "HostName 10.10.0.9\n    User travis\n", "HostName 10.10.0.9\n    User root\n", 1)
	h, want := rctHome(t, bak), rctHome(t, bak)
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "cypressPro")
	press(a, "k")
	text := scr(a)
	contains(t, text, "cypressPro key by key")
	contains(t, text, "> HostName")
	press(a, "c")
	contains(t, scr(a), "> User")
	snapEqual(t, h, want)
	press(a, "l")
	want.coreDecide(t, []decision{{"cypressPro", map[string]any{"keys": []map[string]string{{"key": "HostName", "pick": "copy"}, {"key": "User", "pick": "live"}}}}})
	snapEqual(t, h, want)
	contains(t, a.Message(), "cypressPro: took HostName from ~/.ssh/config.d/cypress.bak")
}

// rct-6: D drops every identical copy in the highlighted pair's copy file;
// the live file is untouched.
func Test_rct_6_drop_identical(t *testing.T) {
	h := rctHome(t, rctBak)
	live := h.read(t, ".ssh/config.d/cypress")
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "cypressPro")
	press(a, "D")
	bak := h.read(t, ".ssh/config.d/cypress.bak")
	notContains(t, bak, "cypressPro-ext")
	notContains(t, bak, "# old box")
	eq(t, h.read(t, ".ssh/config.d/cypress"), live)
	eq(t, a.Message(), "✔ 1 identical copy dropped from ~/.ssh/config.d/cypress.bak. 2 conflicts remain.")
	notContains(t, scr(a), "cypressPro-ext")
}

// rct-7: R on a copy file with undecided hosts is refused with the
// blockers; once every host is decided (A applies the automatic ones) it
// asks [y/N] and y moves the file into ~/.ssh/retired/.
func Test_rct_7_retire_refused_then_allowed(t *testing.T) {
	h := rctHome(t, rctBak)
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "printer")
	press(a, "R")
	eq(t, a.Message(), "Error: ~/.ssh/config.d/cypress.bak not retired; undecided: cypressPro (conflict), lab-1 (conflict), printer (orphan).")
	eq(t, h.exists(".ssh/config.d/cypress.bak"), true)
	press(a, "A")
	contains(t, a.Message(), "2 resolved automatically, 1 need you.")
	rctGoto(t, a, "cypressPro")
	press(a, "c")
	rctGoto(t, a, "printer")
	press(a, "a")
	contains(t, h.read(t, ".ssh/config"), "Host printer")
	if h.exists(".ssh/config.d/cypress.bak") {
		press(a, "g")
		press(a, "R")
		contains(t, scr(a), "Retire ~/.ssh/config.d/cypress.bak to ~/.ssh/retired/? [y/N]")
		press(a, "n")
		eq(t, h.exists(".ssh/config.d/cypress.bak"), true)
		press(a, "R")
		press(a, "y")
		eq(t, a.Message(), "✔ ~/.ssh/config.d/cypress.bak retired to ~/.ssh/retired/cypress.bak.")
	}
	eq(t, h.exists(".ssh/config.d/cypress.bak"), false)
	eq(t, h.exists(".ssh/retired/cypress.bak"), true)
	eq(t, len(a.Files()), 2)
	contains(t, scr(a), "no host is defined in two workspace files.")
}

// rct-8: Esc leaves the side-by-side view for the list and the list for the
// table, writing nothing.
func Test_rct_8_esc_leaves(t *testing.T) {
	h := rctHome(t, rctBak)
	before := h.snapshot(t)
	a := h.app(t)
	rctOpen(t, a)
	press(a, "enter")
	contains(t, scr(a), " copy ~/.ssh/config.d/cypress.bak:1 ")
	press(a, "esc")
	contains(t, scr(a), "Duplicates  2 conflicts")
	press(a, "esc")
	_, open := a.ConflictSelected()
	eq(t, open, false)
	notContains(t, scr(a), "Duplicates")
	eq(t, a.Focus(), FocusTable)
	eq(t, h.snapshot(t), before)
}

// rct-9: the table's help bar names C, the view's help bars and the ?
// overlay list the keys, every bar within 150 columns; a single file has
// no C.
func Test_rct_9_help_lists_keys(t *testing.T) {
	h := rctHome(t, rctBak)
	a := h.app(t)
	lines := draw(a).Lines()
	bar := lines[len(lines)-1]
	contains(t, bar, "C:conflicts")
	if n := len([]rune(strings.TrimRight(bar, " "))); n > 150 {
		t.Fatalf("bar is %d columns", n)
	}
	rctOpen(t, a)
	lines = draw(a).Lines()
	bar = lines[len(lines)-1]
	for _, k := range []string{"A:apply auto", "l:keep live", "c:take copy", "k:key by key", "s:skip", "D:drop identical", "R:retire file", "Esc:back"} {
		contains(t, bar, k)
	}
	if n := len([]rune(strings.TrimRight(bar, " "))); n > 150 {
		t.Fatalf("bar is %d columns: %s", n, bar)
	}
	press(a, "?")
	text := scr(a)
	for _, k := range []string{"apply every automatic resolution", "drop identical copies in file", "retire the copy file", "keep live / take copy", "pick key by key"} {
		contains(t, text, k)
	}
	press(a, "?")
	_, open := a.ConflictSelected()
	eq(t, open, true)
	press(a, "enter")
	lines = draw(a).Lines()
	contains(t, lines[len(lines)-1], "Esc:back to list")
	press(a, "k")
	lines = draw(a).Lines()
	contains(t, lines[len(lines)-1], "l:live value")
	single := newFixture(t, threeHosts(t)).app(t)
	press(single, "C")
	_, open = single.ConflictSelected()
	eq(t, open, false)
}

// rct-10: a copy changed on disk since the list was read: the decision is
// refused as stale, the list is read again, and nothing is written.
func Test_rct_10_stale_rereads(t *testing.T) {
	h := rctHome(t, rctBak)
	a := h.app(t)
	rctOpen(t, a)
	rctGoto(t, a, "cypressPro")
	h.write(t, ".ssh/config.d/cypress.bak", strings.Replace(rctBak, "10.10.0.9", "10.10.0.7", 1))
	before := h.snapshot(t)
	press(a, "c")
	eq(t, a.Message(), "Error: cypressPro changed since the report; reconcile again. Read the duplicates again.")
	eq(t, h.snapshot(t), before)
	rctGoto(t, a, "cypressPro")
	press(a, "enter")
	contains(t, scr(a), "HostName 10.10.0.7")
	press(a, "c")
	contains(t, h.read(t, ".ssh/config.d/cypress"), "HostName 10.10.0.7")
}

package app

// Host metadata in the TUI: the Notes & location group of the
// settings form, the status line, the / filter and # key: completion in
// the editor. Catalog cases: mt-1 .. mt-6.

import (
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/rpc"
)

const metaLab = `Host *
    User fallback

# the lab box
# note: Primary build box
# location: Austin DC, rack 4
# tags: prod, db
Host lab
    HostName lab.example.com
    Compression yes

Host other
    HostName other.example.com
`

// metaCore is text after the core applies changes to host, as the
// settings form's write must be: rpc apply_settings on a copy.
func metaCore(t *testing.T, text, host string, changes []SettingChange) string {
	t.Helper()
	f := newFixture(t, text)
	c, err := rpc.Start(rpc.Options{Bin: rustormBin(t), Config: f.Path, NoBackup: true, Env: testEnv("")})
	if err != nil {
		t.Fatal(err)
	}
	defer func() { c.Close(); c.Wait() }()
	if _, err := c.Call("apply_settings", map[string]any{"name": host, "changes": changes}); err != nil {
		t.Fatal(err)
	}
	return f.read(t)
}

func metaOpenFilled(t *testing.T, a *App, host string) {
	t.Helper()
	selectHost(t, a, host)
	press(a, "enter")
	if _, _, ok := a.SettingsRow(); !ok {
		t.Fatal("form did not open")
	}
}

func metaGoto(t *testing.T, a *App, key string) {
	t.Helper()
	press(a, "home")
	for i := 0; i < 400; i++ {
		if k, _, _ := a.SettingsRow(); k == key {
			return
		}
		press(a, "down")
	}
	t.Fatalf("no row %s", key)
}

func metaRow(a *App) (string, string) {
	k, v, _ := a.SettingsRow()
	return k, v
}

// mt-1: the filled view opens on the Notes & location group, first, with
// the host's labels.
func Test_mt_1_notes_group_comes_first_and_is_prefilled(t *testing.T) {
	a := newFixture(t, metaLab).app(t)
	metaOpenFilled(t, a, "lab")
	s := scr(a)
	notes, conn := strings.Index(s, "── Notes & location"), strings.Index(s, "── Connection")
	if notes < 0 || conn < 0 || notes > conn {
		t.Fatalf("Notes & location comes first:\n%s", s)
	}
	k, v := metaRow(a)
	eq(t, k, "note")
	eq(t, v, "Primary build box")
	metaGoto(t, a, "location")
	_, v = metaRow(a)
	eq(t, v, "Austin DC, rack 4")
	metaGoto(t, a, "tags")
	_, v = metaRow(a)
	eq(t, v, "prod, db")
	contains(t, scr(a), "tags in use: db, prod")
	metaGoto(t, a, "Compression")
	_, v = metaRow(a)
	eq(t, v, "yes")
}

// mt-2: editing location and tags in the form writes the comment lines,
// byte-identical to the core.
func Test_mt_2_form_writes_metadata_lines(t *testing.T) {
	f := newFixture(t, metaLab)
	a := f.app(t)
	metaOpenFilled(t, a, "lab")
	metaGoto(t, a, "location")
	press(a, "ctrl+u")
	typ(a, "Dallas")
	metaGoto(t, a, "tags")
	typ(a, ", edge")
	press(a, "enter")
	if _, _, ok := a.SettingsRow(); ok {
		t.Fatalf("form open after save: %s", a.Message())
	}
	want := metaCore(t, metaLab, "lab", []SettingChange{{"location", []string{"Dallas"}}, {"tags", []string{"prod, db, edge"}}})
	eq(t, f.read(t), want)
	contains(t, f.read(t), "# the lab box\n# note: Primary build box\n# location: Dallas\n# tags: prod, db, edge\nHost lab\n")
	b, ok := f.backup()
	eq(t, ok, true)
	eq(t, b, metaLab)
}

// mt-3: a host without metadata gets the lines from the form, above Host,
// in write order.
func Test_mt_3_form_adds_metadata_to_a_plain_host(t *testing.T) {
	f := newFixture(t, metaLab)
	a := f.app(t)
	metaOpenFilled(t, a, "other")
	// Filled view: no label rows yet; add through Add setting.
	press(a, "end")
	k, _ := metaRow(a)
	eq(t, k, "Add setting")
	typ(a, "loca")
	press(a, "tab")
	k, _ = metaRow(a)
	eq(t, k, "location")
	typ(a, "Oslo")
	press(a, "end")
	typ(a, "tags")
	press(a, "tab")
	typ(a, "lab")
	press(a, "enter")
	want := metaCore(t, metaLab, "other", []SettingChange{{"location", []string{"Oslo"}}, {"tags", []string{"lab"}}})
	eq(t, f.read(t), want)
	if !strings.HasSuffix(f.read(t), "# location: Oslo\n# tags: lab\nHost other\n    HostName other.example.com\n") {
		t.Fatalf("got:\n%s", f.read(t))
	}
}

// mt-4: the status line shows location, tags and the first note line for
// the selected host.
func Test_mt_4_status_line_shows_metadata(t *testing.T) {
	a := newFixture(t, metaLab).app(t)
	selectHost(t, a, "lab")
	contains(t, scr(a), "Austin DC, rack 4 · prod, db · Primary build box")
	selectHost(t, a, "other")
	notContains(t, scr(a), "Austin DC")
}

// mt-5: the / filter matches metadata text.
func Test_mt_5_filter_matches_metadata(t *testing.T) {
	a := newFixture(t, metaLab).app(t)
	press(a, "/")
	typ(a, "rack 4\n")
	rows := a.VisibleRows()
	eq(t, len(rows), 1)
	eq(t, rows[0].Name, "lab")
	press(a, "x")
	press(a, "/")
	typ(a, "db\n")
	var names []string
	for _, r := range a.VisibleRows() {
		names = append(names, r.Name)
	}
	eqs(t, names, []string{"lab"})
	press(a, "x")
	eq(t, len(a.VisibleRows()), 2)
}

// mt-6: typing `# lo` in the editor offers `location:`; Space accepts into
// `# location: `.
func Test_mt_6_editor_completes_metadata_keys(t *testing.T) {
	f := newFixture(t, metaLab)
	a := f.app(t)
	selectHost(t, a, "other")
	press(a, "o")
	// The cursor is on `Host other`; open a line above it and type a comment.
	press(a, "home")
	press(a, "enter")
	press(a, "up")
	typ(a, "# lo")
	contains(t, scr(a), "# location:")
	press(a, "space")
	contains(t, a.EditorText(), "# location: \nHost other\n")
	typ(a, "Oslo")
	press(a, "ctrl+s")
	contains(t, f.read(t), "# location: Oslo\nHost other\n")
	// The core reads the comment as the host's location.
	var loc string
	for _, r := range a.rows {
		if r.Name == "other" && r.Meta.Location != nil {
			loc = *r.Meta.Location
		}
	}
	eq(t, loc, "Oslo")
}

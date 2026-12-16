package app

import (
	"encoding/json"
	"fmt"
	"strings"
	"testing"
)

// Combine's side-by-side changes and per-file sections (docs/cli.md, D43).

const changesBase = "# location: rack 4\nHost box\n    HostName 10.0.0.1\n    User travis\n    IdentityFile ~/.ssh/one\n    Port 22\n"
const changesOld = "Host box\n    hostname 10.0.0.1\n    User travis\n    IdentityFile ~/.ssh/two\n    Port 22\n\nHost extra\n    HostName extra.example.com\n"

func changesHome(t testing.TB) *Home {
	return newHome(t, map[string]string{".ssh/config": changesBase, ".ssh/old": changesOld})
}

func changesPreview(t testing.TB, a *App) {
	t.Helper()
	press(a, "M")
	press(a, "t")
	typ(a, "~/.ssh/old\n")
	press(a, "enter")
	assertView(t, a, "combine preview")
	if a.CombineConflict() != "box" {
		t.Fatalf("box is not the conflict:\n%s", scr(a))
	}
}

// rowWith is the first screen line holding every part.
func rowWith(t testing.TB, a *App, parts ...string) string {
	t.Helper()
next:
	for _, l := range strings.Split(scr(a), "\n") {
		for _, p := range parts {
			if !strings.Contains(l, p) {
				continue next
			}
		}
		return l
	}
	t.Fatalf("no line holds %q:\n%s", parts, scr(a))
	return ""
}

// TESTMASTER: id=uicmb-10 tier=? parallel=yes
func Test_uicmb_10_changes_mix_both_blocks(t *testing.T) {
	h := changesHome(t)
	a := h.app(t)
	changesPreview(t, a)
	// The equal lines share a row whatever their case; the two changes are
	// the location and the identity.
	rowWith(t, a, "HostName 10.0.0.1", "hostname 10.0.0.1")
	line := rowWith(t, a, "IdentityFile ~/.ssh/one", "IdentityFile ~/.ssh/two")
	if strings.Contains(line, ">") {
		t.Fatalf("the second change is marked first: %s", line)
	}
	assertText(t, rowWith(t, a, "# location: rack 4"), ">")
	press(a, "tab")
	assertText(t, rowWith(t, a, "~/.ssh/one", "~/.ssh/two"), ">     IdentityFile")

	// The later identity with the earlier location.
	press(a, "right")
	assertText(t, a.Message(), "box: merged: 1 change from the earlier block, 1 from the later.")
	assertText(t, rowWith(t, a, "box", "~/.ssh/old"), "merged")
	assertText(t, rowWith(t, a, "~/.ssh/one", "~/.ssh/two"), ">-    IdentityFile ~/.ssh/one", ">+    IdentityFile ~/.ssh/two")
	assertText(t, scr(a), "1 conflict, 0 undecided", "1 of 2 changes written")

	// Both lines, the earlier first.
	press(a, "b")
	assertText(t, a.Message(), "box: merged: 1 change from the earlier block, 0 from the later, 1 from both.")
	if h.read(t, ".ssh/config") != changesBase {
		t.Fatal("a decision wrote before Enter")
	}
	press(a, "enter")
	assertView(t, a, "")
	want := strings.Replace(changesBase, "ssh/one\n", "ssh/one\n    IdentityFile ~/.ssh/two\n", 1)
	got := h.read(t, ".ssh/config")
	if !strings.HasPrefix(got, want) || !strings.Contains(got, "Host extra") {
		t.Fatalf("merged file:\n%s", got)
	}
	eq(t, h.read(t, ".ssh/config~"), changesBase)
}

// TESTMASTER: id=uicmb-10 tier=? parallel=yes
//
// Every change from one side is that side's whole-block decision, so the
// file is the one --keep or --replace writes; k and r settle every change.
func Test_uicmb_10_one_side_throughout_is_keep_or_replace(t *testing.T) {
	for key, flag := range map[string]string{"left": "--keep", "right": "--replace"} {
		tui, cli := changesHome(t), changesHome(t)
		a := tui.app(t)
		changesPreview(t, a)
		press(a, key)
		press(a, "shift+tab")
		press(a, key)
		press(a, "enter")
		assertView(t, a, "")
		cli.runCLI(t, "combine", cli.path(".ssh/config"), cli.path(".ssh/old"), flag, "box", "--no-probe")
		snapEqual(t, tui, cli)
	}
	a := changesHome(t).app(t)
	changesPreview(t, a)
	press(a, "b")
	press(a, "r")
	assertText(t, rowWith(t, a, "box", "~/.ssh/old"), "replace")
	press(a, "k")
	assertText(t, rowWith(t, a, "box", "~/.ssh/old"), "keep")
}

// TESTMASTER: id=uicmb-10 tier=? parallel=yes
//
// An input that changes after the choices were made drops the choices that
// no longer fit and keeps Combine open.
func Test_uicmb_10_stale_choices_are_dropped(t *testing.T) {
	h := changesHome(t)
	a := h.app(t)
	changesPreview(t, a)
	press(a, "b")
	h.write(t, ".ssh/old", strings.Replace(changesOld, "    Port 22\n", "    Port 2222\n", 1)+"\nHost late\n    HostName late\n")
	before := h.snapshot(t)
	press(a, "enter")
	assertText(t, a.Message(), "changed since the preview; the preview is read again.")
	assertView(t, a, "combine preview")
	if h.snapshot(t) != before {
		t.Fatal("a stale preview wrote")
	}
	assertText(t, scr(a), "Port 2222")
}

// TESTMASTER: id=uicmb-11 tier=? parallel=yes
func Test_uicmb_11_section_per_file_matches_cli(t *testing.T) {
	tui, cli := changesHome(t), changesHome(t)
	a := tui.app(t)
	press(a, "M")
	press(a, "t")
	typ(a, "~/.ssh/old\n")
	press(a, "s")
	assertText(t, scr(a), "Section for ~/.ssh/old (empty: its own sections): ")
	typ(a, "attic\n")
	assertText(t, a.Message(), "Every host of ~/.ssh/old joins section attic.")
	rowWith(t, a, "input 1", "~/.ssh/old", "section: attic")
	press(a, "enter")
	press(a, "k")
	press(a, "enter")
	assertView(t, a, "")
	cli.runCLI(t, "combine", cli.path(".ssh/config"), cli.path(".ssh/old"), "--keep", "box", "--no-probe",
		"--file-section", cli.path(".ssh/old")+"=attic")
	snapEqual(t, tui, cli)
	assertText(t, tui.read(t, ".ssh/config"), "section: attic")
}

// TESTMASTER: id=uicmb-11 tier=? parallel=yes
func Test_uicmb_11_section_needs_a_picked_file_and_clears(t *testing.T) {
	a := combineHome(t).app(t)
	press(a, "M")
	press(a, "down")
	press(a, "s")
	assertText(t, a.Message(), "Error: Pick the file first.")
	press(a, "space")
	press(a, "s")
	typ(a, "lab\n")
	rowWith(t, a, "input 1", "section: lab")
	press(a, "s")
	backspace(a, 3)
	typ(a, "\n")
	assertText(t, a.Message(), "~/.ssh/config.d/legacy keeps its own sections.")
	notContains(t, scr(a), "section: lab")
}

// TESTMASTER: id=rpc_combine_takes tier=? parallel=yes
//
// combine_preview refuses takes that do not fit and an unknown carry, and
// answers the rows the view draws.
func Test_rpc_combine_takes_and_carry_are_checked(t *testing.T) {
	h := changesHome(t)
	c := h.session(t)
	params := func(extra string) json.RawMessage {
		return json.RawMessage(fmt.Sprintf(`{"inputs": [%q, %q]%s}`, h.path(".ssh/config"), h.path(".ssh/old"), extra))
	}
	for extra, want := range map[string]string{
		`, "takes": {"box": ["later"]}`:         "box has 2 changes; takes names 1.",
		`, "takes": {"box": ["left", "later"]}`: "takes must map a host to a list of earlier, later or both.",
		`, "takes": {"nosuch": ["later"]}`:      "nosuch is not a conflict.",
		`, "sections": {"x": 1}`:                "sections must map a file to a section name.",
		`, "sections": {"/nosuch": "lab"}`:      "/nosuch is not one of the files",
		`, "carry": 99`:                         "carry: no preview_id 99 in this session.",
	} {
		if _, err := c.Call("combine_preview", params(extra)); err == nil || !strings.Contains(err.Error(), want) {
			t.Fatalf("%s: got %v, want %q", extra, err, want)
		}
	}
	var out struct {
		Preview combinePreview `json:"preview"`
		Ready   bool           `json:"ready"`
	}
	if err := c.Into("combine_preview", params(`, "takes": {"box": ["earlier", "later"]}`), &out); err != nil {
		t.Fatal(err)
	}
	k := out.Preview.Conflicts[0]
	if !out.Ready || k.Changes != 2 || k.Merged == nil || len(k.Rows) != 6 {
		t.Fatalf("unexpected preview: ready %v, %+v", out.Ready, k)
	}
	row := k.Rows[4]
	eq(t, row.Kind, "changed")
	eq(t, (*row.Earlier)[row.Spans[0][0]:row.Spans[0][1]], "one")
	eq(t, (*row.Later)[row.Spans[1][0]:row.Spans[1][1]], "two")
}

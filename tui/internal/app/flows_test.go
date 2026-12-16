package app

// Add, edit, delete, clone, move and rename-section flows. Each asserts the file equals what
// the core writes for the same operation (here: the rustorm CLI on a copy
// of the fixture), plus reload-then-apply. Catalog cases: web-tui-2..7.

import (
	"fmt"
	"os"
	"strings"
	"testing"
)

// coreText is text after the rustorm commands cmds, each run on a copy.
func coreText(t *testing.T, text string, cmds ...[]string) string {
	t.Helper()
	f := newFixture(t, text)
	for _, c := range cmds {
		cli(t, "", f.Path, c...)
	}
	return f.read(t)
}

func flowSections(t *testing.T, text string) []string {
	t.Helper()
	f := newFixture(t, text)
	out := cli(t, "", f.Path, "sections")
	var rows []string
	for _, l := range strings.Split(strings.TrimSpace(out), "\n") {
		if w := strings.Fields(l); len(w) >= 2 {
			rows = append(rows, w[0]+" "+w[1])
		}
	}
	return rows
}

// web-tui-2
func Test_web_tui_2_add_writes_host_and_backup(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	press(a, "a")
	contains(t, scr(a), "Add host")
	typ(a, "newbox")
	press(a, "tab")
	typ(a, "root@newbox.example.com:2200")
	press(a, "tab")
	typ(a, "~/.ssh/k.pem")
	press(a, "enter")
	expected := coreText(t, orig, []string{"add", "newbox", "root@newbox.example.com:2200", "-i", "~/.ssh/k.pem"})
	eq(t, f.read(t), expected)
	contains(t, f.read(t), "Host newbox\n    HostName newbox.example.com\n    User root\n    Port 2200\n    IdentityFile ~/.ssh/k.pem\n")
	b, ok := f.backup()
	eq(t, ok, true)
	eq(t, b, orig)
	s := scr(a)
	contains(t, s, "✔ newbox added. Connect with: ssh newbox")
	contains(t, s, "[Hosts 4/4]")
	eq(t, a.Selected(), "newbox")
}

func Test_add_into_new_section_on_unsectioned_file_reports_catch_all(t *testing.T) {
	f := newFixture(t, "Host a\n    HostName a.example.com\n")
	a := f.app(t)
	press(a, "a")
	typ(a, "b")
	press(a, "tab")
	typ(a, "u@b.example.com")
	press(a, "tab")
	press(a, "tab")
	typ(a, "bob\n")
	eq(t, a.Message(), "✔ b added to section bob. Connect with: ssh b Hosts without a section moved to other.")
	contains(t, scr(a), "Sections")
}

// web-tui-3
func Test_web_tui_3_duplicate_add_shows_inline_error_file_unchanged(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	press(a, "a")
	typ(a, "vps")
	press(a, "tab")
	typ(a, "root@other.example.com\n")
	s := scr(a)
	contains(t, s, "Add host")
	contains(t, s, "Error: vps already exists. Press e on vps to edit it.")
	eq(t, f.read(t), orig)
	_, ok := f.backup()
	eq(t, ok, false)
	press(a, "esc")
	notContains(t, scr(a), "Add host")
}

// web-tui-4
func Test_web_tui_4_edit_with_emptied_identity_removes_identityfile(t *testing.T) {
	orig := threeHosts(t)
	contains(t, orig, "IdentityFile ~/.ssh/vps.pem")
	f := newFixture(t, orig)
	a := f.app(t)
	selectHost(t, a, "vps")
	press(a, "e")
	s := scr(a)
	contains(t, s, "Edit host vps")
	contains(t, s, "Connection URI: root@vps.example.com:2222")
	backspace(a, len("root@vps.example.com:2222"))
	typ(a, "emre@vps.example.com:2400")
	press(a, "tab")
	backspace(a, len("~/.ssh/vps.pem"))
	press(a, "enter")
	expected := coreText(t, orig, []string{"edit", "vps", "emre@vps.example.com:2400"}, []string{"unset", "vps", "IdentityFile"})
	now := f.read(t)
	eq(t, now, expected)
	notContains(t, now, "IdentityFile")
	contains(t, now, "Host vps\n    HostName vps.example.com\n    User emre\n    Port 2400\n")
	contains(t, now, "# my ssh config\n")
	contains(t, now, "# the web box\nHost web\n")
	contains(t, now, "    ProxyCommand ssh -W %h:%p bastion\n")
	eq(t, a.Message(), "✔ vps updated.")
	// One write, one backup: the backup is the file before the edit.
	b, _ := f.backup()
	eq(t, b, orig)
}

// web-tui-5
func Test_web_tui_5_delete_confirmed(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	selectHost(t, a, "db")
	press(a, "d")
	contains(t, scr(a), fmt.Sprintf("Delete host db from %s? [y/N]", a.displayPath(f.Path)))
	press(a, "y")
	expected := coreText(t, orig, []string{"delete", "db"})
	now := f.read(t)
	eq(t, now, expected)
	notContains(t, now, "Host db")
	contains(t, now, "# the web box\nHost web\n")
	b, _ := f.backup()
	eq(t, b, orig)
	s := scr(a)
	contains(t, s, "✔ db deleted.")
	contains(t, s, "[Hosts 2/2]")
}

// web-tui-6
func Test_web_tui_6_delete_cancelled_leaves_file_unchanged(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	selectHost(t, a, "vps")
	press(a, "d")
	press(a, "n")
	eq(t, f.read(t), orig)
	_, ok := f.backup()
	eq(t, ok, false)
	eq(t, a.Message(), "Delete cancelled.")
	press(a, "d")
	press(a, "enter")
	eq(t, f.read(t), orig)
	contains(t, scr(a), "[Hosts 3/3]")
}

func Test_clone_flow_matches_core(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	selectHost(t, a, "web")
	press(a, "c")
	s := scr(a)
	contains(t, s, "Clone host web")
	contains(t, s, "Section: other")
	typ(a, "web2\n")
	expected := coreText(t, orig, []string{"clone", "web", "web2"})
	eq(t, f.read(t), expected)
	contains(t, f.read(t), "Host web2\n    HostName web2.example.com\n")
	eq(t, a.Message(), "✔ web2 added. Connect with: ssh web2")
	selectHost(t, a, "web")
	press(a, "c")
	typ(a, "db\n")
	contains(t, scr(a), "Error: db already exists.")
	eq(t, f.read(t), expected)
}

func Test_move_to_section_flow_matches_core(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	selectHost(t, a, "db")
	press(a, "m")
	contains(t, scr(a), "Move host db")
	press(a, "tab")
	backspace(a, len("other"))
	typ(a, "bob\n")
	expected := coreText(t, orig, []string{"move", "db", "-s", "bob"})
	eq(t, f.read(t), expected)
	eq(t, a.Message(), "✔ db moved to section bob.")
	contains(t, scr(a), fmt.Sprintf("%-14s%4d", "bob", 2))
	selectHost(t, a, "db")
	press(a, "m")
	backspace(a, 2)
	typ(a, "pg\n")
	eq(t, a.Message(), "✔ db renamed to pg. Connect with: ssh pg")
	selectHost(t, a, "pg")
	press(a, "m")
	press(a, "enter")
	contains(t, scr(a), "Error: Change the name, the section, or both.")
}

func Test_rename_section_flow_matches_core(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	press(a, "shift+tab")
	press(a, "j")
	press(a, "R")
	contains(t, scr(a), "Rename section bob")
	backspace(a, 3)
	typ(a, "cypresspt\n")
	expected := coreText(t, orig, []string{"rename-section", "bob", "cypresspt"})
	eq(t, f.read(t), expected)
	eq(t, a.Message(), "✔ section bob renamed to cypresspt.")
	contains(t, scr(a), "cypresspt")
}

// web-tui-7, no conflict: a hand edit to another host survives a TUI write.
func Test_web_tui_7_reload_then_apply_keeps_hand_edit(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	hand := strings.Replace(orig, "    User postgres\n", "    User postgres\n    # hand edit\n    Compression yes\n", 1)
	os.WriteFile(f.Path, []byte(hand), 0o600)
	selectHost(t, a, "vps")
	press(a, "d")
	press(a, "y")
	expected := coreText(t, hand, []string{"delete", "vps"})
	now := f.read(t)
	eq(t, now, expected)
	contains(t, now, "    # hand edit\n    Compression yes\n")
	b, _ := f.backup()
	eq(t, b, hand)
}

// web-tui-7, conflict: the target host itself changed on disk; the TUI
// asks, and "no" keeps the disk version untouched.
func Test_web_tui_7_conflict_on_same_host_prompts(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	selectHost(t, a, "vps")
	press(a, "e")
	hand := strings.Replace(orig, "    User root\n", "    User handmade\n", 1)
	os.WriteFile(f.Path, []byte(hand), 0o600)
	press(a, "enter")
	contains(t, scr(a), "vps changed on disk since it was loaded. Overwrite it? [y/N]")
	press(a, "n")
	eq(t, f.read(t), hand)
	contains(t, a.Message(), "Kept the version of vps on disk")
	contains(t, strings.Join(tableLines(draw(a)), "\n"), "handmade")
	os.WriteFile(f.Path, []byte(strings.Replace(orig, "    User root\n", "    User again\n", 1)), 0o600)
	selectHost(t, a, "vps")
	press(a, "e")
	typ(a, "\n")
	contains(t, scr(a), "Overwrite it? [y/N]")
	press(a, "y")
	contains(t, f.read(t), "Host vps\n    HostName vps.example.com\n    User handmade\n")
}

func Test_forms_refuse_while_editor_has_unsaved_edits(t *testing.T) {
	f := newFixture(t, threeHosts(t))
	a := f.app(t)
	press(a, "tab")
	eq(t, a.Focus(), FocusEditor)
	press(a, "x")
	press(a, "esc")
	press(a, "a")
	eq(t, a.Message(), "Error: Save or discard the editor's changes first.")
	notContains(t, scr(a), "Add host")
}

// addsec-tui: n creates a section exactly as the core does.
func Test_addsec_tui_new_section_key_writes_the_banner_and_catch_all(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	press(a, "shift+tab")
	eq(t, a.Focus(), FocusSections)
	press(a, "n")
	contains(t, scr(a), "New section")
	typ(a, "lab\n")
	expected := coreText(t, orig, []string{"add-section", "lab"})
	eq(t, f.read(t), expected)
	b, _ := f.backup()
	eq(t, b, orig)
	eq(t, a.Message(), "✔ section lab added.")
	contains(t, scr(a), "lab")
	eqs(t, flowSections(t, f.read(t)), []string{"bob 1", "lab 0", "other 2"})

	orig2 := "Host a\n    HostName a.example.com\n\nHost b\n    HostName b.example.com\n"
	f2 := newFixture(t, orig2)
	a2 := f2.app(t)
	press(a2, "n")
	typ(a2, "work\n")
	expected2 := coreText(t, orig2, []string{"add-section", "work"})
	eq(t, f2.read(t), expected2)
	contains(t, f2.read(t), "section: work")
	contains(t, f2.read(t), "section: other")
	eq(t, a2.Message(), "✔ section work added; other created with 2 hosts.")
	contains(t, scr(a2), "Sections")
	press(a2, "n")
	typ(a2, "WORK\n")
	contains(t, scr(a2), "Error: section WORK already exists.")
	eq(t, f2.read(t), expected2)
	press(a2, "esc")
}

// addsec-tui (negative): Esc cancels the form and nothing is written.
func Test_addsec_tui_esc_cancels_without_writing(t *testing.T) {
	orig := threeHosts(t)
	f := newFixture(t, orig)
	a := f.app(t)
	press(a, "n")
	typ(a, "lab")
	press(a, "esc")
	notContains(t, scr(a), "New section")
	eq(t, f.read(t), orig)
	_, ok := f.backup()
	eq(t, ok, false)
	eq(t, a.Message(), "Cancelled.")
	press(a, "n")
	typ(a, "\n")
	contains(t, scr(a), "Error: Section name is required.")
	eq(t, f.read(t), orig)
}

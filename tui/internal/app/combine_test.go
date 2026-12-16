package app

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

const combineRoot = "Include ~/.ssh/config.d/*\n\nHost *\n    ServerAliveInterval 30\n\nHost nas\n    HostName nas.local\n\nHost vps\n    HostName vps.example.com\n    User root\n"
const combineLegacy = "Host *\n    ServerAliveInterval 60\n    Compression yes\n\nHost vps\n    HostName old-vps.example.com\n    User admin\n\nHost nas\n    HostName 192.168.1.10\n\nHost printer\n    HostName 192.168.1.20\n"

func combineHome(t testing.TB) *Home {
	return newHome(t, map[string]string{
		".ssh/config": combineRoot, ".ssh/config.d/legacy": combineLegacy,
	})
}

func (h *Home) runCLI(t testing.TB, args ...string) string {
	t.Helper()
	cmd := exec.Command(rustormBin(t), append([]string{"--config", h.path(".ssh/config")}, args...)...)
	cmd.Env = append(os.Environ(), testEnv(h.dir)...)
	out, err := cmd.CombinedOutput()
	if err != nil {
		exit, ok := err.(*exec.ExitError)
		if !ok || exit.ExitCode() != 1 || args[0] != "cleanup" {
			t.Fatalf("rustorm %v: %v\n%s", args, err, out)
		}
	}
	return string(out)
}

func (h *Home) combineCLI(t testing.TB, flags ...string) {
	t.Helper()
	h.runCLI(t, append([]string{
		"combine", h.path(".ssh/config"), h.path(".ssh/config.d/legacy"),
		"--keep", "nas", "--replace", "vps", "--no-probe",
	}, flags...)...)
}

func assertView(t testing.TB, a *App, want string) {
	t.Helper()
	if got := a.ViewName(); got != want {
		t.Fatalf("view = %q, want %q (message %q)", got, want, a.Message())
	}
}

func assertText(t testing.TB, text string, parts ...string) {
	t.Helper()
	for _, part := range parts {
		if !strings.Contains(text, part) {
			t.Fatalf("missing %q in:\n%s", part, text)
		}
	}
}

func combinePick(a *App) {
	press(a, "M")
	press(a, "down")
	press(a, "space")
}

func combinePreviewForTest(t testing.TB, a *App) {
	t.Helper()
	combinePick(a)
	assertView(t, a, "combine files")
	press(a, "enter")
	assertView(t, a, "combine preview")
}

func combineDecide(t testing.TB, a *App, host, key string) {
	t.Helper()
	press(a, "g")
	for range 10 {
		if a.CombineConflict() == host {
			press(a, key)
			return
		}
		press(a, "down")
	}
	t.Fatalf("%s not listed as a conflict:\n%s", host, scr(a))
}

// TESTMASTER: id=uicmb-1 tier=? parallel=yes
func Test_uicmb_1_lists_loaded_files_and_a_path_entry(t *testing.T) {
	h := combineHome(t)
	h.write(t, "old/extra", "Host extra\n    HostName extra.example.com\n")
	a := h.app(t)
	press(a, "M")
	assertText(t, scr(a), "Combine  pick the base", "base      ~/.ssh/config ", "          ~/.ssh/config.d/legacy", "output    ~/.ssh/config (the base)")
	press(a, "t")
	assertText(t, scr(a), "Add file: ")
	typ(a, "~/old/extra\n")
	assertText(t, scr(a), "input 1   ~/old/extra")
	press(a, "t")
	typ(a, "~/old/none\n")
	assertText(t, a.Message(), "Error: ~/old/none is not a file. Type the path of a config file.")
}

// TESTMASTER: id=uicmb-2 tier=? parallel=yes
func Test_uicmb_2_preview_shows_text_defaults_and_conflicts_and_writes_nothing(t *testing.T) {
	h := combineHome(t)
	before := h.snapshot(t)
	a := h.app(t)
	combinePreviewForTest(t, a)
	assertText(t, scr(a),
		"Host *: Compression yes added from ~/.ssh/config.d/legacy.",
		"Host *: ServerAliveInterval 60 from ~/.ssh/config.d/legacy skipped, keeping 30.",
		"2 conflicts, 2 undecided", "merged text", "HostName 192.168.1.20")
	if h.snapshot(t) != before {
		t.Fatal("the preview changed the fixture")
	}
}

// TESTMASTER: id=uicmb-3 tier=? parallel=yes
func Test_uicmb_3_decisions_match_cli(t *testing.T) {
	tui, cli := combineHome(t), combineHome(t)
	a := tui.app(t)
	combinePreviewForTest(t, a)
	combineDecide(t, a, "nas", "k")
	combineDecide(t, a, "vps", "r")
	assertText(t, scr(a), "2 conflicts, 0 undecided")
	press(a, "enter")
	assertView(t, a, "")
	assertText(t, a.Message(), "combined 2 files into", "3 hosts, 0 sections, 2 conflicts.")
	cli.combineCLI(t)
	snapEqual(t, tui, cli)
	assertText(t, tui.read(t, ".ssh/config"), "old-vps.example.com")
}

// TESTMASTER: id=uicmb-4 tier=? parallel=yes
func Test_uicmb_4_esc_writes_nothing(t *testing.T) {
	h := combineHome(t)
	before := h.snapshot(t)
	a := h.app(t)
	combinePreviewForTest(t, a)
	combineDecide(t, a, "nas", "k")
	combineDecide(t, a, "vps", "r")
	press(a, "esc")
	assertView(t, a, "combine files")
	press(a, "esc")
	assertView(t, a, "")
	assertText(t, a.Message(), "Combine cancelled; nothing written.")
	if h.snapshot(t) != before {
		t.Fatal("cancelling Combine changed the fixture")
	}
}

// TESTMASTER: id=uicmb-5 tier=? parallel=yes
func Test_uicmb_5_write_refused_until_each_conflict_is_decided(t *testing.T) {
	h := combineHome(t)
	before := h.snapshot(t)
	a := h.app(t)
	combinePreviewForTest(t, a)
	combineDecide(t, a, "nas", "k")
	press(a, "enter")
	assertText(t, a.Message(), "Error: 1 conflict is left undecided; nothing written. Press k to keep or r to replace each one.")
	assertView(t, a, "combine preview")
	if h.snapshot(t) != before {
		t.Fatal("Combine wrote with an undecided conflict")
	}
	combineDecide(t, a, "vps", "r")
	press(a, "enter")
	assertView(t, a, "")
	if h.snapshot(t) == before {
		t.Fatal("Combine did not write after both decisions")
	}
}

// TESTMASTER: id=uicmb-6 tier=? parallel=yes
func Test_uicmb_6_output_elsewhere_leaves_the_base(t *testing.T) {
	tui, cli := combineHome(t), combineHome(t)
	a := tui.app(t)
	combinePick(a)
	press(a, "o")
	assertText(t, scr(a), "Output (empty: the base): ")
	typ(a, "~/merged\n")
	assertText(t, scr(a), "output    ~/merged")
	press(a, "enter")
	combineDecide(t, a, "nas", "k")
	combineDecide(t, a, "vps", "r")
	press(a, "enter")
	assertView(t, a, "")
	if tui.read(t, ".ssh/config") != combineRoot {
		t.Fatal("Combine changed the base instead of writing the requested output")
	}
	cli.combineCLI(t, "--output", cli.path("merged"))
	snapEqual(t, tui, cli)
}

// TESTMASTER: id=uicmb-7 tier=? parallel=yes
func Test_uicmb_7_retire_moves_inputs_as_cli_and_refreshes_the_table(t *testing.T) {
	tui, cli := combineHome(t), combineHome(t)
	a := tui.app(t)
	if len(a.Files()) != 2 {
		t.Fatalf("expected two loaded files, got %v", a.Files())
	}
	combinePreviewForTest(t, a)
	combineDecide(t, a, "nas", "k")
	combineDecide(t, a, "vps", "r")
	press(a, "R")
	assertText(t, a.Message(), "Retire on: ~/.ssh/config.d/legacy moves to ~/.ssh/retired/ after the write.")
	screen := scr(a)
	assertText(t, screen, "retire: on; moves ~/.ssh/config.d/legacy")
	if strings.Contains(screen, "Warning: Include") {
		t.Fatal("a retiring input should have no Include warning")
	}
	press(a, "enter")
	assertText(t, a.Message(), "retired to")
	if !tui.exists(".ssh/retired/legacy") || tui.exists(".ssh/config.d/legacy") {
		t.Fatal("legacy file did not move to the retirement directory")
	}
	cli.combineCLI(t, "--retire")
	snapEqual(t, tui, cli)
	if len(a.Files()) != 1 {
		t.Fatalf("expected one file after retiring legacy, got %v", a.Files())
	}
	assertText(t, scr(a), "printer")
}

// TESTMASTER: id=uicmb-8 tier=? parallel=yes
func Test_uicmb_8_stale_input_refused_and_preview_recomputed(t *testing.T) {
	h := combineHome(t)
	a := h.app(t)
	combinePreviewForTest(t, a)
	combineDecide(t, a, "nas", "k")
	combineDecide(t, a, "vps", "r")
	h.write(t, ".ssh/config.d/legacy", combineLegacy+"\nHost scanner\n    HostName 192.168.1.30\n")
	before := h.snapshot(t)
	press(a, "enter")
	assertText(t, a.Message(), "Error: ", "changed since the preview; the preview is read again.")
	assertView(t, a, "combine preview")
	if h.snapshot(t) != before {
		t.Fatal("stale preview changed the fixture")
	}
	assertText(t, scr(a), "HostName 192.168.1.30")
	press(a, "enter")
	assertView(t, a, "")
	assertText(t, h.read(t, ".ssh/config"), "Host scanner")
}

// TESTMASTER: id=uicmb-9 tier=? parallel=yes
func Test_uicmb_9_refused_while_the_editor_holds_unsaved_text(t *testing.T) {
	h := combineHome(t)
	before := h.snapshot(t)
	a := h.app(t)
	press(a, "o")
	typ(a, "x")
	press(a, "esc")
	for _, key := range []string{"M", "X"} {
		press(a, key)
		assertView(t, a, "")
		assertText(t, a.Message(), "Error: Save or discard the editor's changes first.")
	}
	if h.snapshot(t) != before {
		t.Fatal("opening Combine or Cleanup changed the fixture")
	}
}

// TESTMASTER: id=combine_needs_two_files tier=? parallel=yes
func Test_combine_needs_two_files(t *testing.T) {
	a := combineHome(t).app(t)
	press(a, "M")
	press(a, "enter")
	assertText(t, a.Message(), "Error: Pick a base and at least one more file. Space picks the highlighted file.")
	assertView(t, a, "combine files")
}

// TESTMASTER: id=combine_b_makes_the_highlighted_file_the_base tier=? parallel=yes
func Test_combine_b_makes_the_highlighted_file_the_base(t *testing.T) {
	a := combineHome(t).app(t)
	press(a, "M")
	press(a, "down")
	press(a, "b")
	assertText(t, scr(a), "input 1   ~/.ssh/config ", "base      ~/.ssh/config.d/legacy")
}

// TESTMASTER: id=combine_help_overlay_lists_its_keys tier=? parallel=yes
func Test_combine_help_overlay_lists_its_keys(t *testing.T) {
	a := combineHome(t).app(t)
	press(a, "M")
	press(a, "?")
	assertText(t, scr(a), "keep earlier / replace with later")
	press(a, "esc")
	assertView(t, a, "combine files")
}

// A typed path takes the home directory for ~/, and for ~\ on Windows.
func Test_combine_expands_home_in_a_typed_path(t *testing.T) {
	home := t.TempDir()
	want := filepath.Join(home, ".ssh", "old", "extra")
	typed := []string{"~/.ssh/old/extra"}
	if runtime.GOOS == "windows" {
		typed = append(typed, `~\.ssh\old\extra`)
	}
	for _, text := range typed {
		eq(t, expandHome(text, home), want)
	}
}

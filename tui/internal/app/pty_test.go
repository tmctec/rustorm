package app

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/testhome"
)

func realPTY(t *testing.T, bin, config, home, mode, noColor string) string {
	t.Helper()
	expect, err := exec.LookPath("expect")
	if err != nil {
		t.Skip("expect is required for a real PTY")
	}
	cmd := exec.Command(expect, "-f", filepath.Join("testdata", "pty_accept.exp"), bin, config, mode)
	cmd.Env = append(append(os.Environ(), testhome.Env(home)...), "TERM=xterm-256color", "LANG=en_US.UTF-8",
		"LC_ALL=", "LC_CTYPE=", "NO_COLOR="+noColor, "RUSTORM_CONFIG=", "RUSTORM_BIN="+rustormBin(t), "USER=tester")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("terminal %s failed: %v\n%s", mode, err, ansiRe.ReplaceAllString(string(out), ""))
	}
	assertText(t, string(out), "RESULT exit=0 terminal_restored=1")
	return string(out)
}

// TESTMASTER: id=ui-1,tft-9 tier=? parallel=yes
func Test_ui_1_pty_quit_exits_zero_and_restores_terminal(t *testing.T) {
	text := threeHosts(t)
	f := newFixture(t, text)
	raw := realPTY(t, filesBuildTUI(t), f.Path, f.Dir, "quit", "")
	assertText(t, raw, "\x1b[?1049h", "\x1b[?1049l")
	if f.read(t) != text {
		t.Fatal("q changed the fixture")
	}
}

// TESTMASTER: id=uicmb-3,uicmb-7,uicln-3 tier=? parallel=no
func Test_ui_flows_pty_combine_and_cleanup_match_cli(t *testing.T) {
	open, closed := localProbePorts(t)
	fixture := func() *Home {
		return newHome(t, map[string]string{
			".ssh/config":           combineRoot + fmt.Sprintf("\nHost lab\n    HostName 127.0.0.1\n    Port %d\n    User labuser\n\nHost lab\n    HostName 127.0.0.1\n", open),
			".ssh/config.d/legacy":  combineLegacy,
			".ssh/config.d/box":     fmt.Sprintf("Host box\n    HostName 127.0.0.1\n    Port %d\n", closed),
			".ssh/config.d/box.bak": fmt.Sprintf("Host box\n    HostName 127.0.0.1\n    Port %d\n    User tester\n", open),
		})
	}
	tui, cli := fixture(), fixture()
	realPTY(t, filesBuildTUI(t), tui.path(".ssh/config"), tui.dir, "flows", "")
	// The script keeps the first conflict, vps, and replaces the second, nas.
	cli.runCLI(t, "combine", cli.path(".ssh/config"), cli.path(".ssh/config.d/legacy"),
		"--keep", "vps", "--replace", "nas", "--no-probe", "--retire")
	cli.runCLI(t, "cleanup", "--apply", "--timeout", "2")
	snapEqual(t, tui, cli)
	if !tui.exists(".ssh/retired/legacy") {
		t.Fatal("the terminal flow did not retire legacy")
	}
}

// TESTMASTER: id=tft-7 tier=? parallel=yes
func Test_tft_7_opens_views_through_the_terminal(t *testing.T) {
	h := combineHome(t)
	before := h.snapshot(t)
	realPTY(t, filesBuildTUI(t), h.path(".ssh/config"), h.dir, "views", "")
	if h.snapshot(t) != before {
		t.Fatal("opening views changed the fixture")
	}
}

// TESTMASTER: id=tft-11 tier=? parallel=yes
func Test_tft_11_no_color_omits_sgr_colors_in_the_terminal(t *testing.T) {
	f := newFixture(t, threeHosts(t))
	bin := filesBuildTUI(t)
	colored := realPTY(t, bin, f.Path, f.Dir, "quit", "")
	plain := realPTY(t, bin, f.Path, f.Dir, "quit", "1")
	colorSGR := regexp.MustCompile(`\x1b\[(?:[0-9]+;)*(3[0-8]|4[0-8]|9[0-7]|10[0-7])(?:;[0-9]+)*m`)
	if !colorSGR.MatchString(colored) || colorSGR.MatchString(plain) {
		t.Fatalf("expected color only without NO_COLOR; got %q with color and %q without", colorSGR.FindString(colored), colorSGR.FindString(plain))
	}
}

// TESTMASTER: id=tft-12 tier=? parallel=yes
func Test_tft_12_resize_keeps_selected_host(t *testing.T) {
	h := combineHome(t)
	a := h.app(t)
	selectHost(t, a, "printer")
	for _, size := range [][2]int{{92, 24}, {150, 60}} {
		a.SetSize(size[0], size[1])
		got := a.Draw()
		if got.Area().W != size[0] || got.Area().H != size[1] || a.Selected() != "printer" {
			t.Fatalf("after resize to %v, area=%v selected=%q", size, got.Area(), a.Selected())
		}
		assertText(t, got.String(), "Hosts", "printer")
		for _, line := range got.Lines() {
			if len([]rune(strings.TrimRight(line, " "))) > size[0] {
				t.Fatalf("row wider than the resized terminal: %q", line)
			}
		}
	}
}

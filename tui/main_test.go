package main

import (
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	tea "charm.land/bubbletea/v2"

	"github.com/tmctec/rustorm/tui/internal/app"
	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/testhome"
)

// TestMain runs the package on a temp home.
func TestMain(m *testing.M) { os.Exit(testhome.Run(m)) }

// rustormBin is the rustorm the tests drive.
func rustormBin(t *testing.T) string {
	t.Helper()
	return testhome.Rustorm(t)
}

// buildTUI builds rustorm-tui into dir.
func buildTUI(t *testing.T, dir string, flags ...string) string {
	t.Helper()
	bin := filepath.Join(dir, "rustorm-tui")
	if runtime.GOOS == "windows" {
		bin += ".exe"
	}
	out, err := exec.Command("go", append(append([]string{"build"}, flags...), "-o", bin, ".")...).CombinedOutput()
	if err != nil {
		t.Fatalf("go build: %v\n%s", err, out)
	}
	return bin
}

// launch runs bin on a one-host config with an empty script and returns
// its exit status and stderr.
func launch(t *testing.T, bin string, env ...string) (int, string) {
	t.Helper()
	home := t.TempDir()
	config := filepath.Join(home, "config")
	if err := os.WriteFile(config, []byte("Host vps\n    HostName vps.example.com\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(bin, "--config", config, "--script", "-")
	cmd.Env = append(append(testhome.Env(home), "USER=tester"), env...)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	err := cmd.Run()
	if _, exited := err.(*exec.ExitError); err != nil && !exited {
		t.Fatal(err)
	}
	return cmd.ProcessState.ExitCode(), stderr.String()
}

// standInSource is the stand-in rustorm for Windows. Its arguments are the
// log, the stand-in's name and the real rustorm.
const standInSource = `package main

import (
	"os"
	"os/exec"
)

func main() {
	if err := os.WriteFile(%q, []byte(%q), 0o600); err != nil {
		panic(err)
	}
	cmd := exec.Command(%q, os.Args[1:]...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	cmd.Run()
	os.Exit(cmd.ProcessState.ExitCode())
}
`

// TESTMASTER: id=tft-4 tier=? parallel=yes
//
// rustorm-tui runs the rustorm beside it, then $RUSTORM_BIN, then the one
// on PATH. Each stand-in records its name before it runs the real one.
func Test_tft_4_finds_rustorm_beside_then_env_then_path(t *testing.T) {
	real := rustormBin(t)
	log := filepath.Join(t.TempDir(), "used")
	standIn := func(dir, name string) string {
		p := filepath.Join(dir, "rustorm")
		if runtime.GOOS == "windows" {
			p += ".exe"
			testhome.BuildProgram(t, p, fmt.Sprintf(standInSource, log, name, real))
			return p
		}
		text := "#!/bin/sh\necho " + name + " > '" + log + "'\nexec '" + real + "' \"$@\"\n"
		if err := os.WriteFile(p, []byte(text), 0o755); err != nil {
			t.Fatal(err)
		}
		return p
	}
	beside, env, path := t.TempDir(), t.TempDir(), t.TempDir()
	bin := buildTUI(t, beside)
	besideBin := standIn(beside, "beside")
	envVar := "RUSTORM_BIN=" + standIn(env, "env")
	standIn(path, "path")
	pathVar := "PATH=" + path
	if runtime.GOOS != "windows" {
		pathVar += ":/usr/bin:/bin"
	}

	expect := func(want string, vars ...string) {
		t.Helper()
		os.Remove(log)
		code, stderr := launch(t, bin, vars...)
		used, _ := os.ReadFile(log)
		if got := strings.TrimSpace(string(used)); code != 0 || got != want {
			t.Fatalf("ran %q, want %q (exit %d, stderr %q)", got, want, code, stderr)
		}
	}
	expect("beside", envVar, pathVar)
	if err := os.Remove(besideBin); err != nil {
		t.Fatal(err)
	}
	expect("env", envVar, pathVar)
	expect("path", pathVar)

	os.Remove(log)
	code, stderr := launch(t, bin, "PATH="+t.TempDir())
	want := "error: cannot find rustorm beside rustorm-tui, in RUSTORM_BIN or on PATH. Install rustorm next to rustorm-tui, or set RUSTORM_BIN=/path/to/rustorm.\n"
	if code == 0 || stderr != want {
		t.Fatalf("missing rustorm: exit %d, stderr %q", code, stderr)
	}
}

// TESTMASTER: id=tft-5 tier=? parallel=yes
//
// A rustorm-tui of another version than rustorm stops at the handshake
// with one line.
func Test_tft_5_version_mismatch_is_one_line_and_a_nonzero_exit(t *testing.T) {
	bin := buildTUI(t, t.TempDir(), "-ldflags", "-X main.version=9.9.9")
	code, stderr := launch(t, bin, "RUSTORM_BIN="+rustormBin(t))
	if code == 0 || strings.Count(stderr, "\n") != 1 ||
		!strings.HasPrefix(stderr, "error: rustorm ") || !strings.Contains(stderr, "9.9.9") {
		t.Fatalf("exit %d, stderr %q", code, stderr)
	}
}

// TESTMASTER: id=tft-13 tier=? parallel=yes
//
// Tab, q, s and ? are global keys of tuiframework. In rustorm-tui they do
// what docs/tui.md says, and type text in a form.
func Test_tft_13_rustorm_keys_win_over_the_framework(t *testing.T) {
	home := t.TempDir()
	config := filepath.Join(home, "config")
	if err := os.WriteFile(config, []byte("Host vps\n    HostName vps.example.com\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	client, err := rpc.Start(rpc.Options{Bin: rustormBin(t), Config: config, Env: append(testhome.Env(home), "USER=tester")})
	if err != nil {
		t.Fatal(err)
	}
	defer func() { client.Close(); client.Wait() }()
	theme := app.PlainTheme()
	tui, err := app.New(app.NewCore(client), config, app.Options{Theme: theme, Home: home})
	if err != nil {
		t.Fatal(err)
	}
	p := &program{tab: newTabApp(tui, theme), tui: tui}
	p.Update(tea.WindowSizeMsg{Width: 120, Height: 40})
	press := func(k tea.Key) tea.Cmd {
		_, cmd := p.Update(tea.KeyPressMsg(k))
		return cmd
	}
	char := func(r rune) tea.Key { return tea.Key{Code: r, Text: string(r)} }

	press(tea.Key{Code: tea.KeyTab})
	if tui.Focus() != app.FocusEditor {
		t.Fatalf("Tab moved the focus to %s, want the editor", tui.Focus())
	}
	press(tea.Key{Code: tea.KeyTab})
	before := tui.Screen()
	press(char('s'))
	if tui.Screen() != before {
		t.Fatalf("s is unbound in the table, yet the screen changed:\n%s", tui.Screen())
	}
	press(char('?'))
	if !strings.Contains(tui.Screen(), "toggle this help") {
		t.Fatalf("? did not open rustorm's keys:\n%s", tui.Screen())
	}
	press(tea.Key{Code: tea.KeyEscape})
	press(char('a'))
	for _, r := range "qs?" {
		press(char(r))
	}
	if tui.ShouldQuit() || !strings.Contains(tui.Screen(), "Name: qs?") {
		t.Fatalf("a form does not take q, s and ? as text:\n%s", tui.Screen())
	}
	press(tea.Key{Code: tea.KeyEscape})
	if cmd := press(char('q')); cmd == nil || !tui.ShouldQuit() {
		t.Fatal("q in the table does not quit")
	}
}

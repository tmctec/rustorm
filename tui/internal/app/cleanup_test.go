package app

import (
	"fmt"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/tmctec/rustorm/tui/internal/testhome"
)

func cleanupHome(t testing.TB, open, closed int) *Home {
	return newHome(t, map[string]string{
		".ssh/config":           fmt.Sprintf("Include ~/.ssh/config.d/*\n\nHost nas\n    HostName 127.0.0.1\n    Port %d\n\nHost web\n    HostName 127.0.0.1\n    Port %d\n    User deploy\n\nHost web-prod\n    HostName 127.0.0.1\n    Port %d\n    User deploy\n\nHost nas\n    HostName 127.0.0.1\n    Port %d\n", open, open, open, open),
		".ssh/config.d/vps":     fmt.Sprintf("Host vps\n    HostName 127.0.0.1\n    Port %d\n    User admin\n", closed),
		".ssh/config.d/vps.bak": fmt.Sprintf("Host vps\n    HostName 127.0.0.1\n    Port %d\n    User tester\n", open),
	})
}

func localProbePorts(t testing.TB) (open, closed int) {
	t.Helper()
	listen := func() net.Listener {
		l, err := net.Listen("tcp4", "127.0.0.1:0")
		if err != nil {
			t.Fatal(err)
		}
		return l
	}
	live, unused := listen(), listen()
	t.Cleanup(func() { live.Close() })
	go func() {
		for {
			conn, err := live.Accept()
			if err != nil {
				return
			}
			conn.Close()
		}
	}()
	closed = unused.Addr().(*net.TCPAddr).Port
	unused.Close()
	return live.Addr().(*net.TCPAddr).Port, closed
}

func cleanupSelect(t testing.TB, a *App, prefix string) {
	t.Helper()
	press(a, "g")
	for range 10 {
		if strings.HasPrefix(a.CleanupSelected(), prefix) {
			return
		}
		press(a, "down")
	}
	t.Fatalf("could not select %q:\n%s", prefix, scr(a))
}

func waitCleanup(t testing.TB, a *App) {
	t.Helper()
	if !a.WaitProbes(8 * time.Second) {
		t.Fatalf("cleanup probe timed out:\n%s", scr(a))
	}
}

func cleanupBody(a *App) string {
	var body []string
	for _, line := range draw(a).Lines()[1:] {
		line = strings.TrimRight(line, " ")
		if !strings.HasPrefix(line, "║") || !strings.HasSuffix(line, "║") {
			break
		}
		content := []rune(strings.TrimSuffix(strings.TrimPrefix(line, "║"), "║"))
		if len(content) >= 2 {
			body = append(body, strings.TrimRight(string(content[2:]), " "))
		}
	}
	return strings.TrimRight(strings.Join(body, "\n"), "\n")
}

// TESTMASTER: id=uicln-1 tier=? parallel=yes
func Test_uicln_1_lists_the_same_findings_as_cleanup_no_probe(t *testing.T) {
	h := cleanupHome(t, 19212, 19213)
	a := h.app(t)
	press(a, "X")
	assertView(t, a, "cleanup")
	want := strings.TrimSpace(h.runCLI(t, "cleanup", "--no-probe"))
	assertText(t, want, "same name: vps", "dead: nas", "same target: web, web-prod")
	if got := cleanupBody(a); got != want {
		t.Fatalf("Cleanup differs from CLI:\nTUI:\n%s\nCLI:\n%s", got, want)
	}
	assertText(t, scr(a), "Cleanup  3 findings in 6 hosts.", "> same name: vps")
}

// gateSource is gateSSH's script as a Go program, for Windows.
const gateSource = `package main

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"
)

func main() {
	config, err := os.ReadFile(os.Args[2])
	if err != nil {
		panic(err)
	}
	host, admin := "", false
	for _, line := range strings.Split(string(config), "\n") {
		f := strings.Fields(line)
		if len(f) < 2 {
			continue
		}
		if host == "" && strings.EqualFold(f[0], "host") && f[1] != "*" {
			host = f[1]
		}
		admin = admin || strings.EqualFold(f[0], "user") && strings.EqualFold(f[1], "admin")
	}
	open := func(name string) bool {
		_, err := os.Stat(filepath.Join(os.Getenv("RUSTORM_TEST_GATES"), name))
		return err == nil
	}
	for !open(host) && !open("all") {
		time.Sleep(25 * time.Millisecond)
	}
	if host == "vps" && admin {
		fmt.Fprintln(os.Stderr, "Connection refused")
		os.Exit(255)
	}
}
`

// The local TCP fixtures exercise real probes. For deterministically staggered
// responses, this executable replaces ssh at the process boundary.
func gateSSH(t *testing.T) func(string) {
	t.Helper()
	gates := t.TempDir()
	path := filepath.Join(gates, "ssh")
	text := `#!/bin/sh
config=$2
host=$(awk 'tolower($1)=="host" && $2!="*" { print $2; exit }' "$config")
while [ ! -f "$RUSTORM_TEST_GATES/$host" ] && [ ! -f "$RUSTORM_TEST_GATES/all" ]; do
    sleep .025
done
if [ "$host" = vps ] && grep -qi 'User admin' "$config"; then
    printf 'Connection refused\n' >&2
    exit 255
fi
`
	if runtime.GOOS == "windows" {
		path += ".exe"
		testhome.BuildProgram(t, path, gateSource)
	} else if err := os.WriteFile(path, []byte(text), 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("RUSTORM_SSH", path)
	t.Setenv("RUSTORM_TEST_GATES", gates)
	release := func(name string) {
		if err := os.WriteFile(filepath.Join(gates, name), nil, 0o600); err != nil {
			t.Error(err)
		}
	}
	t.Cleanup(func() { release("all") })
	return release
}

// TESTMASTER: id=uicln-2 tier=? parallel=no
func Test_uicln_2_probes_off_the_ui_thread_and_statuses_land_one_by_one(t *testing.T) {
	release := gateSSH(t)
	a := cleanupHome(t, 19212, 19213).app(t)
	defer release("all")
	press(a, "X")
	press(a, "P")
	assertText(t, a.Message(), "Probing 6 definitions.")
	assertText(t, scr(a), "probing 0/6")
	press(a, "down")
	if got := a.CleanupSelected(); got != "dead: nas" {
		t.Fatalf("selection during probe = %q, want dead: nas", got)
	}
	release("web")
	deadline := time.Now().Add(3 * time.Second)
	for a.probe != nil && a.probe.done == 0 && time.Now().Before(deadline) {
		a.Tick()
		time.Sleep(5 * time.Millisecond)
	}
	assertText(t, scr(a), "probing 1/6")
	body := cleanupBody(a)
	found := false
	for _, line := range strings.Split(body, "\n") {
		if strings.HasPrefix(line, "  web ") && strings.HasSuffix(line, "works") {
			found = true
		}
	}
	if !found {
		t.Fatalf("web probe did not appear in the frame:\n%s", body)
	}
	assertText(t, body, "web-prod", "not probed", "recommendation: probe to decide.")
	release("all")
	waitCleanup(t, a)
	assertText(t, a.Message(), "Probed 6 definitions.")
	body = cleanupBody(a)
	// A login decides the pair by the plan's rule (D40).
	assertText(t, body, "only this one logs in: keeps ~/.ssh/config.d/vps.bak")
	if strings.Contains(body, "not probed") {
		t.Fatal("a completed probe left an unprobed definition")
	}
}

// TESTMASTER: id=uicln-3 tier=? parallel=yes
func Test_uicln_3_apply_matches_cli_apply(t *testing.T) {
	open, closed := localProbePorts(t)
	tui, cli := cleanupHome(t, open, closed), cleanupHome(t, open, closed)
	a := tui.app(t)
	press(a, "X")
	press(a, "p")
	waitCleanup(t, a)
	press(a, "A")
	assertText(t, a.Message(), "vps:", "only the copy works", "nas: dropped the dead block", "2 findings remain.")
	cli.runCLI(t, "cleanup", "--apply", "--timeout", "2")
	snapEqual(t, tui, cli)
	// Six definitions less the copy moved and the dead block dropped.
	left := strings.Split(strings.TrimSpace(cli.runCLI(t, "cleanup", "--no-probe")), "\n")
	assertText(t, left[len(left)-1], "2 findings in 4 hosts.")
	assertText(t, scr(a), "Cleanup  "+left[len(left)-1])
}

// TESTMASTER: id=uicln-3 tier=? parallel=yes
func Test_uicln_3_apply_one_then_the_other_matches_cli_apply(t *testing.T) {
	open, closed := localProbePorts(t)
	tui, cli := cleanupHome(t, open, closed), cleanupHome(t, open, closed)
	a := tui.app(t)
	press(a, "X")
	press(a, "p")
	waitCleanup(t, a)
	cleanupSelect(t, a, "dead: nas")
	press(a, "a")
	assertText(t, a.Message(), "nas: dropped the dead block", "2 findings remain.")
	cleanupSelect(t, a, "same name: vps")
	assertText(t, cleanupBody(a), "only the copy works")
	press(a, "a")
	assertText(t, a.Message(), "2 findings remain.")
	cli.runCLI(t, "cleanup", "--apply", "--timeout", "2")
	snapEqual(t, tui, cli)
}

// TESTMASTER: id=uicln-4 tier=? parallel=yes
func Test_uicln_4_fold_matches_cli_fold(t *testing.T) {
	tui, cli := cleanupHome(t, 19212, 19213), cleanupHome(t, 19212, 19213)
	a := tui.app(t)
	press(a, "X")
	cleanupSelect(t, a, "same target")
	press(a, "f")
	assertText(t, a.Message(), "web-prod folded into web in ~/.ssh/config. 2 findings remain.")
	cli.runCLI(t, "cleanup", "--fold", "web-prod")
	snapEqual(t, tui, cli)
	cleanupSelect(t, a, "dead")
	press(a, "f")
	assertText(t, a.Message(), "Error: f folds a same-target finding; nas is dead.")
}

// TESTMASTER: id=uicln-5,tft-10 tier=? parallel=no
func Test_uicln_5_esc_abandons_probes_and_writes_nothing(t *testing.T) {
	release := gateSSH(t)
	h := cleanupHome(t, 19212, 19213)
	before := h.snapshot(t)
	a := h.app(t)
	defer release("all")
	press(a, "X")
	press(a, "P")
	if !a.IsProbing() {
		t.Fatal("Cleanup did not start a probe")
	}
	press(a, "down")
	if got := a.CleanupSelected(); got != "dead: nas" {
		t.Fatalf("selection during probe = %q, want dead: nas", got)
	}
	press(a, "A")
	assertText(t, a.Message(), "Error: Probes are running. Wait for them, or press Esc to abandon them.")
	press(a, "esc")
	assertView(t, a, "")
	assertText(t, a.Message(), "Probes abandoned; nothing written.")
	if a.IsProbing() {
		t.Fatal("Esc left a probe attached to the view")
	}
	release("all")
	if a.Tick() || h.snapshot(t) != before {
		t.Fatal("abandoned probe changed the view or fixture")
	}
	press(a, "X")
	assertText(t, cleanupBody(a), "not probed")
}

// TESTMASTER: id=uicln-6 tier=? parallel=yes
func Test_uicln_6_no_duplicates_shows_none_and_applies_nothing(t *testing.T) {
	f := newFixture(t, threeHosts(t))
	a := f.app(t)
	press(a, "X")
	assertText(t, scr(a), "no duplicates in 3 hosts.", "?:help  Esc:close")
	if strings.Contains(scr(a), "a:apply") {
		t.Fatal("empty Cleanup offers writes")
	}
	for _, key := range []string{"a", "A", "f"} {
		press(a, key)
		assertText(t, a.Message(), "Nothing to apply; no duplicates in 3 hosts.")
	}
	press(a, "p")
	_, backedUp := f.backup()
	if a.IsProbing() || f.read(t) != threeHosts(t) || backedUp {
		t.Fatal("empty Cleanup started a probe or wrote files")
	}
}

// TESTMASTER: id=cleanup_stale_block_refused_and_findings_read_again tier=? parallel=yes
func Test_cleanup_stale_block_refused_and_findings_read_again(t *testing.T) {
	open, closed := localProbePorts(t)
	h := cleanupHome(t, open, closed)
	a := h.app(t)
	press(a, "X")
	press(a, "p")
	waitCleanup(t, a)
	h.write(t, ".ssh/config.d/vps.bak", fmt.Sprintf("Host vps\n    HostName 127.0.0.1\n    Port %d\n    User other\n", open))
	before := h.snapshot(t)
	cleanupSelect(t, a, "same name: vps")
	press(a, "a")
	assertText(t, a.Message(), "Error: ", "changed since the report; the findings are read again.")
	if h.snapshot(t) != before {
		t.Fatal("applying a stale Cleanup report changed the fixture")
	}
}

// TESTMASTER: id=cleanup_without_recommendation_names_the_key tier=? parallel=yes
func Test_cleanup_without_recommendation_names_the_key(t *testing.T) {
	a := cleanupHome(t, 19212, 19213).app(t)
	press(a, "X")
	press(a, "a")
	assertText(t, a.Message(), "Error: vps: nothing to apply; probe to decide; press p.")
}

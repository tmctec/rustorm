package app

import (
	"strings"
	"testing"
	"time"
)

// Probing on open (docs/tui.md, Probing on open): Conflicts, Combine and
// Cleanup log in to the hosts whose values contradict, and to no other.

func autoApp(t testing.TB, h *Home) *App {
	return openAppOpts(t, h.path(".ssh/config"), h.dir, Options{Theme: FullTheme(), AutoProbe: true})
}

func waitProbes(t testing.TB, a *App) {
	t.Helper()
	if !a.WaitProbes(8 * time.Second) {
		t.Fatalf("the probes never ended:\n%s", scr(a))
	}
}

// openers opens each view on a home whose vps contradicts: admin is
// refused and tester logs in.
var openers = []struct {
	name string
	open func(a *App)
}{
	{"conflicts", func(a *App) { press(a, "C") }},
	{"combine preview", func(a *App) {
		press(a, "M")
		press(a, "t")
		typ(a, "~/a\n")
		press(a, "b")
		press(a, "t")
		typ(a, "~/b\n")
		press(a, "g")
		press(a, "space")
		press(a, "enter")
	}},
	{"cleanup", func(a *App) { press(a, "X") }},
}

func autoHome(t testing.TB) *Home {
	h := cleanupHome(t, 19212, 19213)
	h.write(t, "a", "Host vps\n    HostName 127.0.0.1\n    User admin\n\nHost same\n    HostName same\n")
	h.write(t, "b", "Host vps\n    HostName 127.0.0.1\n    User tester\n\nHost same\n    HostName same\n")
	return h
}

// TESTMASTER: id=auto-13 tier=? parallel=no
func Test_auto_13_views_probe_on_open_and_the_login_decides(t *testing.T) {
	release := gateSSH(t)
	release("vps") // only vps is answered: a probe of another host would hang
	for _, o := range openers {
		h := autoHome(t)
		before := h.snapshot(t)
		a := autoApp(t, h)
		o.open(a)
		assertView(t, a, o.name)
		if !a.IsProbing() {
			t.Fatalf("%s did not probe on open: %q", o.name, a.Message())
		}
		waitProbes(t, a)
		assertText(t, a.Message(), "Probed")
		assertText(t, scr(a), "only this one logs in", "need you.")
		if h.snapshot(t) != before {
			t.Fatalf("%s wrote while probing", o.name)
		}
	}
}

// TESTMASTER: id=auto-13 tier=? parallel=no
func Test_auto_13_s_stops_and_t_switches_probing_on_open(t *testing.T) {
	gateSSH(t)
	for _, o := range openers {
		h := autoHome(t)
		a := autoApp(t, h)
		o.open(a)
		assertText(t, scr(a), "S:stop")
		start := time.Now()
		press(a, "S")
		if a.IsProbing() {
			t.Fatalf("%s: S left the probe running", o.name)
		}
		assertText(t, a.Message(), "Probes stopped; nothing written.")
		// The held logins last up to their 5 s bound; the view does not
		// wait for them. A new read goes through the same server.
		press(a, "T")
		if !a.IsProbing() {
			t.Fatalf("%s: T did not probe", o.name)
		}
		press(a, "S")
		press(a, "esc")
		press(a, "esc")
		assertView(t, a, "")
		o.open(a)
		assertView(t, a, o.name)
		if a.IsProbing() {
			t.Fatalf("%s: probing on open survived S", o.name)
		}
		if took := time.Since(start); took > 3*time.Second {
			t.Fatalf("%s: the view waited %v for stopped probes", o.name, took)
		}
	}
}

// TESTMASTER: id=tft-10 tier=? parallel=no
func Test_tft_10_moving_works_and_decisions_wait_while_probing(t *testing.T) {
	gateSSH(t)
	h := rctHome(t, rctBak)
	before := h.snapshot(t)
	a := openAppOpts(t, h.path(".ssh/config"), h.dir, Options{Theme: FullTheme(), AutoProbe: true})
	press(a, "C")
	rctGoto(t, a, "printer")
	for _, key := range []string{"A", "a", "c", "l", "D", "R"} {
		press(a, key)
		assertText(t, a.Message(), "Probes are running.")
	}
	press(a, "enter")
	assertText(t, scr(a), "Duplicates  printer (orphan)")
	press(a, "esc")
	if !a.IsProbing() {
		t.Fatal("Esc from the pair ended the probes")
	}
	press(a, "esc")
	assertText(t, a.Message(), "Probes abandoned; nothing written.")
	if a.IsProbing() || h.snapshot(t) != before {
		t.Fatal("Esc left a probe or wrote")
	}
}

// TESTMASTER: id=auto-13 tier=? parallel=no
//
// The logins outlive the next decision and the next write: the decided
// host stays decided without another login.
func Test_auto_13_login_results_carry_over(t *testing.T) {
	release := gateSSH(t)
	release("vps")
	h := autoHome(t)
	h.write(t, "a", h.read(t, "a")+"\nHost odd\n    HostName odd\n    User one\n")
	h.write(t, "b", h.read(t, "b")+"\nHost odd\n    HostName odd\n    User two\n")
	release("odd")
	a := autoApp(t, h)
	openers[1].open(a)
	waitProbes(t, a)
	assertText(t, scr(a), "3 resolved automatically, 0 need you.")
	press(a, "R")
	if a.IsProbing() || !strings.Contains(scr(a), "only this one logs in") {
		t.Fatalf("turning retire on lost the logins:\n%s", scr(a))
	}
	press(a, "enter")
	assertView(t, a, "")

	h = autoHome(t)
	a = autoApp(t, h)
	press(a, "X")
	waitProbes(t, a)
	cleanupSelect(t, a, "dead")
	press(a, "a")
	assertText(t, cleanupBody(a), "only this one logs in")
}

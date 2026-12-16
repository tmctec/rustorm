package app

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/screen"
	"github.com/tmctec/rustorm/tui/internal/testhome"
)

// W and H are the frame the tests draw.
const (
	W = 150
	H = 60
)

// rustormBin is the rustorm the tests drive.
func rustormBin(t testing.TB) string {
	t.Helper()
	return testhome.Rustorm(t)
}

// TestMain runs the package on a temp home.
func TestMain(m *testing.M) { os.Exit(testhome.Run(m)) }

// testEnv is the child environment: USER=tester, and the home variables
// when home is set.
func testEnv(home string) []string {
	env := []string{"USER=tester", "NO_COLOR=", "RUSTORM_CONFIG="}
	if home != "" {
		env = append(env, testhome.Env(home)...)
	}
	return env
}

// cli runs the rustorm CLI on config, failing the test on an error.
func cli(t testing.TB, home, config string, args ...string) string {
	t.Helper()
	cmd := exec.Command(rustormBin(t), append([]string{"--config", config, "--no-backup", "-q"}, args...)...)
	cmd.Env = append(os.Environ(), testEnv(home)...)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("rustorm %v: %v\n%s", args, err, out)
	}
	return string(out)
}

// Fixture is a temp dir holding config with text.
type Fixture struct {
	Dir  string
	Path string
}

func newFixture(t testing.TB, text string) *Fixture {
	t.Helper()
	dir := t.TempDir()
	p := filepath.Join(dir, "config")
	if err := os.WriteFile(p, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
	return &Fixture{Dir: dir, Path: p}
}

func (f *Fixture) read(t testing.TB) string {
	t.Helper()
	b, err := os.ReadFile(f.Path)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func (f *Fixture) backup() (string, bool) {
	b, err := os.ReadFile(f.Path + "~")
	return string(b), err == nil
}

func (f *Fixture) app(t testing.TB) *App { return openApp(t, f.Path, "", FullTheme()) }

// openApp starts rustorm rpc on config with HOME home (the package's temp
// home when empty) and loads the TUI over it.
func openApp(t testing.TB, config, home string, theme Theme) *App {
	t.Helper()
	return openAppOpts(t, config, home, Options{Theme: theme})
}

func openAppOpts(t testing.TB, config, home string, opts Options) *App {
	t.Helper()
	c, err := rpc.Start(rpc.Options{Bin: rustormBin(t), Config: config, NoBackup: opts.NoBackup, Env: testEnv(home)})
	if err != nil {
		t.Fatalf("rpc: %v", err)
	}
	t.Cleanup(func() {
		c.Close()
		c.Wait()
	})
	if home != "" && opts.Home == "" {
		opts.Home = home
	}
	a, err := New(NewCore(c), config, opts)
	if err != nil {
		t.Fatalf("load: %v", err)
	}
	a.SetSize(W, H)
	return a
}

func press(a *App, k string) { a.Press(k) }

func typ(a *App, s string) { a.Type(s) }

func backspace(a *App, n int) {
	for i := 0; i < n; i++ {
		a.Press("backspace")
	}
}

func draw(a *App) *screen.Buffer { return drawSized(a, W, H) }

func drawSized(a *App, w, h int) *screen.Buffer {
	b := screen.New(w, h)
	a.Render(b)
	return b
}

func scr(a *App) string { return draw(a).String() }

// tableLines is the lines above the editor pane (sections, table).
func tableLines(b *screen.Buffer) []string {
	all := b.Lines()
	for i, l := range all {
		if strings.Contains(l, "Editor ") {
			return all[:i]
		}
	}
	return all
}

// drawnOrder is the host names in the order the table draws them.
func drawnOrder(a *App, names []string) []string {
	var out []string
	want := map[string]bool{}
	for _, n := range names {
		want[n] = true
	}
	for _, l := range tableLines(draw(a)) {
		toks := strings.FieldsFunc(l, func(r rune) bool { return r == ' ' || r == '│' || r == '║' || r == '\t' })
		for _, tk := range toks {
			if want[tk] {
				out = append(out, tk)
				break
			}
		}
	}
	return out
}

// selectHost moves the table selection to name.
func selectHost(t testing.TB, a *App, name string) {
	t.Helper()
	press(a, "g")
	for i := 0; i < 50; i++ {
		if a.Selected() == name {
			return
		}
		press(a, "j")
	}
	t.Fatalf("%s not in table", name)
}

// threeHosts is the 3-host sectioned fixture: Host *, a comment, sections
// bob and other.
func threeHosts(t testing.TB) string {
	t.Helper()
	f := newFixture(t, "# my ssh config\nHost *\n    ServerAliveInterval 60\n\n# the web box\nHost web\n    HostName web.example.com\n    User deploy\n    ProxyCommand ssh -W %h:%p bastion\n\nHost db\n    HostName db.internal\n    User postgres\n    ProxyJump bastion\n")
	cli(t, "", f.Path, "add", "vps", "root@vps.example.com:2222", "-i", "~/.ssh/vps.pem", "-s", "bob")
	return f.read(t)
}

// six is every host of sixHosts.
var six = []string{"gnu", "ant", "fox", "bee", "cat", "dog", "eel"}

// sixHosts is seven hosts: gnu in the preamble (no section), the rest in
// sections alpha, bob and other, with users, ports, proxies and jumps
// partly missing.
func sixHosts(t testing.TB) string {
	t.Helper()
	f := newFixture(t, "Host *\n    ServerAliveInterval 60\n\nHost dog\n    HostName dog.example.com\n    ProxyJump alpha-jump\n\nHost eel\n    HostName eel.example.com\n    User admin\n    Port 2222\n")
	add := func(name, uri, section string, opts ...string) {
		args := []string{"add", name, uri, "-s", section}
		for _, o := range opts {
			args = append(args, "-o", o)
		}
		cli(t, "", f.Path, args...)
	}
	add("ant", "deploy@ant.example.com:2201", "alpha", "ProxyCommand=ssh -W %h:%p gw1")
	add("fox", "zed@fox.example.com", "alpha", "ProxyCommand=corkscrew", "ProxyJump=bastion1")
	add("bee", "deploy@bee.example.com:22", "bob", "ProxyJump=bastion2")
	add("cat", "root@cat.example.com", "bob", "ProxyCommand=nc gw2")
	cli(t, "", f.Path, "unset", "fox", "Port")
	cli(t, "", f.Path, "unset", "cat", "Port")
	text := f.read(t)
	at := strings.Index(text, "#---")
	return text[:at] + "Host gnu\n    HostName gnu.example.com\n    User carol\n\n" + text[at:]
}

func eq[T comparable](t testing.TB, got, want T) {
	t.Helper()
	if got != want {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func eqs(t testing.TB, got, want []string) {
	t.Helper()
	if strings.Join(got, "\x00") != strings.Join(want, "\x00") || len(got) != len(want) {
		t.Fatalf("got %q, want %q", got, want)
	}
}

func contains(t testing.TB, s, sub string) {
	t.Helper()
	if !strings.Contains(s, sub) {
		t.Fatalf("missing %q in:\n%s", sub, s)
	}
}

func notContains(t testing.TB, s, sub string) {
	t.Helper()
	if strings.Contains(s, sub) {
		t.Fatalf("unexpected %q in:\n%s", sub, s)
	}
}

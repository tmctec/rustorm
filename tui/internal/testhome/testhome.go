// Package testhome keeps tests off the real home directory.
package testhome

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"
)

// Env is the variables that make home the home and configuration directory
// of a rustorm process: HOME and XDG_CONFIG_HOME on Unix, USERPROFILE and
// APPDATA on Windows.
func Env(home string) []string {
	return []string{
		"HOME=" + home,
		"USERPROFILE=" + home,
		"APPDATA=" + filepath.Join(home, "AppData"),
		"XDG_CONFIG_HOME=" + filepath.Join(home, ".config"),
	}
}

// Run runs a package's tests with an empty temp home, which every child
// process that names no home of its own inherits. The Go caches stay where
// they are, for the tests that run go build.
func Run(m *testing.M) int {
	fail := func(err error) int {
		fmt.Fprintln(os.Stderr, "testhome:", err)
		return 1
	}
	keys := []string{"GOPATH", "GOMODCACHE", "GOCACHE"}
	out, err := exec.Command("go", append([]string{"env"}, keys...)...).Output()
	if err != nil {
		return fail(err)
	}
	values := strings.Split(strings.TrimSpace(strings.ReplaceAll(string(out), "\r\n", "\n")), "\n")
	if len(values) != len(keys) {
		return fail(fmt.Errorf("go env answered %q", out))
	}
	home, err := os.MkdirTemp("", "rustorm-tui-home")
	if err != nil {
		return fail(err)
	}
	defer os.RemoveAll(home)
	defer func() { os.RemoveAll(binDir) }()
	vars := Env(home)
	for i, k := range keys {
		vars = append(vars, k+"="+values[i])
	}
	for _, v := range vars {
		k, val, _ := strings.Cut(v, "=")
		if err := os.Setenv(k, val); err != nil {
			return fail(err)
		}
	}
	return m.Run()
}

// BuildProgram compiles the Go source of a main package to path: a
// stand-in for the OSes that run no POSIX script.
func BuildProgram(t testing.TB, path, source string) {
	t.Helper()
	src := filepath.Join(t.TempDir(), "main.go")
	if err := os.WriteFile(src, []byte(source), 0o600); err != nil {
		t.Fatal(err)
	}
	if out, err := exec.Command("go", "build", "-o", path, src).CombinedOutput(); err != nil {
		t.Fatalf("go build: %v\n%s", err, out)
	}
}

var (
	binOnce sync.Once
	binDir  string
	binPath string
	binErr  error
)

// Rustorm is the rustorm the tests drive: $RUSTORM_BIN, else a copy of the
// workspace's target/debug/rustorm. Every cargo build replaces that file,
// so for a moment nothing is there. The copy stays put while cargo runs
// beside the tests. Run removes it.
func Rustorm(t testing.TB) string {
	t.Helper()
	if b := os.Getenv("RUSTORM_BIN"); b != "" {
		abs, err := filepath.Abs(b)
		if err != nil {
			t.Fatal(err)
		}
		return abs
	}
	binOnce.Do(func() { binPath, binErr = copyRustorm() })
	if binErr != nil {
		t.Fatalf("no rustorm: %v; run cargo build -p rustorm or set RUSTORM_BIN", binErr)
	}
	return binPath
}

func copyRustorm() (string, error) {
	name := "rustorm"
	if runtime.GOOS == "windows" {
		name += ".exe"
	}
	_, here, _, _ := runtime.Caller(0)
	src := filepath.Join(filepath.Dir(here), "..", "..", "..", "target", "debug", name)
	data, err := os.ReadFile(src)
	for end := time.Now().Add(2 * time.Second); err != nil && time.Now().Before(end); {
		time.Sleep(20 * time.Millisecond)
		data, err = os.ReadFile(src)
	}
	if err != nil {
		return "", err
	}
	if binDir, err = os.MkdirTemp("", "rustorm-tui-bin"); err != nil {
		return "", err
	}
	path := filepath.Join(binDir, name)
	return path, os.WriteFile(path, data, 0o755)
}

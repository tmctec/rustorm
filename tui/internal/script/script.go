// Package script is rustorm-tui's headless --script mode: key events read
// from a file are applied without a terminal, files are written as the
// keys write them, and the last status message is printed (tui/README.md,
// Script mode).
package script

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/tmctec/rustorm/tui/internal/app"
)

// Format is the one-line description of the script format, for the log
// and help.
const Format = "one directive per line: key, type, wait, size, screen, screen_json, state or message. Lines starting with # are comments."

// Run applies the script at path to tui. It prints the last status message
// to stdout and returns the exit status: 0, or 2 for an unreadable script.
func Run(tui *app.App, path string, stdout, stderr io.Writer) int {
	if path == "-" {
		return Apply(tui, os.Stdin, stdout, stderr)
	}
	f, err := os.Open(path)
	if err != nil {
		fmt.Fprintf(stderr, "error: cannot read %s: %v\n", path, err)
		return 2
	}
	defer f.Close()
	return Apply(tui, f, stdout, stderr)
}

// Apply runs the directives read from r.
func Apply(tui *app.App, r io.Reader, stdout, stderr io.Writer) int {
	sc := bufio.NewScanner(r)
	sc.Buffer(make([]byte, 1<<20), 1<<24)
	n := 0
	for sc.Scan() {
		n++
		line := strings.TrimRight(sc.Text(), "\r")
		trimmed := strings.TrimSpace(line)
		if trimmed == "" || strings.HasPrefix(trimmed, "#") {
			continue
		}
		word, rest, _ := strings.Cut(strings.TrimLeft(line, " \t"), " ")
		switch word {
		case "key":
			for _, k := range strings.Fields(rest) {
				tui.Handle(app.K(k))
				tui.Tick()
			}
		case "type":
			tui.Type(unescape(rest))
			tui.Tick()
		case "wait":
			if !tui.WaitProbes(60 * time.Second) {
				fmt.Fprintf(stderr, "error: script line %d: probes still running after 60s\n", n)
				return 2
			}
		case "size":
			f := strings.Fields(rest)
			if len(f) != 2 {
				fmt.Fprintf(stderr, "error: script line %d: size needs a width and a height: size 150 60\n", n)
				return 2
			}
			w, e1 := strconv.Atoi(f[0])
			h, e2 := strconv.Atoi(f[1])
			if e1 != nil || e2 != nil {
				fmt.Fprintf(stderr, "error: script line %d: size needs whole numbers: size 150 60\n", n)
				return 2
			}
			tui.SetSize(w, h)
		case "screen":
			fmt.Fprintln(stdout, tui.Screen())
		case "screen_json":
			if err := json.NewEncoder(stdout).Encode(tui.Screen()); err != nil {
				fmt.Fprintln(stderr, "error: "+err.Error())
				return 2
			}
		case "state":
			tui.Tick()
			row, col := tui.EditorCursor()
			key, _, _ := tui.SettingsRow()
			conflict, _ := tui.ConflictSelected()
			state := map[string]any{
				"focus": tui.Focus().String(), "selected": tui.Selected(),
				"settings_key": key, "view": tui.ViewName(), "shown_file": tui.ShownFile(),
				"editor_row": row, "editor_col": col, "status": tui.Message(),
				"conflict_selected": conflict, "combine_conflict": tui.CombineConflict(),
				"cleanup_selected": tui.CleanupSelected(), "probing": tui.IsProbing(),
			}
			if err := json.NewEncoder(stdout).Encode(state); err != nil {
				fmt.Fprintln(stderr, "error: "+err.Error())
				return 2
			}
		case "message":
			fmt.Fprintln(stdout, tui.Message())
		default:
			fmt.Fprintf(stderr, "error: script line %d: unknown directive %q; use %s\n", n, word, Format)
			return 2
		}
		// Every key draws a frame, as in a terminal, so the views keep
		// their scroll state.
		tui.Draw()
		if tui.ShouldQuit() {
			break
		}
	}
	if err := sc.Err(); err != nil {
		fmt.Fprintln(stderr, "error: "+err.Error())
		return 2
	}
	if !tui.WaitProbes(60 * time.Second) {
		fmt.Fprintln(stderr, "error: probes still running after 60s")
		return 2
	}
	fmt.Fprintln(stdout, tui.Message())
	return 0
}

func unescape(s string) string {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] == '\\' && i+1 < len(s) {
			switch s[i+1] {
			case 'n':
				b.WriteByte('\n')
				i++
				continue
			case '\\':
				b.WriteByte('\\')
				i++
				continue
			}
		}
		b.WriteByte(s[i])
	}
	return b.String()
}

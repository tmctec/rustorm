// Command rustorm-tui is the terminal UI for rustorm (docs/tui.md), built
// on tuiframework. It reaches rustorm-core only through `rustorm rpc`.
package main

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	tea "charm.land/bubbletea/v2"
	"charm.land/lipgloss/v2"
	"github.com/charmbracelet/x/term"
	"github.com/tmctec/stickers/v2/flexbox"
	"github.com/tmctec/tuiframework/page"
	"github.com/tmctec/tuiframework/styles"
	"github.com/tmctec/tuiframework/tabapp"

	"github.com/tmctec/rustorm/tui/internal/app"
	"github.com/tmctec/rustorm/tui/internal/rpc"
	"github.com/tmctec/rustorm/tui/internal/script"
)

// version is rustorm's version; the rpc handshake refuses another.
var version = "0.1.0"

const usage = `Terminal UI for rustorm: list, add, edit, clone, move and delete ssh hosts,
and edit the config file with highlighting.

Usage: rustorm-tui [OPTIONS]

Options:
  -c, --config <FILE>  Operate on FILE instead of $RUSTORM_CONFIG or ~/.ssh/config
      --no-backup      Do not write <config>~ before a change
      --no-probe       Open duplicate views without automatic SSH probes
      --script <FILE>  Apply key events without a terminal (use - for standard input)
      --edit <HOST>    Open on HOST's block in the editor (its primary name)
  -h, --help           Print help
  -V, --version        Print version
`

type args struct {
	config   string
	noBackup bool
	noProbe  bool
	script   string
	edit     string
}

func parseArgs(argv []string) (args, int) {
	var a args
	for i := 0; i < len(argv); i++ {
		s := argv[i]
		val := func() (string, bool) {
			if eq := strings.IndexByte(s, '='); eq > 0 && strings.HasPrefix(s, "--") {
				return s[eq+1:], true
			}
			if i+1 < len(argv) {
				i++
				return argv[i], true
			}
			return "", false
		}
		name := s
		if eq := strings.IndexByte(s, '='); eq > 0 && strings.HasPrefix(s, "--") {
			name = s[:eq]
		}
		switch name {
		case "-h", "--help":
			fmt.Print(usage)
			return a, 0
		case "-V", "--version":
			fmt.Println("rustorm-tui " + version)
			return a, 0
		case "-c", "--config":
			v, ok := val()
			if !ok {
				fmt.Fprintln(os.Stderr, "error: --config needs a value: --config <FILE>")
				return a, 2
			}
			a.config = v
		case "--no-backup":
			a.noBackup = true
		case "--no-probe":
			a.noProbe = true
		case "--script":
			v, ok := val()
			if !ok {
				fmt.Fprintln(os.Stderr, "error: --script needs a value: --script <FILE>")
				return a, 2
			}
			a.script = v
		case "--edit":
			v, ok := val()
			if !ok {
				fmt.Fprintln(os.Stderr, "error: --edit needs a value: --edit <HOST>")
				return a, 2
			}
			a.edit = v
		default:
			fmt.Fprintf(os.Stderr, "error: unexpected argument '%s'\n\n%s", s, "Usage: rustorm-tui [-c, --config <FILE>] [--no-backup] [--script <FILE>] [--edit <HOST>]\n\nFor more information, try '--help'.\n")
			return a, 2
		}
	}
	return a, -1
}

func configPath(flag string) (string, error) {
	p := flag
	if p == "" {
		p = os.Getenv("RUSTORM_CONFIG")
	}
	if p == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("cannot find the home directory. Pass --config <FILE>.")
		}
		p = filepath.Join(home, ".ssh", "config")
	}
	if strings.HasPrefix(p, "~/") {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("cannot expand %s without a home directory", p)
		}
		p = filepath.Join(home, p[2:])
	}
	if abs, err := filepath.Abs(p); err == nil {
		p = abs
	}
	return p, nil
}

func main() { os.Exit(run(os.Args[1:], os.Stdout, os.Stderr)) }

func run(argv []string, stdout, stderr io.Writer) int {
	a, code := parseArgs(argv)
	if code >= 0 {
		return code
	}
	if a.script == "" && (!term.IsTerminal(os.Stdin.Fd()) || !term.IsTerminal(os.Stdout.Fd())) {
		fmt.Fprintln(stderr, "error: rustorm-tui needs an interactive terminal. Use rustorm list or rustorm dump in scripts.")
		return 2
	}
	config, err := configPath(a.config)
	if err != nil {
		fmt.Fprintln(stderr, "error: "+err.Error())
		return 2
	}
	self, _ := os.Executable()
	bin, err := rpc.FindBinary(self)
	if err != nil {
		fmt.Fprintln(stderr, "error: "+err.Error())
		return 2
	}
	client, err := rpc.Start(rpc.Options{Bin: bin, Config: config, NoBackup: a.noBackup, Version: version})
	if err != nil {
		fmt.Fprintln(stderr, "error: "+oneLine(err.Error()))
		return 2
	}
	defer func() { client.Close(); client.WaitFor(300 * time.Millisecond) }()
	theme := app.DetectTheme()
	tui, err := app.New(app.NewCore(client), config, app.Options{
		NoBackup: a.noBackup, AutoProbe: !a.noProbe, Theme: theme,
	})
	if err != nil {
		fmt.Fprintln(stderr, "error: "+oneLine(err.Error()))
		return exitCode(err)
	}
	if a.edit != "" {
		if err := tui.EditHost(a.edit); err != nil {
			fmt.Fprintln(stderr, "error: "+err.Error())
			return 1
		}
	}
	if a.script != "" {
		return script.Run(tui, a.script, stdout, stderr)
	}
	if err := interactive(tui, theme); err != nil {
		fmt.Fprintln(stderr, "error: "+err.Error())
		return 3
	}
	return 0
}

func exitCode(err error) int {
	if e, ok := err.(*rpc.Error); ok && e.Code > 0 {
		return e.Code
	}
	return 1
}

func oneLine(s string) string {
	s = strings.TrimSpace(s)
	if i := strings.IndexByte(s, '\n'); i >= 0 {
		s = s[:i]
	}
	return s
}

// program is the Bubble Tea model: tuiframework's TabApp draws the frame
// (theme, canvas, terminal features), and every key press goes through
// rustorm's keymap first (decision tft-13), so the framework's Tab, q, s,
// ? and Ctrl+C never pre-empt it.
type program struct {
	tab *tabapp.TabApp
	tui *app.App
}

type tickMsg struct{}

func tick() tea.Cmd {
	return tea.Tick(100*time.Millisecond, func(time.Time) tea.Msg { return tickMsg{} })
}

func (p *program) Init() tea.Cmd { return tea.Batch(p.tab.Init(), tick()) }

func (p *program) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch m := msg.(type) {
	case tea.KeyPressMsg:
		p.tui.Handle(app.K(m.String()))
		if p.tui.ShouldQuit() {
			return p, tea.Quit
		}
		return p, nil
	case tea.WindowSizeMsg:
		p.tui.SetSize(m.Width, m.Height)
	case tickMsg:
		p.tui.Tick()
		return p, tick()
	}
	_, cmd := p.tab.Update(msg)
	return p, cmd
}

func (p *program) View() tea.View { return p.tab.View() }

// newTabApp is the tuiframework shell: one page, no nav bar, header or
// footer, the terminal's own background, and none of the framework's
// global keys bound.
func newTabApp(tui *app.App, theme app.Theme) *tabapp.TabApp {
	t := *styles.Dracula
	t.Palette.Bg0 = lipgloss.NoColor{}
	tab := tabapp.New()
	tab.UseTheme(&t).
		SetNavBarAutoHide(false).
		SetNavBarHeight(0).
		SetShowNavBarBorder(false).
		SetHeaderHeight(0).
		SetFooterHeight(0).
		SetShowContentBorder(false).
		SetWindowTitle("rustorm-tui").
		UnbindKey("q")
	hosts := page.New("Hosts").SetContent(func(fb *flexbox.FlexBox, _ interface{}, _, _ int) {
		frame := tui.Draw()
		row := fb.NewRow()
		cell := flexbox.NewCell(1, 1)
		cell.SetContent(strings.Join(frame.ANSI(theme.Color), "\n"))
		row.AddCells(cell)
		fb.AddRows([]*flexbox.Row{row})
	})
	tab.MustAddPage(hosts)
	return tab
}

func interactive(tui *app.App, theme app.Theme) error {
	tab := newTabApp(tui, theme)
	p := &program{tab: tab, tui: tui}
	prog := tea.NewProgram(p)
	_, err := prog.Run()
	return err
}

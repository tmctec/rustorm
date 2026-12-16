package app

import (
	"os"
	"strings"

	"github.com/tmctec/rustorm/tui/internal/screen"
)

// Theme says whether colors and Unicode glyphs are on (docs/tui.md,
// Layout and Editor). Nothing outside this file names a color.
type Theme struct {
	// Color is off under NO_COLOR or TERM=dumb; modifiers stay.
	Color bool
	// Unicode glyphs are off without a UTF-8 locale or on TERM=dumb.
	Unicode bool
}

// FullTheme has colors and Unicode on.
func FullTheme() Theme { return Theme{Color: true, Unicode: true} }

// PlainTheme has colors and Unicode off.
func PlainTheme() Theme { return Theme{} }

// DetectTheme resolves the theme from the environment.
func DetectTheme() Theme {
	v := func(k string) string { return os.Getenv(k) }
	term := v("TERM")
	dumb := term == "" || term == "dumb"
	noColor := v("NO_COLOR") != ""
	utf8 := false
	for _, k := range []string{"LC_ALL", "LC_CTYPE", "LANG"} {
		if x := v(k); x != "" {
			x = strings.ToUpper(x)
			utf8 = strings.Contains(x, "UTF-8") || strings.Contains(x, "UTF8")
			break
		}
	}
	return Theme{Color: !noColor && !dumb, Unicode: utf8 && !dumb}
}

func (t Theme) fg(c screen.Color) screen.Style {
	if t.Color {
		return screen.Fg(c)
	}
	return screen.Plain
}

// Span is the editor style of a lexer span kind.
func (t Theme) Span(kind string) screen.Style {
	switch kind {
	case "Comment":
		s := t.fg(screen.DarkGray)
		s.Italic = true
		return s
	case "Banner":
		return t.fg(screen.Magenta).D()
	case "HostKeyword":
		return t.fg(screen.Yellow).B()
	case "HostName":
		return t.fg(screen.Green).B()
	case "Alias":
		return t.fg(screen.Green)
	case "Key":
		return t.fg(screen.Cyan)
	case "ProxyCommand":
		s := t.fg(screen.LightRed)
		s.Underline = true
		return s
	case "ProxyJump":
		s := t.fg(screen.LightBlue).B()
		s.Underline = true
		return s
	case "Unknown":
		return t.fg(screen.Red).R()
	}
	return screen.Plain
}

// Error is the error message style.
func (t Theme) Error() screen.Style { return t.fg(screen.Red).B() }

// Success is the success message style.
func (t Theme) Success() screen.Style { return t.fg(screen.Green) }

// Muted is the style of hints and missing values.
func (t Theme) Muted() screen.Style { return screen.Plain.D() }

func (t Theme) pick(u, a string) string {
	if t.Unicode {
		return u
	}
	return a
}

// Missing marks a missing cell value.
func (t Theme) Missing() string { return t.pick("·", "-") }

// Arrow marks the sort direction.
func (t Theme) Arrow(ascending bool) string {
	if ascending {
		return t.pick("▲", "^")
	}
	return t.pick("▼", "v")
}

// OK prefixes a success.
func (t Theme) OK() string { return t.pick("✔", "[ok]") }

// Caret is the text cursor in form and filter inputs.
func (t Theme) Caret() string { return t.pick("▏", "_") }

// Dirty marks a file whose buffer has unsaved edits; it is also bold.
func (t Theme) Dirty() string { return t.pick("•", "*") }

// Ellipsis stands for the elided start of a long path.
func (t Theme) Ellipsis() string { return t.pick("…", "...") }

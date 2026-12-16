// Package screen is a grid of styled cells the TUI draws each frame into,
// with the box, list and paragraph shapes the views use. Tests read it as
// text and as styles; the terminal gets it as ANSI lines.
package screen

import (
	"strconv"
	"strings"

	"github.com/mattn/go-runewidth"
)

// Color is a terminal color: Default (the zero value), or one of the 16
// ANSI colors stored as its number plus one.
type Color int8

// The colors the TUI names.
const (
	Default   Color = 0
	Red       Color = 1 + 1
	Green     Color = 2 + 1
	Yellow    Color = 3 + 1
	Magenta   Color = 5 + 1
	Cyan      Color = 6 + 1
	DarkGray  Color = 8 + 1
	LightRed  Color = 9 + 1
	LightBlue Color = 12 + 1
)

// Style is a foreground color and text modifiers.
type Style struct {
	FG        Color
	Bold      bool
	Dim       bool
	Italic    bool
	Underline bool
	Reverse   bool
}

// Plain is the default style.
var Plain = Style{}

// Patch returns s with o's color (when set) and modifiers added.
func (s Style) Patch(o Style) Style {
	if o.FG != Default {
		s.FG = o.FG
	}
	s.Bold = s.Bold || o.Bold
	s.Dim = s.Dim || o.Dim
	s.Italic = s.Italic || o.Italic
	s.Underline = s.Underline || o.Underline
	s.Reverse = s.Reverse || o.Reverse
	return s
}

// B returns the style made bold; R reversed; D dim.
func (s Style) B() Style { s.Bold = true; return s }

// R returns the style reversed.
func (s Style) R() Style { s.Reverse = true; return s }

// D returns the style dimmed.
func (s Style) D() Style { s.Dim = true; return s }

// Fg returns a style with color c.
func Fg(c Color) Style { return Style{FG: c} }

// Cell is one grid position: its text (empty for the right half of a wide
// character) and style.
type Cell struct {
	Ch string
	St Style
}

// Rect is a rectangle of cells.
type Rect struct{ X, Y, W, H int }

// Inner is the rectangle inside a one-cell border.
func (r Rect) Inner() Rect {
	if r.W < 2 || r.H < 2 {
		return Rect{r.X, r.Y, 0, 0}
	}
	return Rect{r.X + 1, r.Y + 1, r.W - 2, r.H - 2}
}

// Centered is a w by h rectangle centered in r, clipped to it.
func (r Rect) Centered(w, h int) Rect {
	w, h = min(w, r.W), min(h, r.H)
	return Rect{r.X + (r.W-w)/2, r.Y + (r.H-h)/2, w, h}
}

// Buffer is the frame.
type Buffer struct {
	W, H  int
	Cells []Cell
}

// New is a w by h buffer of spaces.
func New(w, h int) *Buffer {
	b := &Buffer{W: max(w, 0), H: max(h, 0)}
	b.Cells = make([]Cell, b.W*b.H)
	for i := range b.Cells {
		b.Cells[i] = Cell{Ch: " ", St: Plain}
	}
	return b
}

// Area is the whole buffer.
func (b *Buffer) Area() Rect { return Rect{0, 0, b.W, b.H} }

// At returns the cell at x, y.
func (b *Buffer) At(x, y int) *Cell {
	if x < 0 || y < 0 || x >= b.W || y >= b.H {
		return &Cell{}
	}
	return &b.Cells[y*b.W+x]
}

// Width is the display width of s.
func Width(s string) int { return runewidth.StringWidth(s) }

// Clear blanks r.
func (b *Buffer) Clear(r Rect) {
	for y := r.Y; y < r.Y+r.H && y < b.H; y++ {
		for x := r.X; x < r.X+r.W && x < b.W; x++ {
			*b.At(x, y) = Cell{Ch: " ", St: Plain}
		}
	}
}

// Put writes s at x, y in st, no further right than x+maxW, and returns the
// columns written.
func (b *Buffer) Put(x, y, maxW int, s string, st Style) int {
	if y < 0 || y >= b.H {
		return 0
	}
	n := 0
	for _, r := range s {
		w := runewidth.RuneWidth(r)
		if r == '\t' {
			r, w = ' ', 1
		}
		if w == 0 {
			continue
		}
		if n+w > maxW || x+n+w > b.W {
			break
		}
		if x+n >= 0 {
			*b.At(x+n, y) = Cell{Ch: string(r), St: st}
			if w == 2 {
				*b.At(x+n+1, y) = Cell{Ch: "", St: st}
			}
		}
		n += w
	}
	return n
}

// Span is text in one style.
type Span struct {
	Text string
	St   Style
}

// S builds a span.
func S(text string, st Style) Span { return Span{text, st} }

// Line is a row of spans.
type Line []Span

// L builds a plain one-span line.
func L(text string) Line { return Line{{text, Plain}} }

// LS builds a one-span line in st.
func LS(text string, st Style) Line { return Line{{text, st}} }

// Text is the line's text.
func (l Line) Text() string {
	var sb strings.Builder
	for _, s := range l {
		sb.WriteString(s.Text)
	}
	return sb.String()
}

// PutLine writes the spans of l from x, clipped to maxW.
func (b *Buffer) PutLine(x, y, maxW int, l Line) int {
	n := 0
	for _, s := range l {
		n += b.Put(x+n, y, maxW-n, s.Text, s.St)
	}
	return n
}

// PutLineStyled writes l with base patched under each span's own style.
func (b *Buffer) PutLineStyled(x, y, maxW int, l Line, base Style) int {
	n := 0
	for _, s := range l {
		n += b.Put(x+n, y, maxW-n, s.Text, base.Patch(s.St))
	}
	return n
}

// Paragraph writes lines into r from line top on, no wrapping.
func (b *Buffer) Paragraph(r Rect, lines []Line, top int) {
	for i := 0; i < r.H; i++ {
		j := top + i
		if j < 0 || j >= len(lines) {
			continue
		}
		b.PutLine(r.X, r.Y+i, r.W, lines[j])
	}
}

// Wrap splits text into lines of at most w columns at word boundaries,
// keeping the spaces at each break.
func Wrap(text string, w int) []string {
	if w <= 0 {
		return []string{text}
	}
	var out []string
	var cur strings.Builder
	curW := 0
	words := splitKeep(text)
	for _, word := range words {
		ww := Width(word)
		if curW+ww > w && curW > 0 {
			out = append(out, cur.String())
			cur.Reset()
			curW = 0
			if strings.TrimSpace(word) == "" {
				continue
			}
		}
		for ww > w {
			// a word longer than the line breaks anywhere
			rs := []rune(word)
			cut := 0
			cw := 0
			for cut < len(rs) && cw+runewidth.RuneWidth(rs[cut]) <= w-curW {
				cw += runewidth.RuneWidth(rs[cut])
				cut++
			}
			cur.WriteString(string(rs[:cut]))
			out = append(out, cur.String())
			cur.Reset()
			curW = 0
			word = string(rs[cut:])
			ww = Width(word)
		}
		cur.WriteString(word)
		curW += ww
	}
	if cur.Len() > 0 || len(out) == 0 {
		out = append(out, cur.String())
	}
	return out
}

func splitKeep(s string) []string {
	var out []string
	start := 0
	for i, r := range s {
		if r == ' ' {
			if i > start {
				out = append(out, s[start:i])
			}
			out = append(out, " ")
			start = i + 1
		}
	}
	if start < len(s) {
		out = append(out, s[start:])
	}
	return out
}

// Box draws a border around r, plain or double, with title on its top
// edge from the second column, and returns the inside.
func (b *Buffer) Box(r Rect, title Line, double bool) Rect {
	if r.W < 1 || r.H < 1 {
		return Rect{}
	}
	h, v, tl, tr, bl, br := "─", "│", "┌", "┐", "└", "┘"
	if double {
		h, v, tl, tr, bl, br = "═", "║", "╔", "╗", "╚", "╝"
	}
	for x := r.X; x < r.X+r.W; x++ {
		b.Put(x, r.Y, 1, h, Plain)
		b.Put(x, r.Y+r.H-1, 1, h, Plain)
	}
	for y := r.Y; y < r.Y+r.H; y++ {
		b.Put(r.X, y, 1, v, Plain)
		b.Put(r.X+r.W-1, y, 1, v, Plain)
	}
	b.Put(r.X, r.Y, 1, tl, Plain)
	b.Put(r.X+r.W-1, r.Y, 1, tr, Plain)
	b.Put(r.X, r.Y+r.H-1, 1, bl, Plain)
	b.Put(r.X+r.W-1, r.Y+r.H-1, 1, br, Plain)
	if len(title) > 0 && r.W > 2 {
		b.PutLine(r.X+1, r.Y, r.W-2, title)
	}
	return r.Inner()
}

// Lines is the buffer as text, one string per row.
func (b *Buffer) Lines() []string {
	out := make([]string, b.H)
	for y := 0; y < b.H; y++ {
		var sb strings.Builder
		for x := 0; x < b.W; x++ {
			sb.WriteString(b.Cells[y*b.W+x].Ch)
		}
		out[y] = sb.String()
	}
	return out
}

// String is the buffer as text, rows joined by newlines.
func (b *Buffer) String() string { return strings.Join(b.Lines(), "\n") }

func sgr(st Style, color bool) string {
	var codes []string
	if st.Bold {
		codes = append(codes, "1")
	}
	if st.Dim {
		codes = append(codes, "2")
	}
	if st.Italic {
		codes = append(codes, "3")
	}
	if st.Underline {
		codes = append(codes, "4")
	}
	if st.Reverse {
		codes = append(codes, "7")
	}
	if color && st.FG != Default {
		n := int(st.FG) - 1
		if n < 8 {
			codes = append(codes, strconv.Itoa(30+n))
		} else {
			codes = append(codes, strconv.Itoa(90+n-8))
		}
	}
	if len(codes) == 0 {
		return ""
	}
	return "\x1b[" + strings.Join(codes, ";") + "m"
}

// ANSI is the buffer as terminal lines: SGR codes only where the style
// changes, colors only when color is true.
func (b *Buffer) ANSI(color bool) []string {
	out := make([]string, b.H)
	for y := 0; y < b.H; y++ {
		var sb strings.Builder
		cur := Plain
		for x := 0; x < b.W; x++ {
			c := b.Cells[y*b.W+x]
			st := c.St
			if !color {
				st.FG = Default
			}
			if st != cur {
				if cur != Plain {
					sb.WriteString("\x1b[0m")
				}
				sb.WriteString(sgr(st, color))
				cur = st
			}
			sb.WriteString(c.Ch)
		}
		if cur != Plain {
			sb.WriteString("\x1b[0m")
		}
		out[y] = sb.String()
	}
	return out
}

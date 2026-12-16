package app

import (
	"strings"

	"github.com/tmctec/rustorm/tui/internal/screen"
)

// Completion is the core's keyword suggestion for the word ending at the
// cursor (rpc complete): the ghost text to show and the line after
// accepting it. Columns count characters.
type Completion struct {
	Keyword string `json:"keyword"`
	Start   int    `json:"start"`
	End     int    `json:"end"`
	Ghost   string `json:"ghost"`
	Line    string `json:"line"`
	Cursor  int    `json:"cursor"`
	Select  []int  `json:"select"`
}

// Swap is the next word for the value under the cursor (rpc swap).
type Swap struct {
	Start int    `json:"start"`
	End   int    `json:"end"`
	Next  string `json:"next"`
}

// LexSpan is one lexer span of a line: byte range and kind.
type LexSpan struct {
	Start, End int
	Kind       string
}

// EditorCore is what the editor asks the core: completion, value swaps
// and highlighting.
type EditorCore interface {
	Complete(line string, col int) *Completion
	SwapValue(line string, col int) *Swap
	Lex(text string) [][]LexSpan
}

type pos struct{ row, col int }

type snapshot struct {
	lines []string
	cur   pos
}

// Editor is one file's buffer: its lines, cursor, selection, undo and
// viewport (docs/tui.md, Editor).
type Editor struct {
	lines  [][]rune
	cur    pos
	anchor *pos // the selection's other end, when selecting
	top    int
	left   int
	undo   []snapshot
	redo   []snapshot
}

func split(text string) [][]rune {
	parts := strings.Split(text, "\n")
	out := make([][]rune, len(parts))
	for i, p := range parts {
		out[i] = []rune(p)
	}
	return out
}

// NewEditor holds text.
func NewEditor(text string) *Editor { return &Editor{lines: split(text)} }

// Text is the buffer; Text of NewEditor(t) is t byte for byte.
func (e *Editor) Text() string {
	parts := make([]string, len(e.lines))
	for i, l := range e.lines {
		parts[i] = string(l)
	}
	return strings.Join(parts, "\n")
}

func (e *Editor) line(r int) string { return string(e.lines[r]) }

// SetText replaces the buffer, keeping the cursor line where possible.
func (e *Editor) SetText(text string) {
	row := e.cur.row
	e.lines = split(text)
	e.undo, e.redo = nil, nil
	e.Jump(row)
}

// Cursor is (row, col), zero-based.
func (e *Editor) Cursor() (int, int) { return e.cur.row, e.cur.col }

// Selection is the selected range, start before end, when there is one.
func (e *Editor) Selection() (pos, pos, bool) {
	if e.anchor == nil || *e.anchor == e.cur {
		return pos{}, pos{}, false
	}
	a, b := *e.anchor, e.cur
	if b.row < a.row || (b.row == a.row && b.col < a.col) {
		a, b = b, a
	}
	return a, b, true
}

func (e *Editor) clamp(p pos) pos {
	p.row = max(0, min(p.row, len(e.lines)-1))
	p.col = max(0, min(p.col, len(e.lines[p.row])))
	return p
}

// Jump moves the cursor to the start of row (clamped), dropping a
// selection.
func (e *Editor) Jump(row int) {
	e.anchor = nil
	e.cur = e.clamp(pos{row, 0})
}

func (e *Editor) goTo(row, col int) { e.cur = e.clamp(pos{row, col}) }

func (e *Editor) save() {
	ls := make([]string, len(e.lines))
	for i, l := range e.lines {
		ls[i] = string(l)
	}
	e.undo = append(e.undo, snapshot{ls, e.cur})
	if len(e.undo) > 200 {
		e.undo = e.undo[1:]
	}
	e.redo = nil
}

func (e *Editor) restore(s snapshot) {
	e.lines = make([][]rune, len(s.lines))
	for i, l := range s.lines {
		e.lines[i] = []rune(l)
	}
	e.cur = e.clamp(s.cur)
	e.anchor = nil
}

func (e *Editor) current() snapshot {
	ls := make([]string, len(e.lines))
	for i, l := range e.lines {
		ls[i] = string(l)
	}
	return snapshot{ls, e.cur}
}

// deleteSelection removes the selected text; true when there was one.
func (e *Editor) deleteSelection() bool {
	a, b, ok := e.Selection()
	if !ok {
		e.anchor = nil
		return false
	}
	head := append([]rune{}, e.lines[a.row][:a.col]...)
	tail := e.lines[b.row][b.col:]
	e.lines[a.row] = append(head, tail...)
	e.lines = append(e.lines[:a.row+1], e.lines[b.row+1:]...)
	e.cur = a
	e.anchor = nil
	return true
}

func (e *Editor) insert(s string) {
	for _, r := range s {
		if r == '\n' {
			l := e.lines[e.cur.row]
			head := append([]rune{}, l[:e.cur.col]...)
			tail := append([]rune{}, l[e.cur.col:]...)
			e.lines[e.cur.row] = head
			rest := append([][]rune{tail}, e.lines[e.cur.row+1:]...)
			e.lines = append(e.lines[:e.cur.row+1], rest...)
			e.cur = pos{e.cur.row + 1, 0}
			continue
		}
		l := e.lines[e.cur.row]
		nl := make([]rune, 0, len(l)+1)
		nl = append(nl, l[:e.cur.col]...)
		nl = append(nl, r)
		nl = append(nl, l[e.cur.col:]...)
		e.lines[e.cur.row] = nl
		e.cur.col++
	}
}

// Input applies one editing or movement key (named as Bubble Tea names
// keys). Typing replaces a selection.
func (e *Editor) Input(k Key) {
	switch {
	case k.Char != 0 && !k.Ctrl && !k.Alt:
		e.save()
		e.deleteSelection()
		e.insert(string(k.Char))
		return
	}
	switch k.Name {
	case "enter", "ctrl+m", "ctrl+j":
		e.save()
		e.deleteSelection()
		e.insert("\n")
	case "backspace", "ctrl+h":
		e.save()
		if e.deleteSelection() {
			return
		}
		if e.cur.col > 0 {
			l := e.lines[e.cur.row]
			e.lines[e.cur.row] = append(append([]rune{}, l[:e.cur.col-1]...), l[e.cur.col:]...)
			e.cur.col--
		} else if e.cur.row > 0 {
			prev := e.lines[e.cur.row-1]
			col := len(prev)
			e.lines[e.cur.row-1] = append(append([]rune{}, prev...), e.lines[e.cur.row]...)
			e.lines = append(e.lines[:e.cur.row], e.lines[e.cur.row+1:]...)
			e.cur = pos{e.cur.row - 1, col}
		} else {
			e.undo = e.undo[:len(e.undo)-1]
		}
	case "delete", "ctrl+d":
		e.save()
		if e.deleteSelection() {
			return
		}
		l := e.lines[e.cur.row]
		if e.cur.col < len(l) {
			e.lines[e.cur.row] = append(append([]rune{}, l[:e.cur.col]...), l[e.cur.col+1:]...)
		} else if e.cur.row+1 < len(e.lines) {
			e.lines[e.cur.row] = append(append([]rune{}, l...), e.lines[e.cur.row+1]...)
			e.lines = append(e.lines[:e.cur.row+1], e.lines[e.cur.row+2:]...)
		}
	case "ctrl+k":
		e.save()
		e.anchor = nil
		l := e.lines[e.cur.row]
		e.lines[e.cur.row] = append([]rune{}, l[:e.cur.col]...)
	case "ctrl+u", "ctrl+z":
		if n := len(e.undo); n > 0 {
			e.redo = append(e.redo, e.current())
			e.restore(e.undo[n-1])
			e.undo = e.undo[:n-1]
		}
	case "ctrl+y":
		if n := len(e.redo); n > 0 {
			e.undo = append(e.undo, e.current())
			e.restore(e.redo[n-1])
			e.redo = e.redo[:n-1]
		}
	case "left", "ctrl+b":
		e.anchor = nil
		if e.cur.col > 0 {
			e.cur.col--
		} else if e.cur.row > 0 {
			e.cur = pos{e.cur.row - 1, len(e.lines[e.cur.row-1])}
		}
	case "right", "ctrl+f":
		e.anchor = nil
		if e.cur.col < len(e.lines[e.cur.row]) {
			e.cur.col++
		} else if e.cur.row+1 < len(e.lines) {
			e.cur = pos{e.cur.row + 1, 0}
		}
	case "up", "ctrl+p":
		e.anchor = nil
		if e.cur.row > 0 {
			e.goTo(e.cur.row-1, e.cur.col)
		}
	case "down", "ctrl+n":
		e.anchor = nil
		if e.cur.row+1 < len(e.lines) {
			e.goTo(e.cur.row+1, e.cur.col)
		}
	case "home", "ctrl+a":
		e.anchor = nil
		e.cur.col = 0
	case "end", "ctrl+e":
		e.anchor = nil
		e.cur.col = len(e.lines[e.cur.row])
	case "pgup":
		e.anchor = nil
		e.goTo(e.cur.row-10, e.cur.col)
	case "pgdown":
		e.anchor = nil
		e.goTo(e.cur.row+10, e.cur.col)
	case "ctrl+home":
		e.anchor = nil
		e.cur = pos{}
	case "ctrl+end":
		e.anchor = nil
		e.cur = e.clamp(pos{len(e.lines) - 1, 1 << 30})
	}
}

// Completion is the keyword suggestion at the cursor while nothing is
// selected.
func (e *Editor) Completion(core EditorCore) *Completion {
	if _, _, ok := e.Selection(); ok || core == nil {
		return nil
	}
	return core.Complete(e.line(e.cur.row), e.cur.col)
}

// replace swaps the columns start..end of the cursor's line for text,
// leaving it selected or the cursor after it.
func (e *Editor) replace(start, end int, text string, sel bool) {
	row := e.cur.row
	e.anchor = nil
	l := e.lines[row]
	nl := append(append(append([]rune{}, l[:start]...), []rune(text)...), l[end:]...)
	e.lines[row] = nl
	n := len([]rune(text))
	if sel {
		e.anchor = &pos{row, start}
		e.cur = pos{row, start + n}
	} else {
		e.cur = pos{row, start + n}
	}
}

// AcceptCompletion accepts the suggestion: the keyword, a space and its
// premade value, selected so typing replaces it. False with none.
func (e *Editor) AcceptCompletion(core EditorCore) bool {
	c := e.Completion(core)
	if c == nil {
		return false
	}
	e.save()
	row := e.cur.row
	done := []rune(c.Line)
	inserted := string(done[c.Start:c.Cursor])
	e.replace(c.Start, c.End, inserted, false)
	if len(c.Select) == 2 {
		e.anchor = &pos{row, c.Select[0]}
		e.cur = pos{row, c.Select[1]}
	}
	return true
}

// SwapValue swaps a yes/no or fixed-choice value under the cursor for the
// next word, leaving it selected. False when the value does not swap.
func (e *Editor) SwapValue(core EditorCore) bool {
	if core == nil {
		return false
	}
	s := core.SwapValue(e.line(e.cur.row), e.cur.col)
	if s == nil {
		return false
	}
	e.save()
	e.replace(s.Start, s.End, s.Next, true)
	return true
}

// ShowAtTop moves the cursor to the start of row and scrolls so that row
// is the first drawn, even near the end of the file.
func (e *Editor) ShowAtTop(row int) {
	e.Jump(row)
	e.top = e.cur.row
}

// FindHostLine is the row of the Host line naming name.
func (e *Editor) FindHostLine(name string) (int, bool) {
	for i, l := range e.lines {
		w := strings.Fields(string(l))
		if len(w) == 0 || !strings.EqualFold(w[0], "host") {
			continue
		}
		for _, x := range w[1:] {
			if strings.Trim(x, `"`) == name {
				return i, true
			}
		}
	}
	return 0, false
}

type styled struct {
	ch rune
	st screen.Style
}

// Render draws the visible lines inside inner, highlighted by the core
// lexer, scrolling horizontally instead of wrapping.
func (e *Editor) Render(b *screen.Buffer, inner screen.Rect, theme Theme, focused bool, core EditorCore) {
	h, w := inner.H, inner.W
	if h <= 0 || w <= 0 {
		return
	}
	if e.cur.row < e.top {
		e.top = e.cur.row
	} else if e.cur.row >= e.top+h {
		e.top = e.cur.row + 1 - h
	}
	if e.cur.col < e.left {
		e.left = e.cur.col
	} else if e.cur.col >= e.left+w {
		e.left = e.cur.col + 1 - w
	}
	ghost := ""
	if focused {
		if c := e.Completion(core); c != nil {
			ghost = c.Ghost
		}
	}
	var spans [][]LexSpan
	if core != nil {
		spans = core.Lex(e.Text())
	}
	sa, sb, hasSel := e.Selection()
	for i := e.top; i < len(e.lines) && i < e.top+h; i++ {
		line := string(e.lines[i])
		var cells []styled
		if i < len(spans) && len(spans[i]) > 0 {
			for _, sp := range spans[i] {
				st := theme.Span(sp.Kind)
				if sp.End > len(line) || sp.Start > sp.End {
					continue
				}
				for _, ch := range line[sp.Start:sp.End] {
					switch ch {
					case '\r', '\n':
					case '\t':
						cells = append(cells, styled{' ', st})
					default:
						cells = append(cells, styled{ch, st})
					}
				}
			}
		} else {
			for _, ch := range line {
				if ch == '\t' {
					ch = ' '
				}
				if ch != '\r' {
					cells = append(cells, styled{ch, screen.Plain})
				}
			}
		}
		if hasSel && focused && i >= sa.row && i <= sb.row {
			from, to := 0, len(cells)
			if i == sa.row {
				from = sa.col
			}
			if i == sb.row {
				to = sb.col
			}
			for j := from; j < to && j < len(cells); j++ {
				cells[j].st.Reverse = true
			}
		}
		if focused && i == e.cur.row {
			for len(cells) < e.cur.col {
				cells = append(cells, styled{' ', screen.Plain})
			}
			if ghost != "" {
				at := min(e.cur.col, len(cells))
				g := make([]styled, 0, len(ghost))
				for _, ch := range ghost {
					g = append(g, styled{ch, screen.Plain.D()})
				}
				cells = append(cells[:at], append(g, cells[at:]...)...)
			}
			if len(cells) == e.cur.col {
				cells = append(cells, styled{' ', screen.Plain})
			}
			cells[e.cur.col].st.Reverse = true
		}
		x := 0
		for j := e.left; j < len(cells) && x < w; j++ {
			x += b.Put(inner.X+x, inner.Y+i-e.top, w-x, string(cells[j].ch), cells[j].st)
		}
	}
}

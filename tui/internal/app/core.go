package app

import (
	"crypto/sha256"
	"encoding/json"
	"regexp"
	"strings"
	"sync"

	"github.com/tmctec/rustorm/tui/internal/rpc"
)

// Core is the TUI's view of rustorm-core: every call goes through
// `rustorm rpc`.
type Core struct {
	c *rpc.Client

	mu      sync.Mutex
	lexKey  [32]byte
	lexOut  [][]LexSpan
	compKey string
	compOut *Completion
}

// NewCore wraps a running rpc client.
func NewCore(c *rpc.Client) *Core { return &Core{c: c} }

// Client is the rpc client.
func (k *Core) Client() *rpc.Client { return k.c }

// FileEntry is one load-order entry: a loaded file or an unreadable one.
type FileEntry struct {
	Depth      int    `json:"depth"`
	Path       string `json:"path"`
	Loaded     *int   // index into the loaded files
	Unreadable string // the reason, when it cannot be read
}

func (f *FileEntry) UnmarshalJSON(b []byte) error {
	var raw struct {
		Depth int             `json:"depth"`
		Path  string          `json:"path"`
		State json.RawMessage `json:"state"`
	}
	if err := json.Unmarshal(b, &raw); err != nil {
		return err
	}
	f.Depth, f.Path = raw.Depth, raw.Path
	var st map[string]json.RawMessage
	if json.Unmarshal(raw.State, &st) == nil {
		if v, ok := st["loaded"]; ok {
			var i int
			json.Unmarshal(v, &i)
			f.Loaded = &i
		}
		if v, ok := st["unreadable"]; ok {
			var s string
			if json.Unmarshal(v, &s) != nil {
				s = strings.Trim(string(v), `"`)
			}
			f.Unreadable = s
		}
	} else {
		var s string
		json.Unmarshal(raw.State, &s)
		f.Unreadable = s
	}
	if f.Loaded == nil && f.Unreadable == "" {
		f.Unreadable = "cannot read"
	}
	return nil
}

// Loaded is the workspace as rpc load reports it.
type Loaded struct {
	Root     string      `json:"root"`
	Files    []FileEntry `json:"files"`
	Hosts    int         `json:"hosts"`
	Multi    bool        `json:"multi"`
	Warnings []string    `json:"warnings"`
}

// WSection is one section of one file.
type WSection struct {
	Name     string `json:"name"`
	File     string `json:"file"`
	Hosts    int    `json:"hosts"`
	CatchAll bool   `json:"catch_all"`
	Index    int    `json:"index"`
}

// Written is the result of a write: messages, warnings and files.
type Written struct {
	Messages []string `json:"messages"`
	Warnings []string `json:"warnings"`
	Files    []string `json:"files"`
}

// Text is the status text of a write: messages, then warnings.
func (w Written) Text() string {
	parts := append([]string{}, w.Messages...)
	for _, x := range w.Warnings {
		parts = append(parts, "Warning: "+x)
	}
	return strings.Join(parts, " ")
}

// Load reloads the workspace.
func (k *Core) Load() (Loaded, error) {
	var l Loaded
	err := k.c.Into("load", nil, &l)
	return l, err
}

// Rows is one row per host.
func (k *Core) Rows(multi bool) ([]Row, error) {
	var raw []rpcRow
	if err := k.c.Into("rows", nil, &raw); err != nil {
		return nil, err
	}
	out := make([]Row, len(raw))
	for i, r := range raw {
		out[i] = r.row(multi)
	}
	return out, nil
}

// Sections is every file's sections in load order.
func (k *Core) Sections() ([]WSection, error) {
	var s []WSection
	err := k.c.Into("sections", nil, &s)
	return s, err
}

// Write runs a write method.
func (k *Core) Write(method string, params map[string]any) (Written, error) {
	var w Written
	err := k.c.Into(method, params, &w)
	return w, err
}

// SettingRowJSON is one row of rpc settings.
type SettingRowJSON struct {
	Key       string   `json:"key"`
	Group     string   `json:"group"`
	Title     string   `json:"title"`
	Multi     bool     `json:"multi"`
	Value     string   `json:"value"`
	Inherited *string  `json:"inherited"`
	Choices   []string `json:"choices"`
	Typed     bool     `json:"typed"`
	Premade   *string  `json:"premade"`
}

// Settings is the settings form's rows of host name.
func (k *Core) Settings(name string) (string, []SettingRowJSON, error) {
	var out struct {
		Host string           `json:"host"`
		Rows []SettingRowJSON `json:"rows"`
	}
	err := k.c.Into("settings", map[string]any{"name": name}, &out)
	return out.Host, out.Rows, err
}

// CompleteSetting is the keywords Add setting offers for text.
func (k *Core) CompleteSetting(text string) []string {
	var out struct {
		Matches []string `json:"matches"`
	}
	if k.c.Into("complete", map[string]any{"text": text}, &out) != nil {
		return nil
	}
	return out.Matches
}

// Complete implements EditorCore.
func (k *Core) Complete(line string, col int) *Completion {
	key := line + "\x00" + string(rune(col))
	k.mu.Lock()
	if k.compKey == key {
		c := k.compOut
		k.mu.Unlock()
		return c
	}
	k.mu.Unlock()
	var out struct {
		Completion *Completion `json:"completion"`
	}
	if k.c.Into("complete", map[string]any{"line": line, "col": col}, &out) != nil {
		return nil
	}
	k.mu.Lock()
	k.compKey, k.compOut = key, out.Completion
	k.mu.Unlock()
	return out.Completion
}

// SwapValue implements EditorCore.
func (k *Core) SwapValue(line string, col int) *Swap {
	var out *Swap
	if k.c.Into("swap", map[string]any{"line": line, "col": col}, &out) != nil {
		return nil
	}
	return out
}

// Lex implements EditorCore; the last text's spans are kept.
func (k *Core) Lex(text string) [][]LexSpan {
	h := sha256.Sum256([]byte(text))
	k.mu.Lock()
	if h == k.lexKey && k.lexOut != nil {
		out := k.lexOut
		k.mu.Unlock()
		return out
	}
	k.mu.Unlock()
	var raw struct {
		Lines [][][]json.RawMessage `json:"lines"`
	}
	if k.c.Into("lex", map[string]any{"text": text}, &raw) != nil {
		return nil
	}
	out := make([][]LexSpan, len(raw.Lines))
	for i, l := range raw.Lines {
		for _, sp := range l {
			if len(sp) != 3 {
				continue
			}
			var s LexSpan
			json.Unmarshal(sp[0], &s.Start)
			json.Unmarshal(sp[1], &s.End)
			json.Unmarshal(sp[2], &s.Kind)
			out[i] = append(out[i], s)
		}
	}
	k.mu.Lock()
	k.lexKey, k.lexOut = h, out
	k.mu.Unlock()
	return out
}

// CheckText checks an editor buffer as the editor saves it: the problem
// and its 1-based line, or the normalized text.
func (k *Core) CheckText(text string) (problem string, line int, normalized string, err error) {
	var out struct {
		Problem *struct {
			Line    *int   `json:"line"`
			Message string `json:"message"`
		} `json:"problem"`
		Text *string `json:"text"`
	}
	if err = k.c.Into("check_text", map[string]any{"text": text}, &out); err != nil {
		return
	}
	if out.Problem != nil {
		problem = out.Problem.Message
		if out.Problem.Line != nil {
			line = *out.Problem.Line
		}
		return
	}
	if out.Text != nil {
		normalized = *out.Text
	}
	return
}

var (
	reExistsIn  = regexp.MustCompile(`^(.+) already exists in (.+)\. Use rustorm edit or rustorm set to modify it\.$`)
	reExists    = regexp.MustCompile(`^(.+) already exists\. Use rustorm edit or rustorm set to modify it\.$`)
	reAmbiguous = regexp.MustCompile(`^section (.+) exists in (.+)\. Say which with --file\.$`)
	reMissing   = regexp.MustCompile(`^(.+) does not exist\. Use rustorm add to create it\.$`)
)

// TUIError is a core error as the TUI shows it: a remedy naming a rustorm
// command becomes the TUI's key.
func TUIError(err error) string {
	msg := err.Error()
	if m := reExistsIn.FindStringSubmatch(msg); m != nil {
		return m[1] + " already exists in " + m[2] + ". Press e on " + m[1] + " to edit it."
	}
	if m := reExists.FindStringSubmatch(msg); m != nil {
		return m[1] + " already exists. Press e on " + m[1] + " to edit it."
	}
	if m := reAmbiguous.FindStringSubmatch(msg); m != nil {
		return "section " + m[1] + " exists in " + m[2] + ". Edit the file you mean in the editor (F)."
	}
	if m := reMissing.FindStringSubmatch(msg); m != nil {
		return m[1] + " does not exist. Press a to add it."
	}
	return msg
}

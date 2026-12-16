package app

import (
	"encoding/json"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
)

// Column is a host table column.
type Column int

// The columns; File shows only on a workspace of several files.
const (
	ColSection Column = iota
	ColHost
	ColUser
	ColHostName
	ColPort
	ColProxy
	ColJump
	ColFile
)

var (
	singleCols = []Column{ColSection, ColHost, ColUser, ColHostName, ColPort, ColProxy, ColJump}
	multiCols  = []Column{ColFile, ColSection, ColHost, ColUser, ColHostName, ColPort, ColProxy, ColJump}
)

// Shown is the columns in display order; key 1 is the first.
func Shown(multi bool) []Column {
	if multi {
		return multiCols
	}
	return singleCols
}

// FromDigit is the column for a digit key: 1..7, or 1..8 when multi.
func FromDigit(c rune, multi bool) (Column, bool) {
	cols := Shown(multi)
	d := int(c - '0')
	if c < '1' || c > '9' || d > len(cols) {
		return 0, false
	}
	return cols[d-1], true
}

// Title is the header text.
func (c Column) Title() string {
	return [...]string{"Section", "Host", "User", "HostName", "Port", "Proxy", "Jump", "File"}[c]
}

// Key is the name in the filter summary (section~bob).
func (c Column) Key() string {
	return [...]string{"section", "host", "user", "hostname", "port", "proxy", "jump", "file"}[c]
}

// Meta is a host's metadata comments (docs/cli.md, Host metadata).
type Meta struct {
	Note               []string `json:"note"`
	Location           *string  `json:"location"`
	PrivateKeyLocation *string  `json:"privateKeyLocation"`
	Other              *string  `json:"other"`
	Tags               []string `json:"tags"`
}

// Lines is every metadata value as text, for the global filter.
func (m Meta) Lines() []string {
	var out []string
	out = append(out, m.Note...)
	for _, p := range []*string{m.Location, m.PrivateKeyLocation, m.Other} {
		if p != nil {
			out = append(out, *p)
		}
	}
	if len(m.Tags) > 0 {
		out = append(out, strings.Join(m.Tags, ", "))
	}
	return out
}

// Row is one host as the table shows it.
type Row struct {
	Name      string
	Section   *string
	User      *string // the host's own User
	HostName  *string
	Port      *string // the host's own Port
	Proxy     *string
	Jump      *string
	Target    string  // name -> user@hostname:port, resolved as list does
	File      *string // file name; nil on a workspace of one file
	FileIndex int
	Path      string // absolute path of the file holding it
	Meta      Meta
	Text      string // the block verbatim
	Identity  string // first IdentityFile
}

type rpcRow struct {
	Name         string                     `json:"name"`
	File         string                     `json:"file"`
	FileIndex    int                        `json:"file_index"`
	Section      *string                    `json:"section"`
	HostName     *string                    `json:"hostname"`
	OwnUser      *string                    `json:"own_user"`
	OwnPort      *string                    `json:"own_port"`
	ProxyCommand *string                    `json:"proxy_command"`
	ProxyJump    *string                    `json:"proxy_jump"`
	Target       string                     `json:"target"`
	Text         *string                    `json:"text"`
	Meta         Meta                       `json:"meta"`
	Options      map[string]json.RawMessage `json:"options"`
}

func (r rpcRow) row(multi bool) Row {
	out := Row{
		Name: r.Name, Section: r.Section, User: r.OwnUser, HostName: r.HostName,
		Port: r.OwnPort, Proxy: r.ProxyCommand, Jump: r.ProxyJump, Target: r.Target,
		FileIndex: r.FileIndex, Path: r.File, Meta: r.Meta,
	}
	if r.Text != nil {
		out.Text = *r.Text
	}
	if multi {
		n := filepath.Base(r.File)
		out.File = &n
	}
	for k, v := range r.Options {
		if !strings.EqualFold(k, "IdentityFile") {
			continue
		}
		var s string
		var list []string
		if json.Unmarshal(v, &s) == nil {
			out.Identity = s
		} else if json.Unmarshal(v, &list) == nil && len(list) > 0 {
			out.Identity = list[0]
		}
	}
	return out
}

// MetaSummary is the metadata the status line shows for the selected
// host: location · tag, tag · first note line, or empty.
func (r *Row) MetaSummary() string {
	var parts []string
	if r.Meta.Location != nil {
		parts = append(parts, *r.Meta.Location)
	}
	if len(r.Meta.Tags) > 0 {
		parts = append(parts, strings.Join(r.Meta.Tags, ", "))
	}
	if len(r.Meta.Note) > 0 {
		parts = append(parts, r.Meta.Note[0])
	}
	return strings.Join(parts, " · ")
}

// Get is the value in column c, or nil when missing.
func (r *Row) Get(c Column) *string {
	switch c {
	case ColSection:
		return r.Section
	case ColHost:
		return &r.Name
	case ColUser:
		return r.User
	case ColHostName:
		return r.HostName
	case ColPort:
		return r.Port
	case ColProxy:
		return r.Proxy
	case ColJump:
		return r.Jump
	case ColFile:
		return r.File
	}
	return nil
}

// Sort is the active sort.
type Sort struct {
	Column    Column
	Ascending bool
}

func cmpText(a, b string) int {
	la, lb := strings.ToLower(a), strings.ToLower(b)
	if c := strings.Compare(la, lb); c != 0 {
		return c
	}
	return strings.Compare(a, b)
}

// Compare orders two rows: missing values last in both directions, ties
// by name.
func Compare(a, b *Row, s Sort) int {
	x, y := a.Get(s.Column), b.Get(s.Column)
	ord := 0
	switch {
	case x == nil && y == nil:
	case x == nil:
		ord = 1
	case y == nil:
		ord = -1
	default:
		p, e1 := strconv.ParseUint(*x, 10, 64)
		q, e2 := strconv.ParseUint(*y, 10, 64)
		if s.Column == ColPort && e1 == nil && e2 == nil {
			switch {
			case p < q:
				ord = -1
			case p > q:
				ord = 1
			}
		} else {
			ord = cmpText(*x, *y)
		}
		if !s.Ascending {
			ord = -ord
		}
	}
	if ord != 0 {
		return ord
	}
	return cmpText(a.Name, b.Name)
}

func sortRows(idx []int, rows []Row, s Sort) {
	sort.SliceStable(idx, func(i, j int) bool { return Compare(&rows[idx[i]], &rows[idx[j]], s) < 0 })
}

func containsCI(h, n string) bool {
	return strings.Contains(strings.ToLower(h), strings.ToLower(n))
}

// Filters is one filter per column plus a global one; non-empty filters
// AND together.
type Filters struct {
	Columns [8]string
	Global  string
}

// Get is the filter text of c.
func (f *Filters) Get(c Column) string { return f.Columns[c] }

// Empty is true when no filter is set.
func (f *Filters) Empty() bool {
	if f.Global != "" {
		return false
	}
	for _, c := range f.Columns {
		if c != "" {
			return false
		}
	}
	return true
}

// Matches is true when row passes every non-empty filter. The global
// filter also matches the host's metadata.
func (f *Filters) Matches(r *Row) bool {
	for _, c := range multiCols {
		ft := f.Get(c)
		if ft == "" {
			continue
		}
		v := r.Get(c)
		if v == nil || !containsCI(*v, ft) {
			return false
		}
	}
	if f.Global == "" {
		return true
	}
	for _, c := range multiCols {
		if v := r.Get(c); v != nil && containsCI(*v, f.Global) {
			return true
		}
	}
	for _, l := range r.Meta.Lines() {
		if containsCI(l, f.Global) {
			return true
		}
	}
	return false
}

// Describe is section~bob user~deploy any~x, or empty.
func (f *Filters) Describe() string {
	var parts []string
	for _, c := range multiCols {
		if t := f.Get(c); t != "" {
			parts = append(parts, c.Key()+"~"+t)
		}
	}
	if f.Global != "" {
		parts = append(parts, "any~"+f.Global)
	}
	return strings.Join(parts, " ")
}

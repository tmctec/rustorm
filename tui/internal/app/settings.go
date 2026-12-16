package app

import "strings"

// groupOrder is the form's group order (KeyGroup::ALL).
var groupOrder = []string{"Notes", "Connection", "Authentication", "Forwarding", "Proxy", "Multiplexing", "Advanced"}

func groupIndex(g string) int {
	for i, x := range groupOrder {
		if x == g {
			return i
		}
	}
	return len(groupOrder)
}

// SettingRow is one value line of the settings form.
type SettingRow struct {
	Key       string
	Group     string
	Title     string
	Multi     bool
	Value     string
	Original  string
	Inherited *string
	Choices   []string
	Typed     bool
	Premade   *string
	Added     bool
}

// Changed is true when the value differs from the loaded one.
func (r *SettingRow) Changed() bool {
	return strings.TrimSpace(r.Value) != strings.TrimSpace(r.Original)
}

// Filled is true when the row shows in the filled view.
func (r *SettingRow) Filled() bool {
	return r.Added || strings.TrimSpace(r.Original) != "" || strings.TrimSpace(r.Value) != ""
}

// SettingChange is one keyword's new values; empty unsets it.
type SettingChange struct {
	Key    string   `json:"key"`
	Values []string `json:"values"`
}

// SettingsForm is the open settings form of one host.
type SettingsForm struct {
	Host   string
	Rows   []SettingRow
	Focus  int // -1 on the Add setting row
	All    bool
	Adding string
	Fresh  bool
	Error  string
	core   *Core
}

func newSettingsForm(core *Core, host string, rows []SettingRowJSON) *SettingsForm {
	f := &SettingsForm{Host: host, Focus: -1, core: core}
	for _, r := range rows {
		f.Rows = append(f.Rows, SettingRow{
			Key: r.Key, Group: r.Group, Title: r.Title, Multi: r.Multi, Value: r.Value,
			Original: r.Value, Inherited: r.Inherited, Choices: r.Choices, Typed: r.Typed, Premade: r.Premade,
		})
	}
	if fr := f.filledRows(); len(fr) > 0 {
		f.Focus = fr[0]
	}
	return f
}

func (f *SettingsForm) filledRows() []int {
	var out []int
	for i := range f.Rows {
		if f.Rows[i].Filled() {
			out = append(out, i)
		}
	}
	return out
}

// Shown is the rows the view shows, in order.
func (f *SettingsForm) Shown() []int {
	var out []int
	for i := range f.Rows {
		if f.All || f.Rows[i].Filled() || i == f.Focus {
			out = append(out, i)
		}
	}
	return out
}

// Row is the focused row, nil on Add setting.
func (f *SettingsForm) Row() *SettingRow {
	if f.Focus < 0 {
		return nil
	}
	return &f.Rows[f.Focus]
}

func (f *SettingsForm) rowMut() *SettingRow {
	f.Error = ""
	return f.Row()
}

func (f *SettingsForm) position(shown []int) int {
	if f.Focus < 0 {
		return len(shown)
	}
	for p, i := range shown {
		if i == f.Focus {
			return p
		}
	}
	return 0
}

func (f *SettingsForm) setPosition(shown []int, p int) {
	if p >= 0 && p < len(shown) {
		f.Focus = shown[p]
	} else {
		f.Focus = -1
	}
	if f.Focus < 0 && f.All && len(shown) > 0 {
		f.Focus = shown[len(shown)-1]
	}
}

func (f *SettingsForm) moveBy(d int) {
	shown := f.Shown()
	last := len(shown)
	if f.All {
		last--
	}
	p := max(0, min(f.position(shown)+d, max(last, 0)))
	f.setPosition(shown, p)
}

func (f *SettingsForm) first() { f.setPosition(f.Shown(), 0) }

func (f *SettingsForm) last() {
	s := f.Shown()
	f.setPosition(s, len(s))
}

func (f *SettingsForm) toggle() {
	f.All = !f.All
	f.Adding = ""
	f.Fresh = false
	if f.All {
		if f.Focus < 0 {
			f.Focus = 0
		}
	} else if r := f.Row(); r != nil && !r.Filled() {
		f.Focus = -1
		if fr := f.filledRows(); len(fr) > 0 {
			f.Focus = fr[0]
		}
	}
}

func (f *SettingsForm) jumpGroup(forward bool) {
	shown := f.Shown()
	if f.Focus < 0 {
		if !forward && len(shown) > 0 {
			g := f.Rows[shown[len(shown)-1]].Group
			for _, j := range shown {
				if f.Rows[j].Group == g {
					f.Focus = j
					break
				}
			}
		}
		return
	}
	p := f.position(shown)
	g := f.Rows[f.Focus].Group
	at := groupIndex(g)
	var targets []string
	switch {
	case forward:
		if at+1 <= len(groupOrder) {
			targets = groupOrder[min(at+1, len(groupOrder)):]
		}
	case p > 0 && f.Rows[shown[p-1]].Group == g:
		targets = []string{g}
	default:
		for i := at - 1; i >= 0; i-- {
			targets = append(targets, groupOrder[i])
		}
	}
	for _, t := range targets {
		for _, i := range shown {
			if f.Rows[i].Group == t {
				f.Focus = i
				return
			}
		}
	}
	if forward && !f.All {
		f.Focus = -1
	}
}

func (f *SettingsForm) cycle(forward bool) {
	f.Fresh = false
	r := f.rowMut()
	if r == nil || r.Choices == nil {
		return
	}
	values := append([]string{""}, r.Choices...)
	at := 0
	for i, v := range values {
		if strings.EqualFold(v, strings.TrimSpace(r.Value)) {
			at = i
			break
		}
	}
	n := len(values)
	if forward {
		r.Value = values[(at+1)%n]
	} else {
		r.Value = values[(at+n-1)%n]
	}
}

func (f *SettingsForm) space() {
	r := f.Row()
	if r == nil {
		return
	}
	cycles := false
	if r.Choices != nil {
		v := strings.TrimSpace(r.Value)
		cycles = v == ""
		for _, c := range r.Choices {
			if strings.EqualFold(c, v) {
				cycles = true
			}
		}
	}
	if cycles {
		f.cycle(true)
	} else {
		f.typeChar(' ')
	}
}

func (f *SettingsForm) typeChar(c rune) {
	if f.Focus < 0 {
		if c != ' ' && c != '\t' && c != '\n' {
			f.Error = ""
			f.Adding += string(c)
		}
		return
	}
	fresh := f.Fresh
	f.Fresh = false
	if r := f.Row(); r != nil && r.Typed {
		r = f.rowMut()
		if fresh {
			r.Value = ""
		}
		r.Value += string(c)
	}
}

func (f *SettingsForm) backspace() {
	if f.Focus < 0 {
		if rs := []rune(f.Adding); len(rs) > 0 {
			f.Adding = string(rs[:len(rs)-1])
		}
		return
	}
	fresh := f.Fresh
	f.Fresh = false
	typed := f.Row().Typed
	r := f.rowMut()
	if typed && !fresh {
		if rs := []rune(r.Value); len(rs) > 0 {
			r.Value = string(rs[:len(rs)-1])
		}
	} else {
		r.Value = ""
	}
}

func (f *SettingsForm) clear() {
	f.Fresh = false
	if r := f.rowMut(); r != nil {
		r.Value = ""
	} else {
		f.Adding = ""
	}
}

// Matches is the keywords Add setting offers for its text, best first.
func (f *SettingsForm) Matches() []string {
	if f.core == nil || strings.TrimSpace(f.Adding) == "" {
		return nil
	}
	return f.core.CompleteSetting(f.Adding)
}

func (f *SettingsForm) addKey(key string) int {
	first := -1
	for i := range f.Rows {
		if strings.EqualFold(f.Rows[i].Key, key) {
			first = i
			break
		}
	}
	if first < 0 {
		return -1
	}
	if !f.Rows[first].Multi {
		if !f.Rows[first].Filled() {
			f.Rows[first].Added = true
		}
		return first
	}
	last := first
	for i := range f.Rows {
		if f.Rows[i].Key == f.Rows[first].Key {
			last = i
		}
	}
	if strings.TrimSpace(f.Rows[last].Value) != "" {
		f.growAt(last)
		last++
	}
	f.Rows[last].Added = true
	return last
}

func (f *SettingsForm) accept() {
	m := f.Matches()
	if len(m) == 0 {
		f.Error = "no matching keyword"
		return
	}
	i := f.addKey(m[0])
	if i < 0 {
		return
	}
	f.Adding = ""
	f.Error = ""
	f.Focus = i
	r := &f.Rows[i]
	if strings.TrimSpace(r.Value) == "" && r.Premade != nil {
		r.Value = *r.Premade
		f.Fresh = true
	}
}

func (f *SettingsForm) growAt(i int) {
	if !f.Rows[i].Multi {
		return
	}
	key := f.Rows[i].Key
	last := -1
	for j := range f.Rows {
		if f.Rows[j].Key == key {
			last = j
		}
	}
	if last < 0 || strings.TrimSpace(f.Rows[last].Value) == "" {
		return
	}
	blank := f.Rows[last]
	blank.Value, blank.Original, blank.Added = "", "", false
	f.Rows = append(f.Rows[:last+1], append([]SettingRow{blank}, f.Rows[last+1:]...)...)
}

func (f *SettingsForm) grow() {
	if f.Focus >= 0 {
		f.growAt(f.Focus)
	}
}

// Changes is one change per keyword whose values differ from the loaded
// ones. The core checks each value when it applies them.
func (f *SettingsForm) Changes() []SettingChange {
	var keys []string
	seen := map[string]bool{}
	for _, r := range f.Rows {
		if !seen[r.Key] {
			seen[r.Key] = true
			keys = append(keys, r.Key)
		}
	}
	var out []SettingChange
	for _, k := range keys {
		var vals, orig []string
		for _, r := range f.Rows {
			if r.Key != k {
				continue
			}
			if v := strings.TrimSpace(r.Value); v != "" {
				vals = append(vals, v)
			}
			if v := strings.TrimSpace(r.Original); v != "" {
				orig = append(orig, v)
			}
		}
		if strings.Join(vals, "\x00") == strings.Join(orig, "\x00") && len(vals) == len(orig) {
			continue
		}
		if vals == nil {
			vals = []string{}
		}
		out = append(out, SettingChange{Key: k, Values: vals})
	}
	return out
}

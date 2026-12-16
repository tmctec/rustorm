package app

// The settings form. Catalog cases: tf-1 .. tf-15
// (in the all view), fv-1 .. fv-14.

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/tmctec/rustorm/tui/internal/rpc"
)

const setLab = `# my ssh config
Host *
    User fallback
    ServerAliveInterval 60

# the lab box
Host lab
    # keep this comment
    HostName lab.example.com
    Compression yes
    LocalForward 8080 localhost:80

Host other
    HostName other.example.com
`

// setCore is text after the core's apply_settings on lab, through rpc on a
// scratch copy.
func setCore(t *testing.T, text string, changes []SettingChange) string {
	t.Helper()
	f := newFixture(t, text)
	c, err := rpc.Start(rpc.Options{Bin: rustormBin(t), Config: f.Path, NoBackup: true, Env: testEnv("")})
	if err != nil {
		t.Fatal(err)
	}
	defer func() { c.Close(); c.Wait() }()
	if _, err := c.Call("apply_settings", map[string]any{"name": "lab", "changes": changes}); err != nil {
		t.Fatal(err)
	}
	return f.read(t)
}

func setOne(k, v string) SettingChange { return SettingChange{Key: k, Values: []string{v}} }
func unsetOne(k string) SettingChange  { return SettingChange{Key: k, Values: []string{}} }

func setRow(t *testing.T, a *App) (string, string) {
	t.Helper()
	k, v, ok := a.SettingsRow()
	if !ok {
		t.Fatal("settings form is not open")
	}
	return k, v
}

func setValue(t *testing.T, a *App) string {
	t.Helper()
	_, v := setRow(t, a)
	return v
}

func setIsRow(t *testing.T, a *App, key, value string) {
	t.Helper()
	k, v := setRow(t, a)
	if k != key || v != value {
		t.Fatalf("row is (%q, %q), want (%q, %q)", k, v, key, value)
	}
}

func setClosed(t *testing.T, a *App) {
	t.Helper()
	if _, _, ok := a.SettingsRow(); ok {
		t.Fatal("settings form is still open")
	}
}

// setOpenFilled opens the settings form on host, in the filled view.
func setOpenFilled(t *testing.T, a *App, host string) {
	t.Helper()
	selectHost(t, a, host)
	press(a, "enter")
	if _, _, ok := a.SettingsRow(); !ok {
		t.Fatal("form did not open")
	}
	contains(t, scr(a), "Settings "+host+" (filled)")
}

// setOpen opens the settings form on host and switches to the all view.
func setOpen(t *testing.T, a *App, host string) {
	t.Helper()
	setOpenFilled(t, a, host)
	press(a, "ctrl+t")
	contains(t, scr(a), "Settings "+host+" (all)")
}

// setGoto moves the form's focus to the nth row of key.
func setGoto(t *testing.T, a *App, key string, nth int) {
	t.Helper()
	press(a, "home")
	seen := 0
	for i := 0; i < 400; i++ {
		if k, _ := setRow(t, a); k == key {
			if seen == nth {
				return
			}
			seen++
		}
		press(a, "down")
	}
	t.Fatalf("no row %d of %s", nth, key)
}

func setMessage(t *testing.T, a *App, want string) {
	t.Helper()
	eq(t, a.Message(), want)
}

func Test_tf_1_enter_opens_the_grouped_prefilled_form(t *testing.T) {
	a := newFixture(t, setLab).app(t)
	setOpen(t, a, "lab")
	s := scr(a)
	contains(t, s, "Settings lab")
	contains(t, s, "── Connection")
	setGoto(t, a, "HostName", 0)
	eq(t, setValue(t, a), "lab.example.com")
	setGoto(t, a, "LocalForward", 0)
	eq(t, setValue(t, a), "8080 localhost:80")
	setGoto(t, a, "Compression", 0)
	s = scr(a)
	contains(t, s, "(fallback from Host *)")
	for _, g := range []string{"Authentication", "Forwarding"} {
		if !strings.Contains(s, g) {
			k := "IdentityFile"
			if g == "Forwarding" {
				k = "ForwardAgent"
			}
			setGoto(t, a, k, 0)
			contains(t, scr(a), g)
		}
	}
	setGoto(t, a, "ProxyCommand", 0)
	contains(t, scr(a), "── Proxy")
	setGoto(t, a, "ControlMaster", 0)
	contains(t, scr(a), "── Multiplexing")
}

func Test_tf_2_and_12_toggle_writes_through_the_core(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "ForwardAgent", 0)
	press(a, "space")
	eq(t, setValue(t, a), "yes")
	press(a, "space")
	eq(t, setValue(t, a), "no")
	press(a, "enter")
	setClosed(t, a)
	eq(t, f.read(t), setCore(t, setLab, []SettingChange{setOne("ForwardAgent", "no")}))
	contains(t, f.read(t), "    # keep this comment\n    HostName lab.example.com\n    Compression yes\n")
	b, ok := f.backup()
	eq(t, ok, true)
	eq(t, b, setLab)
	setMessage(t, a, "✔ lab updated.")
}

func Test_tf_3_choice_cycles_to_auto(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "ControlMaster", 0)
	for i := 0; i < 4; i++ {
		press(a, "right")
	}
	eq(t, setValue(t, a), "auto")
	press(a, "left")
	eq(t, setValue(t, a), "ask")
	press(a, "right")
	press(a, "enter")
	contains(t, f.read(t), "    ControlMaster auto\n")
}

func Test_tf_4_bad_port_is_refused(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "Port", 0)
	typ(a, "abc")
	press(a, "enter")
	setIsRow(t, a, "Port", "abc")
	contains(t, scr(a), "Error: Port must be a port from 1 to 65535.")
	eq(t, f.read(t), setLab)
	_, ok := f.backup()
	eq(t, ok, false)
}

func Test_tf_5_clear_or_cycle_unsets(t *testing.T) {
	expected := setCore(t, setLab, []SettingChange{unsetOne("Compression")})
	for _, how := range []string{"ctrl-u", "cycle"} {
		f := newFixture(t, setLab)
		a := f.app(t)
		setOpen(t, a, "lab")
		setGoto(t, a, "Compression", 0)
		eq(t, setValue(t, a), "yes")
		if how == "ctrl-u" {
			press(a, "ctrl+u")
		} else {
			press(a, "left")
		}
		eq(t, setValue(t, a), "")
		press(a, "enter")
		eq(t, f.read(t), expected)
	}
}

func Test_tf_6_multi_valued_key_gains_a_row(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "LocalForward", 1)
	eq(t, setValue(t, a), "")
	typ(a, "8443 localhost:443")
	// A new empty row follows the filled one.
	setGoto(t, a, "LocalForward", 2)
	eq(t, setValue(t, a), "")
	press(a, "enter")
	contains(t, f.read(t), "    LocalForward 8080 localhost:80\n    LocalForward 8443 localhost:443\n")
}

func Test_tf_7_free_text_is_verbatim(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "ProxyCommand", 0)
	typ(a, "ssh -W %h:%p jump")
	press(a, "enter")
	contains(t, f.read(t), "    ProxyCommand ssh -W %h:%p jump\n")
}

func Test_tf_8_escape_writes_nothing(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "User", 0)
	typ(a, "someone")
	press(a, "esc")
	setClosed(t, a)
	eq(t, f.read(t), setLab)
	_, ok := f.backup()
	eq(t, ok, false)
	setMessage(t, a, "Cancelled.")
}

func Test_tf_9_unchanged_submit_writes_nothing(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "ForwardAgent", 0)
	press(a, "space")
	press(a, "left")
	eq(t, setValue(t, a), "")
	press(a, "enter")
	setMessage(t, a, "No changes.")
	eq(t, f.read(t), setLab)
	_, ok := f.backup()
	eq(t, ok, false)
}

func Test_tf_10_included_host_writes_its_own_file(t *testing.T) {
	dir := t.TempDir()
	d := filepath.Join(dir, "config.d")
	if err := os.Mkdir(d, 0o700); err != nil {
		t.Fatal(err)
	}
	root := filepath.Join(dir, "config")
	rootText := "Include " + d + "/*\n\nHost github\n    User git\n"
	os.WriteFile(root, []byte(rootText), 0o600)
	ranch := filepath.Join(d, "ranch")
	os.WriteFile(ranch, []byte("Host ranch-nas\n    HostName nas.ranch.lan\n"), 0o600)
	a := openApp(t, root, "", FullTheme())
	setOpen(t, a, "ranch-nas")
	setGoto(t, a, "ForwardAgent", 0)
	press(a, "space")
	press(a, "enter")
	got, _ := os.ReadFile(ranch)
	eq(t, string(got), "Host ranch-nas\n    HostName nas.ranch.lan\n    ForwardAgent yes\n")
	got, _ = os.ReadFile(root)
	eq(t, string(got), rootText)
	contains(t, a.Message(), "ranch")
}

func Test_tf_11_editor_guard(t *testing.T) {
	a := newFixture(t, setLab).app(t)
	press(a, "tab")
	eq(t, a.Focus(), FocusEditor)
	typ(a, "# edit\n")
	press(a, "esc")
	selectHost(t, a, "lab")
	press(a, "enter")
	setClosed(t, a)
	setMessage(t, a, "Error: Save or discard the editor's changes first.")
}

func Test_tf_13_e_opens_the_quick_form(t *testing.T) {
	a := newFixture(t, setLab).app(t)
	selectHost(t, a, "lab")
	press(a, "e")
	setClosed(t, a)
	contains(t, scr(a), "Edit host lab")
}

func Test_tf_14_inherited_key_gets_its_own_line(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "User", 0)
	eq(t, setValue(t, a), "")
	typ(a, "me")
	press(a, "enter")
	text := f.read(t)
	contains(t, text, "Host *\n    User fallback\n")
	eq(t, text, setCore(t, setLab, []SettingChange{setOne("User", "me")}))
}

func Test_tf_15_editor_shows_the_updated_block(t *testing.T) {
	a := newFixture(t, setLab).app(t)
	setOpen(t, a, "lab")
	setGoto(t, a, "ForwardAgent", 0)
	press(a, "space")
	press(a, "enter")
	contains(t, a.EditorText(), "    ForwardAgent yes\n")
	line := -1
	for i, l := range splitLines(a.EditorText()) {
		if l == "Host lab" {
			line = i
			break
		}
	}
	r, c := a.EditorCursor()
	eq(t, r, line)
	eq(t, c, 0)
}

const setFive = `Host *
    User fallback

Host five
    HostName five.example.com
    User deploy
    Port 2222
    IdentityFile ~/.ssh/five
    Compression yes

Host other
    HostName other.example.com
`

// setFormLines is the form's drawn lines between its title and its help
// line, trimmed.
func setFormLines(t *testing.T, a *App) []string {
	t.Helper()
	all := draw(a).Lines()
	start, end := -1, -1
	for i, l := range all {
		if start < 0 && strings.Contains(l, "[Settings ") {
			start = i
		}
		if strings.Contains(l, "Enter: save") {
			end = i
		}
	}
	if start < 0 || end < 0 {
		t.Fatalf("no settings form:\n%s", strings.Join(all, "\n"))
	}
	chars := []rune(all[start])
	left, right := -1, -1
	for i, c := range chars {
		if c == '╔' && left < 0 {
			left = i
		}
		if c == '╗' {
			right = i
		}
	}
	var out []string
	for _, l := range all[start+1 : end] {
		rs := []rune(l)
		row := string(rs[min(left+1, len(rs)):min(right, len(rs))])
		if row = strings.TrimSpace(row); row != "" {
			out = append(out, row)
		}
	}
	return out
}

// setFormKeys is the keywords (and group headings) the form draws.
func setFormKeys(t *testing.T, a *App) []string {
	t.Helper()
	var out []string
	for _, l := range setFormLines(t, a) {
		l = strings.TrimLeft(l, ">* ")
		var w string
		switch {
		case strings.HasPrefix(l, "── "):
			w = "── " + strings.TrimSpace(strings.TrimPrefix(l, "── "))
		case strings.HasPrefix(l, "Add setting"):
			w = "Add setting"
		default:
			f := strings.Fields(l)
			if len(f) == 0 {
				continue
			}
			w = f[0]
		}
		if !strings.HasPrefix(w, "Error") {
			out = append(out, w)
		}
	}
	return out
}

func setAdd(t *testing.T, a *App, text string) {
	t.Helper()
	press(a, "end")
	k, _ := setRow(t, a)
	eq(t, k, "Add setting")
	typ(a, text)
}

func hasKey(keys []string, k string) bool {
	for _, x := range keys {
		if x == k {
			return true
		}
	}
	return false
}

func Test_fv_1_opens_in_filled_view(t *testing.T) {
	a := newFixture(t, setFive).app(t)
	setOpenFilled(t, a, "five")
	eqs(t, setFormKeys(t, a), []string{"── Connection", "Compression", "HostName", "Port", "User", "── Authentication", "IdentityFile", "Add setting"})
	setIsRow(t, a, "Compression", "yes")
	contains(t, scr(a), "Ctrl-T")
}

func Test_fv_2_ctrl_t_toggles_and_keeps_edits(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpenFilled(t, a, "five")
	press(a, "ctrl+t")
	contains(t, scr(a), "Settings five (all)")
	setGoto(t, a, "ForwardAgent", 0)
	press(a, "space")
	eq(t, setValue(t, a), "yes")
	press(a, "ctrl+t")
	contains(t, scr(a), "Settings five (filled)")
	keys := setFormKeys(t, a)
	if !hasKey(keys, "ForwardAgent") || hasKey(keys, "ProxyJump") || len(keys) != 10 {
		t.Fatalf("%q", keys)
	}
	press(a, "enter")
	contains(t, f.read(t), "    ForwardAgent yes\n")
}

func Test_fv_3_all_view_has_no_add_row(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpen(t, a, "five")
	press(a, "end")
	if k, _ := setRow(t, a); k == "Add setting" {
		t.Fatal("End reached Add setting in the all view")
	}
	notContains(t, scr(a), "Add setting")
	setGoto(t, a, "Tag", 0)
	typ(a, "lab")
	setIsRow(t, a, "Tag", "lab")
	press(a, "enter")
	contains(t, f.read(t), "    Tag lab\n")
}

func Test_fv_4_add_setting_hostkeyalias(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpenFilled(t, a, "five")
	setAdd(t, a, "hostk")
	contains(t, scr(a), "hostk▏eyAlias")
	press(a, "tab")
	setIsRow(t, a, "HostKeyAlias", "")
	typ(a, "alias1")
	if keys := setFormKeys(t, a); !hasKey(keys, "HostKeyAlias") {
		t.Fatalf("%q", keys)
	}
	press(a, "enter")
	contains(t, f.read(t), "    HostKeyAlias alias1\n")
}

func Test_fv_5_add_setting_choice_cycles(t *testing.T) {
	a := newFixture(t, setFive).app(t)
	setOpenFilled(t, a, "five")
	setAdd(t, a, "stricth")
	press(a, "tab")
	setIsRow(t, a, "StrictHostKeyChecking", "yes")
	press(a, "space")
	eq(t, setValue(t, a), "no")
	press(a, "space")
	eq(t, setValue(t, a), "ask")
}

func Test_fv_6_first_prefix_match_wins(t *testing.T) {
	a := newFixture(t, setFive).app(t)
	setOpenFilled(t, a, "five")
	setAdd(t, a, "forward")
	s := scr(a)
	contains(t, s, "forward▏Agent")
	contains(t, s, "also: ForwardX11, ForwardX11Timeout, ForwardX11Trusted")
	typ(a, "x11t")
	s = scr(a)
	contains(t, s, "forwardx11t▏imeout")
	contains(t, s, "also: ForwardX11Trusted")
	press(a, "tab")
	setIsRow(t, a, "ForwardX11Timeout", "")
}

func Test_fv_7_no_match_adds_nothing(t *testing.T) {
	a := newFixture(t, setFive).app(t)
	setOpenFilled(t, a, "five")
	before := setFormKeys(t, a)
	setAdd(t, a, "zzz")
	contains(t, scr(a), "no matching keyword")
	press(a, "tab")
	setIsRow(t, a, "Add setting", "zzz")
	contains(t, scr(a), "no matching keyword")
	eqs(t, setFormKeys(t, a), before)
}

func Test_fv_8_existing_key_is_focused_not_duplicated(t *testing.T) {
	a := newFixture(t, setFive).app(t)
	setOpenFilled(t, a, "five")
	before := setFormKeys(t, a)
	setAdd(t, a, "user")
	press(a, "tab")
	setIsRow(t, a, "User", "deploy")
	eq(t, a.SettingsValueSelected(), false)
	eqs(t, setFormKeys(t, a), before)
}

func Test_fv_9_repeatable_key_gains_a_row(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpenFilled(t, a, "five")
	setAdd(t, a, "identityf")
	press(a, "tab")
	setIsRow(t, a, "IdentityFile", "~/.ssh/id_ed25519")
	eq(t, a.SettingsValueSelected(), true)
	keys := setFormKeys(t, a)
	at := -1
	for i, k := range keys {
		if k == "IdentityFile" {
			at = i
			break
		}
	}
	if at < 0 || at+1 >= len(keys) || keys[at+1] != "IdentityFile" {
		t.Fatalf("%q", keys)
	}
	typ(a, "~/.ssh/other")
	eq(t, setValue(t, a), "~/.ssh/other")
	press(a, "enter")
	contains(t, f.read(t), "    IdentityFile ~/.ssh/five\n    IdentityFile ~/.ssh/other\n")
}

func Test_fv_10_cleared_row_stays_visible(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpenFilled(t, a, "five")
	before := setFormKeys(t, a)
	setGoto(t, a, "Port", 0)
	press(a, "ctrl+u")
	eq(t, setValue(t, a), "")
	press(a, "down")
	eqs(t, setFormKeys(t, a), before)
	port := ""
	for _, l := range setFormLines(t, a) {
		if strings.Contains(l, "Port") {
			port = l
			break
		}
	}
	if !strings.HasPrefix(port, "* Port") {
		t.Fatalf("%q", port)
	}
	press(a, "esc")
	eq(t, f.read(t), setFive)
	setOpenFilled(t, a, "five")
	setGoto(t, a, "Port", 0)
	eq(t, setValue(t, a), "2222")
}

func Test_fv_11_esc_clears_then_cancels(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpenFilled(t, a, "five")
	setAdd(t, a, "hostk")
	press(a, "esc")
	setIsRow(t, a, "Add setting", "")
	press(a, "esc")
	setClosed(t, a)
	setMessage(t, a, "Cancelled.")
	eq(t, f.read(t), setFive)
}

func Test_fv_12_added_key_then_escape_writes_nothing(t *testing.T) {
	f := newFixture(t, setFive)
	a := f.app(t)
	setOpenFilled(t, a, "five")
	setAdd(t, a, "hostk")
	press(a, "tab")
	typ(a, "alias1")
	press(a, "esc")
	press(a, "esc")
	setClosed(t, a)
	eq(t, f.read(t), setFive)
	_, ok := f.backup()
	eq(t, ok, false)
}

func Test_fv_13_filled_is_the_default_every_time(t *testing.T) {
	a := newFixture(t, setFive).app(t)
	setOpen(t, a, "five")
	press(a, "esc")
	setOpenFilled(t, a, "five")
	eq(t, len(setFormKeys(t, a)), 8)
}

func Test_fv_14_premade_value_prefilled_and_selected(t *testing.T) {
	f := newFixture(t, setLab)
	a := f.app(t)
	setOpenFilled(t, a, "lab")
	setAdd(t, a, "port")
	press(a, "tab")
	setIsRow(t, a, "Port", "22")
	eq(t, a.SettingsValueSelected(), true)
	b := draw(a)
	all := b.Lines()
	y := -1
	for i, l := range all {
		if strings.Contains(l, "> Port") {
			y = i
			break
		}
	}
	if y < 0 {
		t.Fatal("no > Port row")
	}
	x := len([]rune(all[y][:strings.Index(all[y], "22")]))
	eq(t, b.At(x, y).St.Reverse, true)
	typ(a, "2200")
	eq(t, setValue(t, a), "2200")
	eq(t, a.SettingsValueSelected(), false)
	press(a, "enter")
	contains(t, f.read(t), "    Port 2200\n")
}

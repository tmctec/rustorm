package app

import "strings"

// Key is one key press, named as Bubble Tea names it: "a", "A", "space",
// "enter", "ctrl+s", "shift+tab". Char is the typed character, 0 for a
// named key.
type Key struct {
	Name string
	Char rune
	Ctrl bool
	Alt  bool
}

// K parses a Bubble Tea key name.
func K(name string) Key {
	k := Key{Name: name}
	k.Ctrl = strings.HasPrefix(name, "ctrl+")
	k.Alt = strings.HasPrefix(name, "alt+") || strings.Contains(name, "+alt+")
	if name == "space" {
		k.Char = ' '
		return k
	}
	if rs := []rune(name); len(rs) == 1 {
		k.Char = rs[0]
	}
	return k
}

// is reports whether k is one of names.
func (k Key) is(names ...string) bool {
	for _, n := range names {
		if k.Name == n {
			return true
		}
	}
	return false
}

// ch is the typed character without modifiers, 0 otherwise.
func (k Key) ch() rune {
	if k.Ctrl || k.Alt {
		return 0
	}
	return k.Char
}

// Keys parses text into one key per character, "\n" as Enter.
func Keys(text string) []Key {
	var out []Key
	for _, r := range text {
		switch r {
		case '\n':
			out = append(out, K("enter"))
		case ' ':
			out = append(out, K("space"))
		default:
			out = append(out, K(string(r)))
		}
	}
	return out
}

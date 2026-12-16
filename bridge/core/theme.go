package core

// VS Code colour themes, read from an extension or a theme file. Only the window colours matter
// here: what a chat app would do with syntax colours is nothing.

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"path"
	"regexp"
	"strings"
)

// Theme is a VS Code colour theme as the app keeps it.
type Theme struct {
	ID     string            `json:"id"`
	Name   string            `json:"name"`
	Dark   bool              `json:"dark"`
	Colors map[string]string `json:"colors"`
}

// ErrNoThemes says an extension or file holds no colour theme.
var ErrNoThemes = errors.New("no color themes in it")

// Files are the contents read so far, by path. An empty one isn't there.
type Files map[string][]byte

// MissingFiles names files to read before the themes can be.
type MissingFiles []string

func (m MissingFiles) Error() string { return "not read yet: " + strings.Join(m, ", ") }

var errNoFile = errors.New("file not found")

func (f Files) read(p string) ([]byte, error) {
	raw, ok := f[p]
	if !ok {
		return nil, MissingFiles{p}
	}
	if len(raw) == 0 {
		return nil, fmt.Errorf("%s: %w", path.Base(p), errNoFile)
	}
	return raw, nil
}

var extensionID = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9_-]*\.[A-Za-z0-9][A-Za-z0-9_.-]*$`)

// ExtensionID finds the extension a text names: "publisher.name", or a link to its page in the
// VS Code Marketplace or Open VSX. It is "" when the text is a plain search.
func ExtensionID(s string) string {
	s = strings.TrimSpace(s)
	if u, err := url.Parse(s); err == nil && u.Scheme != "" {
		switch {
		case u.Scheme == "vscode":
			s = strings.TrimPrefix(u.Opaque+u.Path, "extension/")
		case u.Query().Get("itemName") != "":
			s = u.Query().Get("itemName")
		default:
			p := strings.Split(strings.Trim(u.Path, "/"), "/")
			if len(p) < 3 || p[0] != "extension" {
				return ""
			}
			s = p[1] + "." + p[2]
		}
	}
	if !extensionID.MatchString(s) {
		return ""
	}
	return s
}

// IsIconPack guesses from its name that an extension in the themes category only has icons.
func IsIconPack(name string) bool {
	n := strings.ToLower(name)
	return strings.Contains(n, "icon") && !strings.Contains(strings.ReplaceAll(n, "icon theme", ""), "theme")
}

// ExtensionThemes reads every colour theme of the extension whose folder holds `files`. A theme
// that can't be read is skipped while another can. MissingFiles asks for more files.
func ExtensionThemes(files Files) ([]Theme, error) {
	raw, err := files.read("package.json")
	if err != nil {
		return nil, err
	}
	var m struct {
		Name, Publisher string
		Contributes     struct {
			Themes []struct{ Label, UITheme, Path string }
		}
	}
	if err := json.Unmarshal(plainJSON(raw), &m); err != nil {
		return nil, fmt.Errorf("package.json: %w", err)
	}
	words := map[string]any{}
	var missing MissingFiles
	if raw, err := files.read("package.nls.json"); err == nil {
		_ = json.Unmarshal(plainJSON(raw), &words)
	} else {
		errors.As(err, &missing)
	}
	var out []Theme
	var firstErr error
	for _, c := range m.Contributes.Themes {
		t, err := readTheme(files, c.Path)
		var more MissingFiles
		if errors.As(err, &more) {
			missing = append(missing, more...)
			continue
		}
		if err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		if label := translate(c.Label, words); label != "" {
			t.Name = label
		}
		if t.Name == "" {
			t.Name = baseName(c.Path)
		}
		if c.UITheme != "" {
			t.Dark = c.UITheme != "vs" && c.UITheme != "hc-light"
		}
		t.ID = m.Publisher + "." + m.Name + "/" + t.Name
		out = append(out, t)
	}
	if len(missing) > 0 {
		return nil, missing
	}
	if len(out) > 0 {
		return out, nil
	}
	if firstErr != nil {
		return nil, firstErr
	}
	return nil, ErrNoThemes
}

// FileTheme reads one theme file, such as a theme exported from VS Code.
func FileTheme(files Files, file string) (Theme, error) {
	t, err := readTheme(files, file)
	if err != nil {
		return t, err
	}
	if t.Name == "" {
		t.Name = baseName(file)
	}
	t.ID = "file/" + t.Name
	return t, nil
}

func baseName(file string) string {
	b := strings.TrimSuffix(path.Base(file), path.Ext(file))
	return strings.TrimSuffix(b, "-color-theme")
}

// translate looks up a label such as "%themeLabel%" in package.nls.json.
func translate(label string, words map[string]any) string {
	key, ok := strings.CutPrefix(label, "%")
	if !ok || !strings.HasSuffix(key, "%") {
		return label
	}
	switch v := words[strings.TrimSuffix(key, "%")].(type) {
	case string:
		return v
	case map[string]any:
		s, _ := v["message"].(string)
		return s
	}
	return ""
}

type themeFile struct {
	Name        string
	Type        string
	Include     string
	Colors      map[string]any
	TokenColors json.RawMessage
}

// readTheme reads a theme file with what it includes. Its own colours win.
func readTheme(files Files, file string) (Theme, error) {
	t := Theme{Dark: true, Colors: map[string]string{}}
	seen := map[string]bool{}
	for next := path.Clean(file); ; {
		if seen[next] || len(seen) == 8 {
			break
		}
		seen[next] = true
		raw, err := files.read(next)
		if err != nil {
			return t, err
		}
		var f themeFile
		if err := json.Unmarshal(plainJSON(raw), &f); err != nil {
			return t, fmt.Errorf("%s: %w", path.Base(next), err)
		}
		if len(seen) == 1 {
			t.Name = f.Name
			t.Dark = f.Type != "light" && f.Type != "hcLight"
		}
		for k, v := range f.Colors {
			if s, ok := v.(string); ok && t.Colors[k] == "" {
				t.Colors[k] = s
			}
		}
		// Older themes name the editor's colours in a rule that has no scope.
		for k, v := range globalColors(f.TokenColors) {
			if t.Colors[k] == "" {
				t.Colors[k] = v
			}
		}
		if f.Include == "" {
			break
		}
		next = path.Join(path.Dir(next), f.Include)
	}
	if len(t.Colors) == 0 {
		return t, ErrNoThemes
	}
	return t, nil
}

func globalColors(tokens json.RawMessage) map[string]string {
	var rules []struct {
		Scope    any
		Settings struct{ Background, Foreground string }
	}
	out := map[string]string{}
	if json.Unmarshal(tokens, &rules) != nil {
		return out // a path to a TextMate file, or nothing
	}
	for _, r := range rules {
		if r.Scope != nil {
			continue
		}
		if r.Settings.Background != "" {
			out["editor.background"] = r.Settings.Background
		}
		if r.Settings.Foreground != "" {
			out["editor.foreground"] = r.Settings.Foreground
		}
	}
	return out
}

// plainJSON turns the JSON with comments that VS Code reads into plain JSON: it drops comments,
// commas before a closing bracket, and a byte order mark.
func plainJSON(src []byte) []byte {
	src = []byte(strings.TrimPrefix(string(src), "\ufeff"))
	out := make([]byte, 0, len(src))
	for i := 0; i < len(src); i++ {
		switch c := src[i]; {
		case c == '"':
			start := i
			for i++; i < len(src) && src[i] != '"'; i++ {
				if src[i] == '\\' {
					i++
				}
			}
			out = append(out, src[start:min(i+1, len(src))]...)
		case c == '/' && i+1 < len(src) && src[i+1] == '/':
			for i < len(src) && src[i] != '\n' {
				i++
			}
		case c == '/' && i+1 < len(src) && src[i+1] == '*':
			for i += 2; i+1 < len(src) && !(src[i] == '*' && src[i+1] == '/'); i++ {
			}
			i++
		case c == '}' || c == ']':
			j := len(out)
			for j > 0 && strings.IndexByte(" \t\r\n", out[j-1]) >= 0 {
				j--
			}
			if j > 0 && out[j-1] == ',' {
				out = append(out[:j-1], out[j:]...)
			}
			out = append(out, c)
		default:
			out = append(out, c)
		}
	}
	return out
}

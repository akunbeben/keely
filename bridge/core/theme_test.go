package core

import (
	"errors"
	"reflect"
	"testing"
)

// load answers MissingFiles from `disk`, as the bridge does from a folder.
func load[T any](disk map[string]string, parse func(Files) (T, error)) (T, error) {
	files := Files{}
	for {
		got, err := parse(files)
		var missing MissingFiles
		if !errors.As(err, &missing) {
			return got, err
		}
		for _, m := range missing {
			files[m] = []byte(disk[m])
		}
	}
}

func file(name string) func(Files) (Theme, error) {
	return func(f Files) (Theme, error) { return FileTheme(f, name) }
}

func TestExtensionID(t *testing.T) {
	for in, want := range map[string]string{
		" dracula-theme.theme-dracula ": "dracula-theme.theme-dracula",
		"https://marketplace.visualstudio.com/items?itemName=GitHub.github-vscode-theme": "GitHub.github-vscode-theme",
		"https://open-vsx.org/extension/enkia/tokyo-night":                               "enkia.tokyo-night",
		"vscode:extension/enkia.tokyo-night":                                             "enkia.tokyo-night",
		"tokyo night":                                                                    "",
		"dracula":                                                                        "",
		"../../etc.passwd":                                                               "",
		"https://example.com/a/b/c":                                                      "",
		"https://x.y/?itemName=a/../b":                                                   "",
	} {
		if got := ExtensionID(in); got != want {
			t.Errorf("%q: got %q, want %q", in, got, want)
		}
	}
}

func TestExtensionThemes(t *testing.T) {
	got, err := load(map[string]string{
		"package.json": `{"name": "t", "publisher": "p", "contributes": {"themes": [
			{"label": "%dark%", "uiTheme": "vs-dark", "path": "./themes/dark.json"},
			{"label": "Light", "uiTheme": "vs", "path": "themes/light.json"},
			{"label": "Gone", "path": "themes/gone.json"}]}}`,
		"package.nls.json": `{"dark": "Night"}`,
		"themes/dark.json": "\ufeff" + `{
			// a comment, and "quotes" in it
			"include": "./base.json",
			"colors": {"editor.background": "#111111", "link": "https://x/*y*/", /* gone */ "x": null,},
		}`,
		"themes/base.json":  `{"colors": {"editor.background": "#222222", "sideBar.background": "#333333"}}`,
		"themes/light.json": `{"tokenColors": [{"settings": {"background": "#ffffff"}}, {"scope": "a", "settings": {"foreground": "#ff0000"}}]}`,
	}, ExtensionThemes)
	want := []Theme{
		{ID: "p.t/Night", Name: "Night", Dark: true, Colors: map[string]string{"editor.background": "#111111", "link": "https://x/*y*/", "sideBar.background": "#333333"}},
		{ID: "p.t/Light", Name: "Light", Colors: map[string]string{"editor.background": "#ffffff"}},
	}
	if err != nil || !reflect.DeepEqual(got, want) {
		t.Errorf("got %+v, %v", got, err)
	}
	_, err = load(map[string]string{"package.json": `{"contributes": {"iconThemes": []}}`}, ExtensionThemes)
	if !errors.Is(err, ErrNoThemes) {
		t.Errorf("an icon pack: %v", err)
	}
}

func TestFileTheme(t *testing.T) {
	// A file that includes itself still ends.
	got, err := load(map[string]string{"My Own-color-theme.json": `{"type": "light", "include": "./My Own-color-theme.json", "colors": {"foreground": "#000"}}`}, file("My Own-color-theme.json"))
	if err != nil || got.ID != "file/My Own" || got.Dark {
		t.Errorf("got %+v, %v", got, err)
	}
	if _, err := load(map[string]string{"a.json": `{"name": "not a theme"}`}, file("a.json")); !errors.Is(err, ErrNoThemes) {
		t.Errorf("any other JSON: %v", err)
	}
}

func TestIsIconPack(t *testing.T) {
	for name, want := range map[string]bool{"Catppuccin Icons for VSCode": true, "Material Icon Theme": true, "Lynx Theme Pro + (Icons)": false, "Dracula": false} {
		if IsIconPack(name) != want {
			t.Errorf("%s", name)
		}
	}
}

package main

// Finds and fetches VS Code themes. Open VSX is the open registry of VS Code extensions: only
// what the user searches for or installs is sent there.

import (
	"archive/zip"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strings"
	"time"

	"keely/bridge/core"
)

const (
	themeRegistry = "https://open-vsx.org"
	maxExtension  = 64 << 20 // bytes of a download
	maxThemeFile  = 4 << 20  // bytes of one file read from it
)

var themeHTTP = &http.Client{Timeout: 90 * time.Second}

// themeFound is an extension in a search's results.
type themeFound struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Publisher string `json:"publisher"`
}

type registryExtension struct {
	Namespace   string `json:"namespace"`
	Name        string `json:"name"`
	DisplayName string `json:"displayName"`
	Files       struct {
		Download string `json:"download"`
	} `json:"files"`
}

func (e registryExtension) found() themeFound {
	f := themeFound{ID: e.Namespace + "." + e.Name, Name: e.DisplayName, Publisher: e.Namespace}
	if f.Name == "" {
		f.Name = e.Name
	}
	return f
}

var errNotFound = errors.New("not on Open VSX")

// themeCmd runs a theme command and answers the UI, with the command's text so it can match them.
func (b *Bridge) themeCmd(c command) {
	var err error
	switch c.C {
	case "theme_search":
		var items []themeFound
		if items, err = searchThemes(themeRegistry, c.Text); err == nil {
			b.emit(map[string]any{"t": "theme_results", "query": c.Text, "items": items})
		}
	case "theme_install":
		var themes []core.Theme
		if themes, err = installTheme(themeRegistry, c.ID); err == nil {
			b.emit(map[string]any{"t": "themes_added", "themes": themes})
		}
	case "theme_import":
		var themes []core.Theme
		if themes, err = importTheme(c.Path); err == nil {
			b.emit(map[string]any{"t": "themes_added", "themes": themes})
		}
	}
	if err != nil {
		b.log.Warnf("%s: %v", c.C, err)
		b.emit(map[string]any{"t": "theme_failed", "text": themeError(c.C, err)})
	}
}

// themeError says what went wrong in words for the user; the log has the details.
func themeError(cmd string, err error) string {
	var net *url.Error
	switch {
	case errors.Is(err, core.ErrNoThemes):
		return "No color themes in it"
	case errors.Is(err, errNotFound):
		return "Not found on Open VSX"
	case errors.As(err, &net):
		return "Can't reach Open VSX"
	case cmd == "theme_search":
		return "Search failed"
	}
	return "Can't read this theme"
}

func getJSON(link string, v any) error {
	resp, err := themeHTTP.Get(link)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode == http.StatusNotFound {
		return errNotFound
	}
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("%s: %s", link, resp.Status)
	}
	return json.NewDecoder(io.LimitReader(resp.Body, maxThemeFile)).Decode(v)
}

// searchThemes finds theme extensions, most downloaded first. An extension's name or link finds
// that extension.
func searchThemes(registry, query string) ([]themeFound, error) {
	items := []themeFound{}
	if id := core.ExtensionID(query); id != "" {
		e, err := lookup(registry, id)
		if err == nil {
			items = append(items, e.found())
		}
		return items, err
	}
	q := url.Values{"query": {query}, "category": {"Themes"}, "sortBy": {"downloadCount"}, "size": {"24"}}
	var res struct {
		Extensions []registryExtension `json:"extensions"`
	}
	if err := getJSON(registry+"/api/-/search?"+q.Encode(), &res); err != nil {
		return nil, err
	}
	for _, e := range res.Extensions {
		if f := e.found(); !core.IsIconPack(f.Name) {
			items = append(items, f)
		}
	}
	return items, nil
}

func lookup(registry, id string) (registryExtension, error) {
	var e registryExtension
	if core.ExtensionID(id) != id || id == "" {
		return e, errNotFound
	}
	space, name, _ := strings.Cut(id, ".")
	err := getJSON(registry+"/api/"+url.PathEscape(space)+"/"+url.PathEscape(name), &e)
	return e, err
}

// installTheme downloads an extension and reads its themes. Nothing in it is run or kept.
func installTheme(registry, id string) ([]core.Theme, error) {
	e, err := lookup(registry, id)
	if err != nil {
		return nil, err
	}
	if !strings.HasPrefix(e.Files.Download, registry+"/") {
		return nil, fmt.Errorf("unexpected download link %q", e.Files.Download)
	}
	resp, err := themeHTTP.Get(e.Files.Download)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("%s: %s", e.Files.Download, resp.Status)
	}
	tmp, err := os.CreateTemp("", "keely-theme-*.vsix")
	if err != nil {
		return nil, err
	}
	defer os.Remove(tmp.Name())
	defer tmp.Close()
	n, err := io.Copy(tmp, io.LimitReader(resp.Body, maxExtension+1))
	if err != nil {
		return nil, err
	}
	if n > maxExtension {
		return nil, errors.New("the extension is too large")
	}
	return vsixThemes(tmp, n)
}

// importTheme reads the themes of a .vsix package, or a theme file.
func importTheme(file string) ([]core.Theme, error) {
	if strings.EqualFold(filepath.Ext(file), ".vsix") {
		f, err := os.Open(file)
		if err != nil {
			return nil, err
		}
		defer f.Close()
		info, err := f.Stat()
		if err != nil {
			return nil, err
		}
		return vsixThemes(f, info.Size())
	}
	dir := os.DirFS(filepath.Dir(file))
	if filepath.Base(file) == "package.json" {
		return loadThemes(dir, core.ExtensionThemes)
	}
	return loadThemes(dir, func(files core.Files) ([]core.Theme, error) {
		t, err := core.FileTheme(files, filepath.Base(file))
		return []core.Theme{t}, err
	})
}

func vsixThemes(r io.ReaderAt, size int64) ([]core.Theme, error) {
	z, err := zip.NewReader(r, size)
	if err != nil {
		return nil, err
	}
	// A package holds the extension in a folder of that name.
	dir, err := fs.Sub(z, "extension")
	if err != nil {
		return nil, err
	}
	return loadThemes(dir, core.ExtensionThemes)
}

// loadThemes reads the files `parse` asks for until it has what it needs.
func loadThemes(dir fs.FS, parse func(core.Files) ([]core.Theme, error)) ([]core.Theme, error) {
	files := core.Files{}
	for {
		themes, err := parse(files)
		var missing core.MissingFiles
		if !errors.As(err, &missing) {
			if err != nil {
				return nil, err
			}
			return themes, nil
		}
		for _, p := range missing {
			raw, err := readThemeFile(dir, p)
			if err != nil && !errors.Is(err, fs.ErrNotExist) && !errors.Is(err, fs.ErrInvalid) {
				return nil, err
			}
			files[p] = raw
		}
	}
}

// readThemeFile reads a file up to a size no theme reaches.
func readThemeFile(dir fs.FS, p string) ([]byte, error) {
	f, err := dir.Open(p)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	raw, err := io.ReadAll(io.LimitReader(f, maxThemeFile+1))
	if err == nil && len(raw) > maxThemeFile {
		err = fmt.Errorf("%s is too large", path.Base(p))
	}
	return raw, err
}

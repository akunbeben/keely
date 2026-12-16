package main

import (
	"archive/zip"
	"bytes"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"

	"keely/bridge/core"
)

func vsix(t *testing.T, files map[string]string) []byte {
	t.Helper()
	var buf bytes.Buffer
	z := zip.NewWriter(&buf)
	for name, body := range files {
		w, err := z.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		fmt.Fprint(w, body)
	}
	if err := z.Close(); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

var nightExtension = map[string]string{
	"extension/package.json": `{"name": "night", "publisher": "me", "contributes": {"themes": [{"label": "Night", "uiTheme": "vs-dark", "path": "./n.json"}]}}`,
	"extension/n.json":       `{"colors": {"editor.background": "#101010"}}`,
}

func TestThemesFromTheRegistry(t *testing.T) {
	pkg := vsix(t, nightExtension)
	mux := http.NewServeMux()
	srv := httptest.NewServer(mux)
	defer srv.Close()
	ext := func(name, download string) string {
		return fmt.Sprintf(`{"namespace": "me", "name": %q, "displayName": %q, "files": {"download": %q}}`, name, name, download)
	}
	mux.HandleFunc("/api/me/night", func(w http.ResponseWriter, _ *http.Request) { fmt.Fprint(w, ext("night", srv.URL+"/night.vsix")) })
	mux.HandleFunc("/api/me/evil", func(w http.ResponseWriter, _ *http.Request) { fmt.Fprint(w, ext("evil", "http://127.0.0.1:1/x.vsix")) })
	mux.HandleFunc("/night.vsix", func(w http.ResponseWriter, _ *http.Request) { w.Write(pkg) })
	mux.HandleFunc("/api/-/search", func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Query().Get("query") != "one & dark" {
			t.Errorf("searched for %q", r.URL.Query().Get("query"))
		}
		fmt.Fprintf(w, `{"extensions": [%s, %s]}`, ext("night", ""), ext("night icons", ""))
	})

	found, err := searchThemes(srv.URL, "one & dark")
	if err != nil || len(found) != 1 || found[0].ID != "me.night" {
		t.Errorf("search: %+v, %v", found, err)
	}
	found, err = searchThemes(srv.URL, "https://open-vsx.org/extension/me/night")
	if err != nil || len(found) != 1 {
		t.Errorf("a link: %+v, %v", found, err)
	}
	themes, err := installTheme(srv.URL, "me.night")
	if err != nil || len(themes) != 1 || themes[0].ID != "me.night/Night" {
		t.Errorf("install: %+v, %v", themes, err)
	}
	if _, err := installTheme(srv.URL, "me.gone"); !errors.Is(err, errNotFound) {
		t.Errorf("a missing extension: %v", err)
	}
	if _, err := installTheme(srv.URL, "me.evil"); err == nil {
		t.Error("downloaded from another host")
	}
}

func TestImportTheme(t *testing.T) {
	dir := t.TempDir()
	put := func(name string, body []byte) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, body, 0o600); err != nil {
			t.Fatal(err)
		}
		return p
	}
	if got, err := importTheme(put("night.VSIX", vsix(t, nightExtension))); err != nil || len(got) != 1 {
		t.Errorf("a package: %+v, %v", got, err)
	}
	put("base.json", []byte(`{"colors": {"foreground": "#fff"}}`))
	got, err := importTheme(put("mine.json", []byte(`{"include": "./base.json"}`)))
	if err != nil || len(got) != 1 || got[0].Name != "mine" || got[0].Colors["foreground"] != "#fff" {
		t.Errorf("a file: %+v, %v", got, err)
	}
	if _, err := importTheme(put("notes.json", []byte(`{}`))); !errors.Is(err, core.ErrNoThemes) {
		t.Errorf("not a theme: %v", err)
	}
	if _, err := importTheme(put("broken.vsix", []byte("nope"))); err == nil {
		t.Error("read a broken package")
	}
}

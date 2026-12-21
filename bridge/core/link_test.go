package core

import "testing"

func TestLinkURL(t *testing.T) {
	for typed, want := range map[string]string{
		"https://a.id/x?y=1": "https://a.id/x?y=1",
		"www.b.id":           "https://www.b.id",
		"WWW.b.id/p":         "https://WWW.b.id/p",
		"ftp://c.id":         "",
		"https://":           "",
		"hello":              "",
	} {
		got, ok := LinkURL(typed)
		if got != want || ok != (want != "") {
			t.Errorf("LinkURL(%q) = %q, %v; want %q", typed, got, ok, want)
		}
	}
}

func TestParseLinkPage(t *testing.T) {
	page := `<html><head><title>Plain &amp; title</title>
	<meta name="description" content="plain desc">
	<meta content='Rich &quot;title&quot;' property="og:title" />
	<META PROPERTY="og:description" CONTENT="first
	  line">
	<meta property="og:description" content="second, ignored">
	<meta property="og:image" content="/img/card.png">
	</head></html>`
	got := ParseLinkPage(page, "https://a.id/blog/post")
	want := LinkPage{Title: `Rich "title"`, Description: "first line", Image: "https://a.id/img/card.png"}
	if got != want {
		t.Errorf("got %+v, want %+v", got, want)
	}

	// Without Open Graph, the plain tags; a picture that isn't on the web is dropped.
	got = ParseLinkPage(`<title> Only
	 a title </title><meta name="twitter:image" content="data:image/png;base64,AAA">`, "https://a.id")
	if want := (LinkPage{Title: "Only a title"}); got != want {
		t.Errorf("got %+v, want %+v", got, want)
	}

	if !ParseLinkPage("<html><body>hi</body></html>", "https://a.id").Empty() {
		t.Error("a page without tags should be empty")
	}
}

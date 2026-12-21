package core

import (
	"html"
	"net/url"
	"regexp"
	"strings"
)

// LinkURL is the address to fetch for a link as typed: "www." gains "https://". False for
// anything but a web address with a host.
func LinkURL(typed string) (string, bool) {
	s := strings.TrimSpace(typed)
	if strings.HasPrefix(strings.ToLower(s), "www.") {
		s = "https://" + s
	}
	u, err := url.Parse(s)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return "", false
	}
	return u.String(), true
}

// WithLink is the message carrying the preview of `link`.
func (m Msg) WithLink(link string, p LinkPage) Msg {
	m.Link, m.LinkTitle, m.LinkText = link, p.Title, p.Description
	return m
}

// LinkPage is what a link preview shows: the page's title, description and picture.
type LinkPage struct {
	Title       string
	Description string
	Image       string // absolute address of the picture, "" for none
}

// Empty reports a page with nothing to preview.
func (p LinkPage) Empty() bool { return p.Title == "" && p.Description == "" && p.Image == "" }

var (
	metaTag  = regexp.MustCompile(`(?is)<meta\s[^>]*>`)
	attr     = regexp.MustCompile(`(?is)([a-z:_-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))`)
	titleTag = regexp.MustCompile(`(?is)<title[^>]*>(.*?)</title>`)
	spaces   = regexp.MustCompile(`\s+`)
)

// ParseLinkPage reads the preview from a page's HTML, fetched from `base`: Open Graph first,
// then Twitter cards, then the plain title and description.
func ParseLinkPage(page, base string) LinkPage {
	meta := map[string]string{}
	for _, tag := range metaTag.FindAllString(page, -1) {
		var key, content string
		for _, a := range attr.FindAllStringSubmatch(tag, -1) {
			v := a[2] + a[3] + a[4]
			switch strings.ToLower(a[1]) {
			case "property", "name", "itemprop":
				key = strings.ToLower(strings.TrimSpace(v))
			case "content":
				content = clean(v)
			}
		}
		if _, seen := meta[key]; key != "" && content != "" && !seen {
			meta[key] = content
		}
	}
	first := func(keys ...string) string {
		for _, k := range keys {
			if v := meta[k]; v != "" {
				return v
			}
		}
		return ""
	}
	p := LinkPage{
		Title:       first("og:title", "twitter:title"),
		Description: first("og:description", "twitter:description", "description"),
	}
	if p.Title == "" {
		if m := titleTag.FindStringSubmatch(page); m != nil {
			p.Title = clean(m[1])
		}
	}
	if img := first("og:image:secure_url", "og:image", "og:image:url", "twitter:image", "twitter:image:src", "image"); img != "" {
		if b, err := url.Parse(base); err == nil {
			if u, err := b.Parse(img); err == nil && (u.Scheme == "http" || u.Scheme == "https") {
				p.Image = u.String()
			}
		}
	}
	p.Title, p.Description = cut(p.Title, 200), cut(p.Description, 300)
	return p
}

func clean(s string) string {
	return strings.TrimSpace(spaces.ReplaceAllString(html.UnescapeString(s), " "))
}

// cut keeps the first n runes.
func cut(s string, n int) string {
	if r := []rune(s); len(r) > n {
		return strings.TrimSpace(string(r[:n])) + "…"
	}
	return s
}

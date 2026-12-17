//! WhatsApp text formatting: `*bold*`, `_italic_`, `~strike~`, `` `code` `` and ```` ```mono``` ````,
//! plus links. Markers are removed from the shown text, as WhatsApp does.

use rune::{Color, Span};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    mono: bool,
    code: bool,
    link: bool,
}

pub struct Rich {
    pub text: String,
    pub spans: Vec<Span>,
    pub strikes: Vec<(usize, usize, Option<Color>)>,
    /// Where the links are in `text`.
    pub links: Vec<std::ops::Range<usize>>,
}

pub struct Colors {
    pub link: Color,
    pub code_bg: Color,
}

pub fn parse(src: &str, colors: &Colors) -> Rich {
    let mut parts: Vec<(String, Style)> = Vec::new();
    // ```blocks``` first: nothing inside them is formatted.
    let mut rest = src;
    while let Some(start) = rest.find("```") {
        let Some(len) = rest[start + 3..].find("```") else { break };
        inline(&rest[..start], Style::default(), &mut parts);
        let body = &rest[start + 3..start + 3 + len];
        let body = body.strip_prefix('\n').unwrap_or(body);
        let body = body.strip_suffix('\n').unwrap_or(body);
        parts.push((body.to_owned(), Style { mono: true, ..Style::default() }));
        rest = &rest[start + 6 + len..];
    }
    inline(rest, Style::default(), &mut parts);

    let mut out = Rich { text: String::with_capacity(src.len()), spans: Vec::new(), strikes: Vec::new(), links: Vec::new() };
    for (chunk, st) in parts {
        if chunk.is_empty() {
            continue;
        }
        let (a, b) = (out.text.len(), out.text.len() + chunk.len());
        if st.bold || st.italic || st.mono || st.code || st.link {
            let mut span = Span::new(a, b);
            if st.bold {
                span = span.bold();
            }
            if st.italic {
                span = span.italic();
            }
            if st.mono || st.code {
                span = span.mono();
            }
            if st.code {
                span = span.bg(colors.code_bg, 2.0);
            }
            if st.link {
                span = span.color(colors.link).underline(colors.link);
                out.links.push(a..b);
            }
            out.spans.push(span);
        }
        if st.strike {
            out.strikes.push((a, b, None));
        }
        out.text.push_str(&chunk);
    }
    out
}

/// The links in a message, in order.
pub fn links(src: &str) -> Vec<String> {
    let r = parse(src, &Colors { link: Color::BLACK, code_bg: Color::BLACK });
    r.links.into_iter().map(|at| r.text[at].to_owned()).collect()
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

/// Formats one stretch of text without ``` blocks.
fn inline(src: &str, st: Style, out: &mut Vec<(String, Style)>) {
    let mut last = 0;
    let mut i = 0;
    while i < src.len() {
        let c = src[i..].chars().next().unwrap();
        let w = c.len_utf8();
        if matches!(c, '*' | '_' | '~' | '`') && opens(src, i, w)
            && let Some(j) = closing(src, i + w, c)
        {
            plain(&src[last..i], st, out);
            let inner = &src[i + w..j];
            match c {
                '`' => out.push((inner.to_owned(), Style { code: true, ..st })),
                '*' => inline(inner, Style { bold: true, ..st }, out),
                '_' => inline(inner, Style { italic: true, ..st }, out),
                _ => inline(inner, Style { strike: true, ..st }, out),
            }
            i = j + w;
            last = i;
            continue;
        }
        i += w;
    }
    plain(&src[last..], st, out);
}

/// A marker opens a span when no letter is glued before it and text follows it.
fn opens(src: &str, i: usize, w: usize) -> bool {
    let before = src[..i].chars().next_back();
    let after = src[i + w..].chars().next();
    !is_word(before) && after.is_some_and(|c| !c.is_whitespace())
}

/// The matching closing marker on the same line: text right before it, no letter glued after it.
fn closing(src: &str, from: usize, marker: char) -> Option<usize> {
    let mut prev: Option<char> = None;
    for (off, c) in src[from..].char_indices() {
        if c == '\n' {
            return None;
        }
        if c == marker && off > 0 && prev.is_some_and(|p| !p.is_whitespace()) {
            let j = from + off;
            if !is_word(src[j + c.len_utf8()..].chars().next()) {
                return Some(j);
            }
        }
        prev = Some(c);
    }
    None
}

/// Plain text, with links picked out.
fn plain(src: &str, st: Style, out: &mut Vec<(String, Style)>) {
    let mut last = 0;
    for (i, word) in split_words(src) {
        if word.starts_with("http://") || word.starts_with("https://") || word.starts_with("www.") {
            let url = word.trim_end_matches(['.', ',', ')', '!', '?', ';', ':']);
            if url.len() > 4 {
                out.push((src[last..i].to_owned(), st));
                out.push((url.to_owned(), Style { link: true, ..st }));
                last = i + url.len();
            }
        }
    }
    out.push((src[last..].to_owned(), st));
}

fn split_words(s: &str) -> impl Iterator<Item = (usize, &str)> {
    s.split(char::is_whitespace).scan(0usize, move |pos, w| {
        let at = *pos;
        *pos += w.len() + s[at + w.len()..].chars().next().map_or(0, char::len_utf8);
        Some((at, w))
    })
}

/// Shows a phone-number name as WhatsApp does: "+62 852-0000-1111".
pub fn phone(s: &str) -> String {
    let Some(digits) = digits(s) else { return s.to_owned() };
    let digits = digits.as_str();
    let (cc, rest) = if let Some(r) = digits.strip_prefix("62") {
        ("62", r)
    } else if let Some(r) = digits.strip_prefix('1') {
        ("1", r)
    } else {
        digits.split_at(2)
    };
    let groups: Vec<&str> = match rest.len() {
        n if n > 8 => vec![&rest[..3], &rest[3..7], &rest[7..]],
        n if n > 6 => vec![&rest[..3], &rest[3..]],
        _ => vec![rest],
    };
    format!("+{cc} {}", groups.join("-"))
}

/// The digits of a phone number, raw ("+6281234567890") or formatted ("+62 812-3456-7890"),
/// or None for a name.
fn digits(s: &str) -> Option<String> {
    let d: String = s.strip_prefix('+')?.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    (d.len() >= 8 && d.bytes().all(|b| b.is_ascii_digit())).then_some(d)
}

/// What a search reads as when it holds a phone number and nothing else.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    /// A number with its country code, as "+6281234567890".
    Number(String),
    /// A number that starts with 0: WhatsApp needs the country code instead.
    Local,
}

/// Reads a search as a phone number to start a chat with: "+62 812-3456-7890", "62812 3456 7890".
pub fn typed_number(text: &str) -> Option<Typed> {
    let t = text.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')' | '.')) {
        return None;
    }
    let d: String = t.chars().filter(char::is_ascii_digit).collect();
    match d.len() {
        8..=15 if d.starts_with('0') => Some(Typed::Local),
        8..=15 => Some(Typed::Number(format!("+{d}"))),
        _ => None,
    }
}

/// The number typed in a search, with its country code.
pub fn phone_query(text: &str) -> Option<String> {
    match typed_number(text)? {
        Typed::Number(n) => Some(n),
        Typed::Local => None,
    }
}

/// A contact's name as shown: a number is formatted, and in sensor mode masked past its
/// country code ("+62 •••-••••-••••"), as it identifies the person.
pub fn name(s: &str, sensor: bool) -> String {
    let shown = phone(s);
    if !sensor || digits(s).is_none() {
        return shown;
    }
    let (cc, rest) = shown.split_once(' ').unwrap_or(("", &shown));
    format!("{cc} {}", rest.chars().map(|c| if c.is_ascii_digit() { '•' } else { c }).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_masks_numbers_not_names() {
        assert_eq!(name("+6281234567890", false), "+62 812-3456-7890");
        assert_eq!(name("+6281234567890", true), "+62 •••-••••-••••");
        assert_eq!(name("+62 812-3456-7890", true), "+62 •••-••••-••••");
        assert_eq!(name("Sam Taylor", true), "Sam Taylor");
    }

    fn run(s: &str) -> Rich {
        parse(s, &Colors { link: Color::BLACK, code_bg: Color::BLACK })
    }

    #[test]
    fn strips_markers_and_styles() {
        let r = run("hi *there* _sam_ ~wrong~ `code`");
        assert_eq!(r.text, "hi there sam wrong code");
        assert_eq!(r.spans.len(), 3);
        assert_eq!(r.strikes, vec![(13, 18, None)]);
    }

    #[test]
    fn leaves_lone_and_glued_markers() {
        assert_eq!(run("2*3*4 snake_case_name * a").text, "2*3*4 snake_case_name * a");
        assert_eq!(run("*bold\nnot*").text, "*bold\nnot*");
    }

    #[test]
    fn code_block_is_mono_and_unformatted() {
        let r = run("```\nServer  *Host*\n```\nbelow");
        assert_eq!(r.text, "Server  *Host*\nbelow");
        assert_eq!(r.spans.len(), 1);
    }

    #[test]
    fn finds_links() {
        let r = run("see https://example.com/a, ok");
        assert_eq!(r.links, vec![4..25]);
        assert_eq!(links("*see* https://a.id, www.b.id"), ["https://a.id", "www.b.id"]);
        assert_eq!(r.text, "see https://example.com/a, ok");
    }

    #[test]
    fn reads_a_typed_number() {
        assert_eq!(phone_query("+62 812-3456-7890").as_deref(), Some("+6281234567890"));
        assert_eq!(phone_query("62812 3456 7890").as_deref(), Some("+6281234567890"));
        assert_eq!(typed_number("0812 3456 7890"), Some(Typed::Local));
        for s in ["", "budi", "budi 0812", "123", "+62 812 abc"] {
            assert_eq!(typed_number(s), None, "{s:?}");
        }
    }

    #[test]
    fn formats_phone_numbers() {
        assert_eq!(phone("+6285200001111"), "+62 852-0000-1111");
        assert_eq!(phone("Mas Frendi"), "Mas Frendi");
    }
}

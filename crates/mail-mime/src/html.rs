//! Shared inert HTML tokenization helpers used by body analysis modules
//! (`body_unsubscribe`, `html_plain_text`, and `mime` Content-ID extraction).
//! Nothing here executes scripts, fetches resources, or emits markup.

use html5ever::tokenizer::{
    states::RawKind, BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use html5ever::LocalName;
use percent_encoding::percent_decode_str;
use std::cell::RefCell;
use std::collections::HashSet;

/// Elements without an end tag.
pub(crate) const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements whose contents are never message text.
pub(crate) fn is_non_content(name: &str) -> bool {
    matches!(
        name,
        "head" | "style" | "script" | "template" | "noscript" | "title"
    )
}

/// Raw-text states recognize only the matching end tag: markup-like CSS/JS
/// strings cannot end an ignored block.
pub(crate) fn raw_kind(name: &str) -> Option<RawKind> {
    match name {
        "script" => Some(RawKind::ScriptData),
        "style" | "noscript" | "xmp" | "iframe" | "noembed" => Some(RawKind::Rawtext),
        "title" | "textarea" => Some(RawKind::Rcdata),
        _ => None,
    }
}

/// Runs the html5ever tokenizer over `html` and returns the completed `sink`.
pub(crate) fn tokenize<S: TokenSink>(html: &str, sink: S) -> S {
    let tokenizer = Tokenizer::new(sink, Default::default());
    let input = BufferQueue::default();
    input.push_back(html.into());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink
}

/// Zero-allocation ASCII case-insensitive substring check.
pub(crate) fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[derive(Default)]
struct CidSink {
    state: RefCell<CidState>,
}

#[derive(Default)]
struct CidState {
    ignored: Vec<LocalName>,
    cids: HashSet<String>,
}

impl TokenSink for CidSink {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut state = self.state.borrow_mut();
        if let Token::TagToken(tag) = token {
            let name = tag.name.as_ref();
            if tag.kind == TagKind::EndTag {
                if let Some(index) = state.ignored.iter().rposition(|n| *n == tag.name) {
                    state.ignored.truncate(index);
                }
            } else {
                // HTML5 implicitly closes <head> when <body> begins.
                if name == "body" && state.ignored.last().is_some_and(|n| n.as_ref() == "head") {
                    state.ignored.pop();
                }
                if is_non_content(name) {
                    state.ignored.push(tag.name.clone());
                } else if state.ignored.is_empty() {
                    for attr in &tag.attrs {
                        match attr.name.local.as_ref() {
                            "src" if name == "img" => {
                                if let Some(cid) = normalize_cid_url(&attr.value) {
                                    state.cids.insert(cid);
                                }
                            }
                            "background" if matches!(name, "table" | "tr" | "td" | "th") => {
                                if let Some(cid) = normalize_cid_url(&attr.value) {
                                    state.cids.insert(cid);
                                }
                            }
                            "style" => {
                                extract_style_background_cids(&attr.value, &mut state.cids);
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(raw) = raw_kind(name) {
                    return TokenSinkResult::RawData(raw);
                }
            }
        }
        TokenSinkResult::Continue
    }
}

/// Extracts all lowercased Content-IDs referenced by rendered image contexts
/// in `html` (`<img src="cid:...">`, legacy table `background="cid:..."`, and
/// inline CSS `background` / `background-image: url(cid:...)`). Ignores
/// comments, text nodes, and non-content elements (`<head>`, `<script>`,
/// `<style>`, `<noscript>`, `<template>`, `<title>`).
pub(crate) fn referenced_content_ids(html: &str) -> HashSet<String> {
    if !contains_ignore_ascii_case(html, "cid:") {
        return HashSet::new();
    }
    tokenize(html, CidSink::default()).state.into_inner().cids
}

fn normalize_cid_url(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let prefix = trimmed.as_bytes().get(..4)?;
    if !prefix.eq_ignore_ascii_case(b"cid:") {
        return None;
    }
    let normalized = percent_decode_str(&trimmed[4..])
        .decode_utf8_lossy()
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_ascii_lowercase();
    (!normalized.is_empty()).then_some(normalized)
}

fn strip_css_comments(style: &str) -> String {
    let mut out = String::with_capacity(style.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = style.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if let Some(q) = quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            '/' if chars.peek().is_some_and(|&(_, next)| next == '*') => {
                chars.next();
                let mut prev = '\0';
                for (_, inner) in chars.by_ref() {
                    if prev == '*' && inner == '/' {
                        break;
                    }
                    prev = inner;
                }
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    out
}

fn split_css_declarations(style: &str) -> Vec<&str> {
    let mut declarations = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut paren_depth: usize = 0;
    for (i, ch) in style.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' => paren_depth = paren_depth.saturating_add(1),
            ')' => paren_depth = paren_depth.saturating_sub(1),
            ';' if paren_depth == 0 => {
                declarations.push(&style[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    declarations.push(&style[start..]);
    declarations
}

fn extract_style_background_cids(style: &str, cids: &mut HashSet<String>) {
    if !contains_ignore_ascii_case(style, "cid:") {
        return;
    }
    let cleaned = strip_css_comments(style);
    for declaration in split_css_declarations(&cleaned) {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim();
        if !property.eq_ignore_ascii_case("background")
            && !property.eq_ignore_ascii_case("background-image")
        {
            continue;
        }
        extract_url_cids(value, cids);
    }
}

fn extract_url_cids(value: &str, cids: &mut HashSet<String>) {
    let bytes = value.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut prev_is_ident = false;

    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            prev_is_ident = false;
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => {
                quote = Some(b);
                prev_is_ident = false;
                i += 1;
            }
            _ if !prev_is_ident
                && bytes
                    .get(i..i + 4)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"url(")) =>
            {
                let content_start = i + 4;
                let mut j = content_start;
                let mut inner_quote: Option<u8> = None;
                let mut inner_escaped = false;
                let mut found_end = None;
                while let Some(&inner) = bytes.get(j) {
                    if let Some(q) = inner_quote {
                        if inner_escaped {
                            inner_escaped = false;
                        } else if inner == b'\\' {
                            inner_escaped = true;
                        } else if inner == q {
                            inner_quote = None;
                        }
                    } else if inner == b'\'' || inner == b'"' {
                        inner_quote = Some(inner);
                    } else if inner == b')' {
                        found_end = Some(j);
                        break;
                    }
                    j += 1;
                }
                let Some(content_end) = found_end else {
                    break;
                };
                if let Some(raw_arg) = value.get(content_start..content_end) {
                    let trimmed = raw_arg.trim();
                    let unwrapped = trimmed
                        .strip_prefix('"')
                        .and_then(|rest| rest.strip_suffix('"'))
                        .or_else(|| {
                            trimmed
                                .strip_prefix('\'')
                                .and_then(|rest| rest.strip_suffix('\''))
                        })
                        .unwrap_or(trimmed);
                    if let Some(cid) = normalize_cid_url(unwrapped) {
                        cids.insert(cid);
                    }
                }
                i = content_end + 1;
                prev_is_ident = false;
            }
            _ => {
                prev_is_ident = b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{contains_ignore_ascii_case, referenced_content_ids};
    use std::collections::HashSet;

    fn cids(html: &str) -> HashSet<String> {
        referenced_content_ids(html)
    }

    #[test]
    fn contains_ignore_ascii_case_matches_without_allocation() {
        assert!(contains_ignore_ascii_case("Hello CID:logo", "cid:"));
        assert!(contains_ignore_ascii_case("UNSUBSCRIBE", "unsubscribe"));
        assert!(contains_ignore_ascii_case("anything", ""));
        assert!(!contains_ignore_ascii_case("short", "longer-needle"));
        assert!(!contains_ignore_ascii_case("no match here", "cid:"));
    }

    #[test]
    fn ignores_cid_in_comments_text_non_content_and_unrelated_attributes() {
        let html = concat!(
            r#"<head><img src="cid:in-head"><style>.a { background: url(cid:in-style); }</style></head>"#,
            r#"<body>"#,
            r#"<!-- <img src="cid:in-comment"> -->"#,
            r#"<p>Diagnostic cid:in-text</p>"#,
            r#"<script>const s = '<img src="cid:in-script">';</script>"#,
            r#"<noscript><img src="cid:in-noscript"></noscript>"#,
            r#"<template><img src="cid:in-template"></template>"#,
            r#"<title>cid:in-title</title>"#,
            r#"<a href="cid:in-href">link</a>"#,
            r#"<img alt="cid:in-alt" src="https://example.com/photo.png">"#,
            r#"<div title="cid:in-title-attr" style="content: 'url(cid:in-content)'; background-image: /* url(cid:in-css-comment) */ none; x-url: my-url(cid:in-custom-fn)"></div>"#,
            r#"</body>"#,
        );
        assert!(cids(html).is_empty(), "unexpected cids: {:?}", cids(html));
    }

    #[test]
    fn extracts_cid_from_images_backgrounds_inline_styles_entities_and_after_implicit_head_close() {
        let html = concat!(
            r#"<head><img src="cid:ignored-in-head">"#,
            r#"<body>"#,
            r#"<img src="CID:Hero.Image">"#,
            r#"<img src="cid:a&amp;b">"#,
            r#"<td background="cid:cell-bg"></td>"#,
            r#"<div style="background-image: url('cid:style-bg-1')"></div>"#,
            r#"<td style="background: #fff url(CID:style%2Ebg%2E2) no-repeat"></td>"#,
            r#"<div style="background-image: url(&quot;cid:entity-bg&quot;)"></div>"#,
        );
        let expected: HashSet<String> = [
            "hero.image",
            "a&b",
            "cell-bg",
            "style-bg-1",
            "style.bg.2",
            "entity-bg",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(cids(html), expected);
    }

    #[test]
    fn ignores_malformed_css_url_and_empty_cids_without_panicking() {
        for html in [
            r#"<img src="cid:">"#,
            r#"<img src="cid: <> ">"#,
            r#"<img src="https://example.com/cid:not-cid">"#,
            r#"<div style="background-image: url(cid:unclosed">"#,
            r#"<div style="background-image: url('cid:unclosed">"#,
            r#"<div style="background: url(cid:ok) /* unclosed comment"></div>"#,
            "<div style=\"background: /* \u{00e9} */ url('cid:after-comment')\"></div>",
        ] {
            let _ = cids(html);
        }
        assert_eq!(
            cids(r#"<div style="background: url(cid:ok) /* unclosed comment"></div>"#),
            HashSet::from(["ok".to_string()])
        );
        assert_eq!(
            cids("<div style=\"background: /* \u{00e9} */ url('cid:after-comment')\"></div>"),
            HashSet::from(["after-comment".to_string()])
        );
    }
}

//! Finds an unsubscribe hyperlink in an HTML body when the message carries
//! no usable `List-Unsubscribe` header. Pure parsing: no network access, and
//! the URL found here is only ever opened after the app's own validation.

use html5ever::tokenizer::{
    states::RawKind, BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use html5ever::LocalName;
use std::cell::RefCell;
use url::Url;

/// Longest unsubscribe URL accepted, in bytes.
const MAX_URL_BYTES: usize = 2048;

const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn is_non_content(name: &str) -> bool {
    matches!(
        name,
        "head" | "style" | "script" | "template" | "noscript" | "title"
    )
}

fn raw_kind(name: &str) -> Option<RawKind> {
    match name {
        "script" => Some(RawKind::ScriptData),
        "style" | "noscript" | "xmp" | "iframe" | "noembed" => Some(RawKind::Rawtext),
        "title" | "textarea" => Some(RawKind::Rcdata),
        _ => None,
    }
}

fn is_quote_container(name: &str, class: Option<&str>) -> bool {
    if name == "blockquote" {
        return true;
    }
    class.is_some_and(|class| {
        let class = class.to_ascii_lowercase();
        class.contains("gmail_quote")
            || class.contains("yahoo_quoted")
            || class.contains("moz-cite-prefix")
    })
}

fn contains_keyword(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.contains("unsubscribe") || value.contains("opt out") || value.contains("opt-out")
}

fn validated_url(href: &str) -> Option<Url> {
    let trimmed = href.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_BYTES {
        return None;
    }
    let mut url = Url::parse(trimmed).ok()?;
    if !url.scheme().eq_ignore_ascii_case("https") {
        return None;
    }
    url.host_str().filter(|host| !host.is_empty())?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if !url.port().is_none_or(|port| port == 443) {
        return None;
    }
    url.set_fragment(None);
    (url.as_str().len() <= MAX_URL_BYTES).then_some(url)
}

struct Anchor {
    href: String,
    title: Option<String>,
    aria_label: Option<String>,
    text: String,
    quoted: bool,
    ignored: bool,
}

#[derive(Default)]
struct Sink {
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    open: Vec<(LocalName, bool)>,
    ignored: Vec<LocalName>,
    open_anchors: Vec<Anchor>,
    tier1: Option<String>,
    tier2: Option<String>,
}

impl State {
    fn finish_anchor(&mut self, anchor: Anchor) {
        if anchor.quoted || anchor.ignored || anchor.href.trim().is_empty() {
            return;
        }
        let Some(url) = validated_url(&anchor.href) else {
            return;
        };
        let collapsed = anchor.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let tier1 = contains_keyword(&collapsed)
            || anchor.title.as_deref().is_some_and(contains_keyword)
            || anchor.aria_label.as_deref().is_some_and(contains_keyword);
        if tier1 {
            if self.tier1.is_none() {
                self.tier1 = Some(url.to_string());
            }
            return;
        }
        let path_query = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        };
        if path_query.to_ascii_lowercase().contains("unsubscribe") && self.tier2.is_none() {
            self.tier2 = Some(url.to_string());
        }
    }
}

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut state = self.state.borrow_mut();
        match token {
            Token::TagToken(tag) => {
                let name = tag.name.as_ref();
                if tag.kind == TagKind::EndTag {
                    if name == "a" {
                        if let Some(anchor) = state.open_anchors.pop() {
                            state.finish_anchor(anchor);
                        }
                    }
                    if let Some(index) = state.ignored.iter().rposition(|n| *n == tag.name) {
                        state.ignored.truncate(index);
                    }
                    if let Some(index) = state.open.iter().rposition(|(n, _)| *n == tag.name) {
                        state.open.truncate(index);
                    }
                } else {
                    let quoted_ancestor = state.open.iter().any(|(_, quoted)| *quoted);
                    let class = tag
                        .attrs
                        .iter()
                        .find(|attr| attr.name.local.as_ref() == "class")
                        .map(|attr| attr.value.to_string());
                    let quote_container = is_quote_container(name, class.as_deref());
                    if is_non_content(name) {
                        state.ignored.push(tag.name.clone());
                    }
                    if name == "a" {
                        let attr = |local: &str| {
                            tag.attrs
                                .iter()
                                .find(|a| a.name.local.as_ref() == local)
                                .map(|a| a.value.to_string())
                        };
                        let anchor = Anchor {
                            href: attr("href").unwrap_or_default(),
                            title: attr("title"),
                            aria_label: attr("aria-label"),
                            text: String::new(),
                            quoted: quoted_ancestor || quote_container,
                            ignored: !state.ignored.is_empty(),
                        };
                        if tag.self_closing {
                            state.finish_anchor(anchor);
                        } else {
                            state.open_anchors.push(anchor);
                        }
                    }
                    if !tag.self_closing && !VOID_ELEMENTS.contains(&name) {
                        state.open.push((tag.name.clone(), quote_container));
                    }
                    if let Some(raw) = raw_kind(name) {
                        return TokenSinkResult::RawData(raw);
                    }
                }
            }
            Token::CharacterTokens(text) => {
                if state.ignored.is_empty() {
                    if let Some(anchor) = state.open_anchors.last_mut() {
                        anchor.text.push_str(&text);
                    }
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// The unsubscribe link in `html`, if any. Tier 1 is an anchor whose visible
/// text, title, or aria-label says unsubscribe/opt out; tier 2 is an anchor
/// whose href path or query contains "unsubscribe". The first tier-1 match
/// wins, else the first tier-2 match. Anchors inside quoted or forwarded
/// history are ignored, as are non-HTTPS, relative, credentialed, and
/// non-default-port hrefs. Never panics on malformed input.
pub fn body_unsubscribe_url(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    if !lower.contains("unsubscribe") && !lower.contains("opt out") && !lower.contains("opt-out") {
        return None;
    }
    let tokenizer = Tokenizer::new(Sink::default(), Default::default());
    let input = BufferQueue::default();
    input.push_back(html.into());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let mut state = tokenizer.sink.state.into_inner();
    // Anchors never closed still count, in document order.
    let dangling: Vec<Anchor> = state.open_anchors.drain(..).collect();
    for anchor in dangling {
        state.finish_anchor(anchor);
    }
    state.tier1.or(state.tier2)
}

#[cfg(test)]
mod tests {
    use super::body_unsubscribe_url;

    #[test]
    fn finds_link_by_visible_text() {
        let html =
            r#"<p>Hi</p><a href="https://lists.example.com/preferences?id=42">Unsubscribe</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/preferences?id=42")
        );
        // Collapsed whitespace around the keyword still matches.
        let html = "<a href=\"https://lists.example.com/x\">\n  Unsubscribe\n </a>";
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/x")
        );
        let html = r#"<a href="https://lists.example.com/x">Click to opt-out</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/x")
        );
    }

    #[test]
    fn finds_link_by_title_or_aria_label() {
        let html =
            r#"<a href="https://lists.example.com/a" title="Unsubscribe from deals">Settings</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/a")
        );
        let html =
            r#"<a href="https://lists.example.com/b" aria-label="Opt out of mail">Settings</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/b")
        );
    }

    #[test]
    fn falls_back_to_unsubscribe_in_href_path_or_query() {
        let html =
            r#"<a href="https://lists.example.com/u/unsubscribe?token=1">Manage preferences</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/u/unsubscribe?token=1")
        );
        let html =
            r#"<a href="https://lists.example.com/prefs?action=UNSUBSCRIBE">Preferences</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/prefs?action=UNSUBSCRIBE")
        );
    }

    #[test]
    fn tier1_wins_over_an_earlier_tier2() {
        let html = concat!(
            r#"<a href="https://lists.example.com/unsubscribe/early">Preferences</a>"#,
            r#"<a href="https://lists.example.com/later">Unsubscribe</a>"#,
        );
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/later")
        );
    }

    #[test]
    fn ignores_anchors_in_quoted_or_forwarded_history() {
        for html in [
            r#"<blockquote><a href="https://lists.example.com/x">Unsubscribe</a></blockquote>"#,
            r##"<div class="gmail_quote"><a href="https://lists.example.com/x">Unsubscribe</a></div>"##,
            r##"<div class="yahoo_quoted"><a href="https://lists.example.com/x/unsubscribe">x</a></div>"##,
            r##"<span class="moz-cite-prefix">On ... wrote:</span><blockquote><a href="https://lists.example.com/x">Unsubscribe</a></blockquote>"##,
        ] {
            assert_eq!(body_unsubscribe_url(html), None, "{html}");
        }
        // A real footer link after the quote still counts.
        let html = concat!(
            r#"<blockquote><a href="https://quoted.example.com/x">Unsubscribe</a></blockquote>"#,
            r#"<a href="https://lists.example.com/real">Unsubscribe</a>"#,
        );
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/real")
        );
    }

    #[test]
    fn rejects_unsafe_hrefs_and_keeps_scanning() {
        let html = concat!(
            r#"<a href="http://lists.example.com/unsubscribe">Unsubscribe</a>"#,
            r#"<a href="/unsubscribe">Unsubscribe</a>"#,
            r#"<a href="javascript:unsubscribe()">Unsubscribe</a>"#,
            r#"<a href="mailto:list@example.com">Unsubscribe</a>"#,
            r#"<a href="data:text/html,unsubscribe">Unsubscribe</a>"#,
            r#"<a href="https://user@lists.example.com/unsubscribe">Unsubscribe</a>"#,
            r#"<a href="https://user:secret@lists.example.com/unsubscribe">Unsubscribe</a>"#,
            r#"<a href="https://lists.example.com:8443/unsubscribe">Unsubscribe</a>"#,
            r#"<a href="https://lists.example.com/good">Unsubscribe</a>"#,
        );
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/good")
        );
        // An explicit default port is fine.
        let html = r#"<a href="https://lists.example.com:443/unsubscribe">Unsubscribe</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/unsubscribe")
        );
    }

    #[test]
    fn rejects_oversized_hrefs_and_drops_fragments() {
        let long = format!(
            "<a href=\"https://lists.example.com/{}unsubscribe\">Unsubscribe</a>",
            "a".repeat(2100)
        );
        let html = format!("{long}<a href=\"https://lists.example.com/ok\">Unsubscribe</a>");
        assert_eq!(
            body_unsubscribe_url(&html).as_deref(),
            Some("https://lists.example.com/ok")
        );
        let html = r#"<a href="https://lists.example.com/unsubscribe#footer">Unsubscribe</a>"#;
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/unsubscribe")
        );
        // Surrounding whitespace in the href is trimmed.
        let html = "<a href=\"  https://lists.example.com/unsubscribe  \">Unsubscribe</a>";
        assert_eq!(
            body_unsubscribe_url(html).as_deref(),
            Some("https://lists.example.com/unsubscribe")
        );
    }

    #[test]
    fn no_keyword_means_none_and_malformed_html_does_not_panic() {
        assert_eq!(
            body_unsubscribe_url(r#"<a href="https://example.com/">Home</a>"#),
            None
        );
        assert_eq!(body_unsubscribe_url(""), None);
        assert_eq!(body_unsubscribe_url("plain unsubscribe text"), None);
        for html in [
            "<a href=\"https://lists.example.com/unsubscribe\"",
            "<a href=https://lists.example.com/unsubscribe>Unsubscribe",
            "<<<a >>> unsubscribe <<<",
            "<p><a href='https://lists.example.com/x'>unsubscribe",
            "\u{0}<a href=\"https://lists.example.com/x\">\u{10FFFF} unsubscribe",
        ] {
            let _ = body_unsubscribe_url(html);
        }
        // An unclosed anchor with usable text still yields its link.
        assert_eq!(
            body_unsubscribe_url("<a href=https://lists.example.com/unsubscribe>Unsubscribe")
                .as_deref(),
            Some("https://lists.example.com/unsubscribe")
        );
    }
}

//! The line **Add Note** writes about a calendar event into a daily note, and
//! where it goes. Pure text functions over the stored Markdown; the database
//! layer owns versions, conflicts, and saving. `src/noteMeetings.ts` mirrors
//! these for the demo client, and `fixtures/note-meetings.json` holds both to
//! the same output.
use crate::note_entities::NoteReference;
use serde::Deserialize;
use threestrands_sync_protocol::{is_daily_note_date, MAX_NOTE_TITLE_CHARS};

/// The heading meeting lines are collected under.
pub const MEETINGS_HEADING: &str = "Meetings";
/// Most attendees one line names.
pub const MAX_MEETING_ATTENDEES: usize = 50;
/// Longest time label, such as "9:30am" or "All day", in characters.
pub const MAX_MEETING_TIME_CHARS: usize = 32;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeetingAttendee {
    pub label: String,
    pub reference: NoteReference,
}

/// What the user chose in the Add Note dialog.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeetingEntry {
    pub event: NoteReference,
    /// The start time as the agenda shows it, or "All day".
    pub time: String,
    pub attendees: Vec<MeetingAttendee>,
    /// The meeting name, which may differ from the event's title.
    pub name: String,
    /// Link a note named after the meeting rather than writing its name.
    pub link_note: bool,
}

/// Escapes only the characters that would change how the note editor reads
/// a link label or plain text, and turns line breaks into spaces. The editor
/// shows Markdown source, so every backslash is visible; inert punctuation
/// stays as written:
/// - `_` is escaped only at a word edge, where it could start or end emphasis.
/// - `&` is escaped only where it starts a numeric or common HTML entity.
/// - `$` / `$$` is escaped only when it forms a paired inline-math span
///   (matching Meowdown's Pandoc-style currency rule, so `$4k–$5k` stays plain).
/// - `~~` and `==` are escaped only when paired with valid flanking delimiters
///   (plus leading `~~~` to prevent a tilde code fence).
/// - `#` is escaped only where it would start a `#tag` or a leading ATX heading.
/// `src/noteEntities.ts` mirrors this as `escapeMarkdownText`.
pub fn escape_inline(text: &str) -> String {
    let chars: Vec<char> = text
        .chars()
        .map(|ch| if ch == '\r' || ch == '\n' { ' ' } else { ch })
        .collect();
    let mut escape_mask = vec![false; chars.len()];
    mark_inline_math(&chars, &mut escape_mask);
    mark_paired_double_delim(&chars, '~', &mut escape_mask);
    mark_paired_double_delim(&chars, '=', &mut escape_mask);
    if chars.len() >= 3 && chars[0] == '~' && chars[1] == '~' && chars[2] == '~' {
        escape_mask[0] = true;
    }

    let mut out = String::with_capacity(text.len());
    for (index, &ch) in chars.iter().enumerate() {
        let escape = escape_mask[index]
            || match ch {
                '\\' | '`' | '*' | '[' | ']' | '<' => true,
                '_' => {
                    let before = index.checked_sub(1).map(|at| chars[at]);
                    let after = chars.get(index + 1);
                    !(before.is_some_and(char::is_alphanumeric)
                        && after.is_some_and(|c| c.is_alphanumeric()))
                }
                '&' => starts_entity(&chars[index + 1..]),
                '#' => starts_hashtag_or_heading(&chars, index),
                _ => false,
            };
        if escape {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Marks `$` / `$$` runs that would form a valid inline-math span under
/// Meowdown's Pandoc-style rules: matching 1- or 2-dollar delimiters, no
/// leading/trailing space inside, and the closing run not followed by a digit.
fn mark_inline_math(chars: &[char], escape_mask: &mut [bool]) {
    let mut pos = 0;
    while pos < chars.len() {
        if chars[pos] != '$' {
            pos += 1;
            continue;
        }
        let mut delim_len = 1;
        while pos + delim_len < chars.len() && chars[pos + delim_len] == '$' {
            delim_len += 1;
        }
        if delim_len > 2 {
            pos += delim_len;
            continue;
        }
        let content_from = pos + delim_len;
        if content_from >= chars.len() || chars[content_from].is_whitespace() {
            pos += delim_len;
            continue;
        }
        let mut matched_end = None;
        let mut i = content_from;
        while i < chars.len() {
            if chars[i] != '$' {
                i += 1;
                continue;
            }
            let mut close_len = 1;
            while i + close_len < chars.len() && chars[i + close_len] == '$' {
                close_len += 1;
            }
            let valid_close = close_len == delim_len
                && !chars[i - 1].is_whitespace()
                && !chars.get(i + close_len).is_some_and(char::is_ascii_digit);
            if valid_close {
                matched_end = Some(i);
            }
            // First closing candidate decides, matching Meowdown's math parser.
            break;
        }
        if let Some(close_at) = matched_end {
            for slot in &mut escape_mask[pos..pos + delim_len] {
                *slot = true;
            }
            for slot in &mut escape_mask[close_at..close_at + delim_len] {
                *slot = true;
            }
            pos = close_at + delim_len;
        } else {
            pos += delim_len;
        }
    }
}

fn is_md_punctuation(ch: char) -> bool {
    ch.is_ascii_punctuation() || ch == '\u{00A1}' || ('\u{2010}'..='\u{2027}').contains(&ch)
}

/// Marks exact-length-2 runs of `delim` (`~~` or `==`) that pair into
/// strikethrough or highlight under CommonMark/GFM flanking rules.
fn mark_paired_double_delim(chars: &[char], delim: char, escape_mask: &mut [bool]) {
    let mut openers: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != delim {
            i += 1;
            continue;
        }
        let mut run = 1;
        while i + run < chars.len() && chars[i + run] == delim {
            run += 1;
        }
        if run == 2 {
            let before = i.checked_sub(1).map(|at| chars[at]);
            let after = chars.get(i + 2).copied();
            let space_before = before.is_none_or(char::is_whitespace);
            let space_after = after.is_none_or(char::is_whitespace);
            let punct_before = before.is_some_and(is_md_punctuation);
            let punct_after = after.is_some_and(is_md_punctuation);
            let can_open = !space_after && (!punct_after || space_before || punct_before);
            let can_close = !space_before && (!punct_before || space_after || punct_after);
            if can_close && !openers.is_empty() {
                if let Some(open_at) = openers.pop() {
                    escape_mask[open_at] = true;
                    escape_mask[open_at + 1] = true;
                    escape_mask[i] = true;
                    escape_mask[i + 1] = true;
                }
            } else if can_open {
                openers.push(i);
            }
        }
        i += run;
    }
}

fn is_tag_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ch == '-'
        || ch == '_'
        || (!ch.is_ascii() && (ch.is_alphabetic() || ch.is_numeric()))
}

/// Whether `#` at `index` starts a Meowdown `#tag` (at start or after
/// whitespace, followed by tag chars containing at least one letter) or a
/// leading ATX heading (`# `..`###### ` at start).
fn starts_hashtag_or_heading(chars: &[char], index: usize) -> bool {
    if index == 0 {
        let hashes = chars.iter().take_while(|&&c| c == '#').count();
        if hashes <= 6 && chars.get(hashes).is_none_or(|c| c.is_whitespace()) {
            return true;
        }
    }
    if index > 0 && !chars[index - 1].is_whitespace() {
        return false;
    }
    let mut has_letter = false;
    for &ch in &chars[index + 1..] {
        if !is_tag_char(ch) {
            break;
        }
        if ch.is_alphabetic() {
            has_letter = true;
        }
    }
    has_letter
}

const COMMON_HTML_ENTITIES: &[&str] = &[
    "amp", "apos", "bull", "cent", "copy", "deg", "divide", "euro", "gt", "hellip", "laquo",
    "ldquo", "lrm", "lsquo", "lt", "mdash", "middot", "nbsp", "ndash", "para", "plusmn", "pound",
    "quot", "raquo", "rdquo", "reg", "rlm", "rsquo", "sect", "shy", "times", "trade", "yen", "zwj",
    "zwnj",
];

/// Whether text after `&` reads as a numeric character reference (`#38;`,
/// `#x26;`) or a common HTML named entity (`amp;`, `lt;`, `nbsp;`, etc.).
/// Arbitrary `&<letters>;` such as `R&D;` or `Q&A;` stay unescaped.
fn starts_entity(rest: &[char]) -> bool {
    let end = rest.iter().position(|c| *c == ';');
    let Some(end) = end.filter(|end| *end > 0 && *end <= 32) else {
        return false;
    };
    let name = &rest[..end];
    match name {
        ['#', 'x' | 'X', hex @ ..] => {
            !hex.is_empty() && hex.len() <= 6 && hex.iter().all(char::is_ascii_hexdigit)
        }
        ['#', digits @ ..] => {
            !digits.is_empty() && digits.len() <= 7 && digits.iter().all(char::is_ascii_digit)
        }
        _ => {
            if name.len() < 2 || !name.iter().all(char::is_ascii_alphabetic) {
                return false;
            }
            let s: String = name.iter().collect();
            COMMON_HTML_ENTITIES.binary_search(&s.as_str()).is_ok()
        }
    }
}

fn link(label: &str, reference: &NoteReference) -> Result<String, String> {
    Ok(format!("[{}]({})", escape_inline(label), reference.href()?))
}

/// The title of the note a meeting links: the meeting name made valid as a
/// note title. `[`, `]`, and `|` become `-`, spacing collapses, the title is
/// cut to the title limit, a date gets " (meeting)", and an empty name is
/// "Meeting".
pub fn meeting_note_title(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|ch| match ch {
            '[' | ']' | '|' => '-',
            ch if ch.is_control() => ' ',
            ch => ch,
        })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(MAX_NOTE_TITLE_CHARS).collect();
    let title = cut.trim_end().to_string();
    if title.is_empty() {
        "Meeting".into()
    } else if is_daily_note_date(&title) {
        format!("{title} (meeting)")
    } else {
        title
    }
}

/// The meeting's line, without its list marker's trailing newline:
/// `- [9:30am](event) met with [Pete](contact), [Ann](contact) for Name`.
/// `title` is the meeting note's title when the name links one.
pub fn meeting_line(entry: &MeetingEntry, title: Option<&str>) -> Result<String, String> {
    if entry.event.kind != "event" || !entry.event.validate() {
        return Err("Invalid event reference".into());
    }
    let time = entry.time.split_whitespace().collect::<Vec<_>>().join(" ");
    if time.is_empty() || time.chars().count() > MAX_MEETING_TIME_CHARS {
        return Err("Invalid meeting time".into());
    }
    if entry.attendees.len() > MAX_MEETING_ATTENDEES {
        return Err(format!(
            "A meeting line can name at most {MAX_MEETING_ATTENDEES} attendees"
        ));
    }
    let mut line = format!("- {}", link(&time, &entry.event)?);
    let mut people = Vec::with_capacity(entry.attendees.len());
    for attendee in &entry.attendees {
        if attendee.reference.kind != "contact" || !attendee.reference.validate() {
            return Err("Invalid attendee".into());
        }
        let label = attendee
            .label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let label = if label.is_empty() {
            attendee.reference.id.clone()
        } else {
            label
        };
        people.push(link(&label, &attendee.reference)?);
    }
    if !people.is_empty() {
        line.push_str(" met with ");
        line.push_str(&people.join(", "));
    }
    line.push_str(" for ");
    match title {
        Some(title) => line.push_str(&format!("[[{title}]]")),
        None => {
            let name = entry.name.split_whitespace().collect::<Vec<_>>().join(" ");
            line.push_str(&escape_inline(if name.is_empty() {
                "Meeting"
            } else {
                &name
            }));
        }
    }
    Ok(line)
}

/// A fenced code block's opening run, when `line` opens or closes one.
fn fence_run(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let text = &line[indent..];
    let ch = text.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let size = text.chars().take_while(|c| *c == ch).count();
    (size >= 3).then(|| (ch, size, &text[size..]))
}

/// An ATX heading's level and normalized text.
fn heading(line: &str) -> Option<(usize, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let text = &line[indent..];
    let level = text.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &text[level..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut content = rest.trim();
    // A closing run of `#` preceded by a space is not part of the text.
    let without = content.trim_end_matches('#');
    if without.len() < content.len() && (without.is_empty() || without.ends_with([' ', '\t'])) {
        content = without.trim_end();
    }
    Some((
        level,
        content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
    ))
}

/// Why a meeting line can't be placed.
#[derive(Debug, PartialEq, Eq)]
pub enum InsertError {
    /// The insertion point is inside a code block that never closes.
    UnclosedFence,
}

/// Only top-level meeting entries participate, so insertion never separates
/// a meeting from its nested notes. Unknown time labels retain append behavior.
fn meeting_time_order(line: &str) -> Option<i32> {
    let text = line.strip_prefix("- ")?;
    let label = if let Some(linked) = text.strip_prefix('[') {
        let (label, rest) = linked.split_once("](")?;
        let (href, rest) = rest.split_once(')')?;
        if !(rest.is_empty() || rest.starts_with(' '))
            || NoteReference::parse(href)?.kind != "event"
        {
            return None;
        }
        label
    } else {
        text.split(" met with ").next()?.split(" for ").next()?
    };
    let label = label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if label == "all day" {
        return Some(-1);
    }
    let period = if label.ends_with("am") {
        Some(0)
    } else if label.ends_with("pm") {
        Some(12)
    } else {
        None
    };
    let clock = if period.is_some() {
        label[..label.len() - 2].trim_end()
    } else {
        &label
    };
    let (hour, minute) = match clock.split_once(':') {
        Some((hour, minute)) => (hour, minute),
        None if period.is_some() => (clock, "00"),
        None => return None,
    };
    if !(1..=2).contains(&hour.len())
        || minute.len() != 2
        || !hour.bytes().all(|ch| ch.is_ascii_digit())
        || !minute.bytes().all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    let hour: i32 = hour.parse().ok()?;
    let minute: i32 = minute.parse().ok()?;
    if minute > 59
        || if period.is_some() {
            !(1..=12).contains(&hour)
        } else {
            hour > 23
        }
    {
        return None;
    }
    Some((period.map_or(hour, |period| hour % 12 + period)) * 60 + minute)
}

/// `body` with `line` added in time order to its `## Meetings` section (the
/// first level-2 heading with that text outside code, up to the next heading
/// of level 1 or 2), before the first later top-level meeting. Equal times
/// stay stable and all-day entries come first. If no later meeting is found,
/// append after the section's last non-blank line. Without such a
/// heading, the heading and line are appended at the end of the note,
/// separated from earlier text by a blank line.
pub fn insert_meeting_line(body: &str, line: &str) -> Result<String, InsertError> {
    let key = MEETINGS_HEADING.to_lowercase();
    let time = meeting_time_order(line);
    let mut ordered_at = None;
    let mut comment = false;
    let mut fence: Option<(char, usize)> = None;
    let mut offset = 0;
    // (end of the last non-blank line in the section, whether it was the
    // heading, fence state after it)
    let mut section: Option<(usize, bool, bool)> = None;
    for piece in body.split_inclusive('\n') {
        let text = piece.trim_end_matches(['\n', '\r']);
        let end = offset + piece.len();
        offset = end;
        if let Some((ch, size, rest)) = (!comment).then(|| fence_run(text)).flatten() {
            match fence {
                None => fence = Some((ch, size)),
                Some((open, open_size))
                    if open == ch && size >= open_size && rest.trim().is_empty() =>
                {
                    fence = None
                }
                Some(_) => {}
            }
            if let Some(found) = section.as_mut() {
                *found = (end, false, fence.is_some());
            }
            continue;
        }
        if fence.is_none() && !comment {
            if let Some((level, content)) = heading(text) {
                if section.is_some() && level <= 2 {
                    break;
                }
                if section.is_none() && level == 2 && content == key {
                    section = Some((end, true, false));
                    continue;
                }
            }
            if section.is_some() && ordered_at.is_none() {
                if let (Some(time), Some(existing_time)) = (time, meeting_time_order(text)) {
                    if existing_time > time {
                        ordered_at = Some(end - piece.len());
                    }
                }
            }
        }
        if fence.is_none() {
            let mut rest = text;
            while !rest.is_empty() {
                if comment {
                    let Some(at) = rest.find("-->") else { break };
                    rest = &rest[at + 3..];
                    comment = false;
                } else if let Some(after) = rest.strip_prefix("<!--") {
                    rest = after;
                    comment = true;
                } else if let Some(after) = rest.strip_prefix('\\') {
                    rest = after
                        .chars()
                        .next()
                        .map_or("", |ch| &after[ch.len_utf8()..]);
                } else if rest.starts_with('`') {
                    let size = rest.bytes().take_while(|ch| *ch == b'`').count();
                    let mark = &rest[..size];
                    let after = &rest[size..];
                    rest = after.find(mark).map_or("", |at| &after[at + size..]);
                } else {
                    rest = &rest[rest.chars().next().unwrap().len_utf8()..];
                }
            }
        }
        if let Some(found) = section.as_mut() {
            if !text.trim().is_empty() {
                *found = (end, false, fence.is_some());
            }
        }
    }
    match section {
        Some((_, _, true)) => Err(InsertError::UnclosedFence),
        Some((at, after_heading, false)) => {
            let (before, after) = body.split_at(ordered_at.unwrap_or(at));
            let newline = if before.ends_with('\n') { "" } else { "\n" };
            let gap = if ordered_at.is_none() && after_heading {
                "\n"
            } else {
                ""
            };
            Ok(format!("{before}{newline}{gap}{line}\n{after}"))
        }
        None if fence.is_some() => Err(InsertError::UnclosedFence),
        None => {
            let separator = if body.is_empty() || body.ends_with("\n\n") {
                ""
            } else if body.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            Ok(format!(
                "{body}{separator}## {MEETINGS_HEADING}\n\n{line}\n"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixtures {
        insert: Vec<InsertFixture>,
        titles: Vec<(String, String)>,
        lines: Vec<LineFixture>,
        escapes: Vec<(String, String)>,
    }
    #[derive(Deserialize)]
    struct InsertFixture {
        name: String,
        body: String,
        line: Option<String>,
        expected: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LineFixture {
        name: String,
        entry: MeetingEntry,
        title: Option<String>,
        expected: Option<String>,
    }
    fn fixtures() -> Fixtures {
        serde_json::from_str(include_str!("../../fixtures/note-meetings.json")).unwrap()
    }

    #[test]
    fn shared_insert_fixtures() {
        for fixture in fixtures().insert {
            let result =
                insert_meeting_line(&fixture.body, fixture.line.as_deref().unwrap_or("- NEW")).ok();
            assert_eq!(result, fixture.expected, "{}", fixture.name);
        }
    }
    #[test]
    fn shared_title_fixtures() {
        for (name, title) in fixtures().titles {
            assert_eq!(meeting_note_title(&name), title, "{name:?}");
            assert!(crate::notes::clean_note_title(&title).is_ok(), "{title:?}");
        }
    }
    #[test]
    fn shared_line_fixtures() {
        for fixture in fixtures().lines {
            let line = meeting_line(&fixture.entry, fixture.title.as_deref()).ok();
            assert_eq!(line, fixture.expected, "{}", fixture.name);
        }
    }
    #[test]
    fn shared_escape_fixtures() {
        for (text, escaped) in fixtures().escapes {
            assert_eq!(escape_inline(&text), escaped, "{text:?}");
        }
    }
    #[test]
    fn attendee_count_boundary() {
        let attendee = |i: usize| MeetingAttendee {
            label: format!("P{i}"),
            reference: NoteReference {
                version: 1,
                kind: "contact".into(),
                id: format!("p{i}@example.com"),
                account: None,
                calendar: None,
                note: None,
                contact: None,
                series: None,
            },
        };
        let entry = |count: usize| MeetingEntry {
            event: NoteReference {
                version: 1,
                kind: "event".into(),
                id: "e".into(),
                account: Some("you@example.com".into()),
                calendar: Some("cal".into()),
                note: None,
                contact: None,
                series: None,
            },
            time: "9:30am".into(),
            attendees: (0..count).map(attendee).collect(),
            name: "Sync".into(),
            link_note: false,
        };
        assert!(meeting_line(&entry(MAX_MEETING_ATTENDEES - 1), None).is_ok());
        assert!(meeting_line(&entry(MAX_MEETING_ATTENDEES), None).is_ok());
        assert!(meeting_line(&entry(MAX_MEETING_ATTENDEES + 1), None).is_err());
        let mut long = entry(0);
        long.time = "x".repeat(MAX_MEETING_TIME_CHARS);
        assert!(meeting_line(&long, None).is_ok());
        long.time.push('x');
        assert!(meeting_line(&long, None).is_err());
    }
}

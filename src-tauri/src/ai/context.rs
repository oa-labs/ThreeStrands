//! Bounds the thread content sent to a provider: which messages, how much of
//! each body, and quoted history the model already has.

/// One thread message reduced to the fields Summary and Reply Assist need.
pub struct ThreadMessageInput {
    pub id: String,
    pub sender: String,
    pub sent_at: String,
    pub body_text: String,
}

/// One bounded message supplied to explicit thread-action extraction. The
/// message id is retained so every proposal can point back to verifiable
/// evidence without giving the model access to any application tools.
#[derive(Clone)]
pub struct ActionMessageInput {
    pub id: String,
    pub sender: String,
    /// The message's To addresses, so the model can tell a request made of
    /// the user from one made of someone else while the user is copied.
    pub recipients: Vec<String>,
    pub sent_at: String,
    pub body_text: String,
}

pub(super) fn is_new_message(sent_at: &str, focus_from: Option<&str>) -> bool {
    focus_from.is_none_or(|focus_from| sent_at >= focus_from)
}

/// Bounds the prompt to a handful of recent messages, and each message to a
/// reasonable length, so a long thread doesn't blow past a provider's context
/// window or run up an outsized bill for a shortcut meant to save a click.
pub(super) const MAX_MESSAGES: usize = 15;
pub(super) const MAX_BODY_CHARS: usize = 10_000;

/// Earlier messages are background for the new ones, so each sends less.
pub(super) const MAX_BACKGROUND_BODY_CHARS: usize = 2_000;

/// Total character budget across all bodies sent in a single thread prompt, so
/// a dense 15-message thread cannot balloon to 150,000 chars and squeeze
/// context windows or drive runaway reasoning.
pub(super) const MAX_TOTAL_BODY_CHARS: usize = 36_000;

/// Guaranteed per-message floor when `MAX_TOTAL_BODY_CHARS` trims a dense
/// thread (`MAX_MESSAGES * MIN_MESSAGE_BODY_CHARS <= MAX_TOTAL_BODY_CHARS`).
pub(super) const MIN_MESSAGE_BODY_CHARS: usize = 800;

pub(super) fn action_context(
    messages: &[ActionMessageInput],
    focus_from: Option<&str>,
) -> Vec<ActionMessageInput> {
    let window_start = messages.len().saturating_sub(MAX_MESSAGES);
    let selected_indices: Vec<usize> = (window_start..messages.len()).collect();
    selected_action_context(messages, &selected_indices, focus_from)
}

fn selected_action_context(
    messages: &[ActionMessageInput],
    selected_indices: &[usize],
    focus_from: Option<&str>,
) -> Vec<ActionMessageInput> {
    let all_pairs: Vec<(&str, &str)> = messages
        .iter()
        .map(|message| (message.sent_at.as_str(), message.body_text.as_str()))
        .collect();
    let bodies = focused_selected_bodies(&all_pairs, selected_indices, focus_from);
    selected_indices
        .iter()
        .zip(bodies)
        .map(|(&index, body_text)| {
            let message = &messages[index];
            ActionMessageInput {
                id: message.id.clone(),
                sender: message.sender.clone(),
                recipients: message.recipients.clone(),
                sent_at: message.sent_at.clone(),
                body_text,
            }
        })
        .collect()
}

/// Reduces a thread's `(sent_at, body_text)` pairs to bounded bodies for
/// `selected_indices` (sorted, deduplicated indices into `all_messages`).
/// Skipped earlier messages seed `ThreadHistory` so trailing quotes repeating
/// omitted messages from the same thread are stripped, while quotes of
/// external messages never present in `all_messages` stay intact. Selected
/// bodies are capped per message (`MAX_BODY_CHARS` for new messages,
/// `MAX_BACKGROUND_BODY_CHARS` for earlier background) and then bounded as a
/// whole to `MAX_TOTAL_BODY_CHARS`.
pub(super) fn focused_selected_bodies<'a>(
    all_messages: &[(&'a str, &'a str)],
    selected_indices: &[usize],
    focus_from: Option<&str>,
) -> Vec<String> {
    let mut history = crate::quoted_history::ThreadHistory::default();
    let mut sel_pos = 0;
    let mut bodies = Vec::with_capacity(selected_indices.len());
    let mut is_new_flags = Vec::with_capacity(selected_indices.len());
    for (index, &(sent_at, body)) in all_messages.iter().enumerate() {
        if selected_indices.get(sel_pos) == Some(&index) {
            sel_pos += 1;
            let is_new = is_new_message(sent_at, focus_from);
            let cap = if is_new {
                MAX_BODY_CHARS
            } else {
                MAX_BACKGROUND_BODY_CHARS
            };
            let new_len = history.new_text_len(body);
            let new_text = if new_len < body.len() {
                body[..new_len].trim_end()
            } else {
                body
            };
            let sent = truncate_chars(new_text, cap);
            history.remember(&sent);
            bodies.push(sent);
            is_new_flags.push(is_new);
        } else if sel_pos < selected_indices.len() {
            let bounded_skipped = truncate_chars(body, MAX_BODY_CHARS);
            history.remember(&bounded_skipped);
        }
    }
    budget_bodies(&mut bodies, &is_new_flags, MAX_TOTAL_BODY_CHARS);
    bodies
}

fn water_fill(indices: &[usize], lens: &[usize], alloc: &mut [usize], remaining: &mut usize) {
    while *remaining > 0 {
        let hungry: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&i| alloc[i] < lens[i])
            .collect();
        if hungry.is_empty() {
            break;
        }
        let share = *remaining / hungry.len();
        if share == 0 {
            for &i in hungry.iter().rev().take(*remaining) {
                alloc[i] += 1;
            }
            *remaining = 0;
            break;
        }
        for &i in &hungry {
            let give = share.min(lens[i] - alloc[i]);
            alloc[i] += give;
            *remaining -= give;
        }
    }
}

fn budget_bodies(bodies: &mut [String], is_new: &[bool], total_budget: usize) {
    let lens: Vec<usize> = bodies.iter().map(|b| b.chars().count()).collect();
    if bodies.is_empty() || lens.iter().sum::<usize>() <= total_budget {
        return;
    }
    let floor = MIN_MESSAGE_BODY_CHARS.min(total_budget / bodies.len());
    let mut alloc: Vec<usize> = lens.iter().map(|&len| len.min(floor)).collect();
    let mut remaining = total_budget.saturating_sub(alloc.iter().sum::<usize>());

    let newest_new = is_new.iter().rposition(|&n| n);
    if let Some(last_new) = newest_new {
        water_fill(&[last_new], &lens, &mut alloc, &mut remaining);
    }
    let other_new: Vec<usize> = is_new
        .iter()
        .enumerate()
        .filter_map(|(i, &n)| (n && Some(i) != newest_new).then_some(i))
        .collect();
    water_fill(&other_new, &lens, &mut alloc, &mut remaining);
    let background: Vec<usize> = is_new
        .iter()
        .enumerate()
        .filter_map(|(i, &n)| (!n).then_some(i))
        .collect();
    water_fill(&background, &lens, &mut alloc, &mut remaining);

    for (index, body) in bodies.iter_mut().enumerate() {
        if lens[index] > alloc[index] {
            *body = truncate_chars(body, alloc[index]);
        }
    }
}

/// Keep the opening message and a few related requests in scope even when
/// the thread has more messages than a normal brief can send.
pub(super) fn brief_context(
    messages: &[ActionMessageInput],
    focus_from: Option<&str>,
) -> Vec<ActionMessageInput> {
    if messages.len() <= MAX_MESSAGES {
        return action_context(messages, focus_from);
    }
    const EARLIER_MESSAGES: usize = 3;
    let recent_start = messages.len() - (MAX_MESSAGES - EARLIER_MESSAGES);
    let terms = super::chat::chat_search_terms(&messages.last().unwrap().body_text);
    let mut ranked: Vec<_> = messages[1..recent_start]
        .iter()
        .enumerate()
        .map(|(index, message)| {
            let words = message.body_text.to_lowercase();
            let overlap = terms
                .iter()
                .filter(|term| words.contains(term.as_str()))
                .count();
            (index + 1, overlap, words.contains('?'))
        })
        .collect();
    ranked.sort_by_key(|&(index, overlap, asks)| {
        (
            std::cmp::Reverse(overlap),
            std::cmp::Reverse(asks),
            std::cmp::Reverse(index),
        )
    });
    let mut earlier: Vec<_> = std::iter::once(0)
        .chain(
            ranked
                .into_iter()
                .take(EARLIER_MESSAGES - 1)
                .map(|(index, _, _)| index),
        )
        .collect();
    earlier.sort_unstable();
    let selected_indices: Vec<usize> = earlier
        .into_iter()
        .chain(recent_start..messages.len())
        .collect();
    selected_action_context(messages, &selected_indices, focus_from)
}

pub(super) fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

/// Bodies for a window of thread messages, oldest first, exactly as the
/// provider receives them. Quoted history is dropped only where it repeats
/// text that an earlier body in this same window already sends — after that
/// body's own capping — so the model never loses content it would otherwise
/// have seen. Each body is then capped at `max_chars`.
pub(super) fn bounded_bodies<'a>(
    bodies: impl IntoIterator<Item = &'a str>,
    max_chars: usize,
) -> Vec<String> {
    bounded_bodies_capped(bodies.into_iter().map(|body| (body, max_chars)))
}

/// `bounded_bodies` with a cap per body.
pub(super) fn bounded_bodies_capped<'a>(
    bodies: impl IntoIterator<Item = (&'a str, usize)>,
) -> Vec<String> {
    bounded_bodies_retaining_message(bodies, None)
}

pub(super) fn bounded_bodies_retaining_message<'a>(
    bodies: impl IntoIterator<Item = (&'a str, usize)>,
    retain_index: Option<usize>,
) -> Vec<String> {
    let mut history = crate::quoted_history::ThreadHistory::default();
    bodies
        .into_iter()
        .enumerate()
        .map(|(index, (body, max_chars))| {
            let new_len = if Some(index) == retain_index {
                body.len()
            } else {
                history.new_text_len(body)
            };
            let new_text = if new_len < body.len() {
                body[..new_len].trim_end()
            } else {
                body
            };
            let sent = truncate_chars(new_text, max_chars);
            history.remember(&sent);
            sent
        })
        .collect()
}

/// How many of a thread's messages a brief, summary, or suggestion request sends.
pub fn sent_message_count(messages: usize) -> usize {
    messages.min(MAX_MESSAGES)
}

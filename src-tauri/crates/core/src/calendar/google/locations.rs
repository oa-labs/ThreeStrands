use serde::Deserialize;

use crate::auth::OAuthCredential;

use super::{
    calendar_client, checked_json, events_url, transport_error, CalendarError, CalendarResult,
    GoogleEventTime, LocationUse,
};

#[derive(Deserialize)]
struct LocationSearchPage {
    #[serde(default)]
    items: Vec<LocationSearchEvent>,
}

#[derive(Deserialize)]
struct LocationSearchEvent {
    id: Option<String>,
    status: Option<String>,
    location: Option<String>,
    start: Option<GoogleEventTime>,
}

fn event_start_seconds(time: &GoogleEventTime) -> Option<i64> {
    if let Some(value) = &time.date_time {
        return chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|instant| instant.timestamp());
    }
    let date = chrono::NaiveDate::parse_from_str(time.date.as_deref()?, "%Y-%m-%d").ok()?;
    Some(date.and_hms_opt(0, 0, 0)?.and_utc().timestamp())
}

/// Reads the locations of events on one calendar that Google's free-text
/// search matches. A recurring series counts once, as its master event, so a
/// weekly meeting does not crowd out places visited a few times. Only one page
/// is read: suggestions are a convenience, and every keystroke repeats this.
pub async fn search_event_locations(
    auth: OAuthCredential,
    calendar_id: &str,
    query: &str,
) -> CalendarResult<Vec<LocationUse>> {
    let Some(url) = events_url(calendar_id)? else {
        return Ok(Vec::new());
    };
    let token = auth.access_token().await.map_err(CalendarError::from)?;
    fetch_location_uses(&calendar_client()?, &token, url, query).await
}

/// What to ask Google for. Its search matches whole words only, so the word
/// still being typed ("140 K" on the way to "140 Kriess Rd") finds nothing.
/// Text of more than one word is also searched without its last word;
/// `rank_locations` then keeps only places that contain all of the text.
fn google_location_queries(query: &str) -> Vec<String> {
    let words = query.split_whitespace().collect::<Vec<_>>();
    let mut queries = vec![words.join(" ")];
    if let Some((_, head)) = words.split_last() {
        if !head.is_empty() {
            queries.push(head.join(" "));
        }
    }
    queries
}

/// Every search `google_location_queries` asks for, with an event both
/// searches find counted once. A search that fails is skipped while another
/// succeeds.
async fn fetch_location_uses(
    client: &reqwest::Client,
    token: &str,
    url: url::Url,
    query: &str,
) -> CalendarResult<Vec<LocationUse>> {
    let pages = futures::future::join_all(
        google_location_queries(query)
            .into_iter()
            .map(|search| fetch_location_page(client, token, url.clone(), search)),
    )
    .await;
    let mut seen = std::collections::HashSet::new();
    let mut uses = Vec::new();
    let mut error = None;
    let mut answered = false;
    for page in pages {
        match page {
            Ok(events) => {
                answered = true;
                for (id, place) in events {
                    if id.is_none_or(|id| seen.insert(id)) {
                        uses.push(place);
                    }
                }
            }
            Err(failure) => error = Some(failure),
        }
    }
    match error {
        Some(error) if !answered => Err(error),
        _ => Ok(uses),
    }
}

async fn fetch_location_page(
    client: &reqwest::Client,
    token: &str,
    url: url::Url,
    query: String,
) -> CalendarResult<Vec<(Option<String>, LocationUse)>> {
    let max_results = crate::limits::MAX_LOCATION_SEARCH_EVENTS.to_string();
    let response = client
        .get(url)
        .bearer_auth(token)
        .query(&[
            ("q", query.as_str()),
            ("maxResults", max_results.as_str()),
            ("fields", "items(id,status,location,start)"),
        ])
        .send()
        .await
        .map_err(transport_error)?;
    let page: LocationSearchPage = checked_json(response).await?;
    Ok(page
        .items
        .into_iter()
        .filter(|event| event.status.as_deref() != Some("cancelled"))
        .filter_map(|event| {
            let location = event
                .location?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            (!location.is_empty()).then(|| {
                (
                    event.id,
                    LocationUse {
                        starts_at: event.start.as_ref().and_then(event_start_seconds),
                        location,
                    },
                )
            })
        })
        .collect())
}

/// Letters and digits only, lowercased, so "Alloy26" matches "Alloy 26," and
/// two spellings of one place that differ only in spacing, case, or
/// punctuation count as one.
fn location_key(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The distinct locations that contain what the user typed, most used first,
/// then most recent. Google also matches titles and descriptions, so a
/// location that does not itself contain the query is not suggested. Each
/// place is shown as it was most recently written.
pub fn rank_locations(uses: Vec<LocationUse>, query: &str, limit: usize) -> Vec<String> {
    let needle = location_key(query);
    if needle.is_empty() {
        return Vec::new();
    }
    struct Place {
        text: String,
        count: usize,
        latest: Option<i64>,
    }
    let mut places: std::collections::HashMap<String, Place> = std::collections::HashMap::new();
    for item in uses {
        let key = location_key(&item.location);
        if !key.contains(&needle) {
            continue;
        }
        let place = places.entry(key).or_insert(Place {
            text: item.location.clone(),
            count: 0,
            latest: None,
        });
        place.count += 1;
        if item.starts_at > place.latest || place.count == 1 {
            place.latest = item.starts_at;
            place.text = item.location;
        }
    }
    let mut ranked = places.into_values().collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(right.latest.cmp(&left.latest))
            .then_with(|| left.text.cmp(&right.text))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|place| place.text)
        .collect()
}

#[cfg(test)]
mod tests;

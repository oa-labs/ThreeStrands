use super::*;

fn place(location: &str, starts_at: Option<i64>) -> LocationUse {
    LocationUse {
        location: location.into(),
        starts_at,
    }
}

#[test]
fn location_suggestions_merge_spellings_and_rank_by_use_then_recency() {
    let uses = vec![
        place("Alloy 26, 100 S Commons, Pittsburgh, PA", Some(100)),
        place("alloy 26, 100 S Commons, Pittsburgh, PA", Some(300)),
        place("Alloy26 — 100 S. Commons, Pittsburgh PA", Some(50)),
        place("Alloy 26", Some(500)),
        place("Allegheny Center Alliance Church", Some(900)),
    ];
    // "Alloy26" and "Alloy 26" are one search, and spellings that differ
    // only in spacing, case, or punctuation are one place, shown as most
    // recently written. Used three times, it outranks the later "Alloy 26".
    assert_eq!(
        rank_locations(uses.clone(), "alloy26", 8),
        vec!["alloy 26, 100 S Commons, Pittsburgh, PA", "Alloy 26",]
    );
    assert_eq!(
        rank_locations(uses, "ALLOY 26", 1),
        vec!["alloy 26, 100 S Commons, Pittsburgh, PA"]
    );
}

#[test]
fn location_suggestions_require_the_query_in_the_location_itself() {
    // Google's search also matches titles and descriptions.
    let uses = vec![place("100 S Commons", Some(1)), place("Room 4B", None)];
    assert!(rank_locations(uses.clone(), "alloy", 8).is_empty());
    assert!(rank_locations(uses.clone(), "  ,. ", 8).is_empty());
    assert_eq!(rank_locations(uses, "room", 8), vec!["Room 4B"]);
}

#[test]
fn location_suggestions_order_undated_places_after_dated_ones_with_equal_use() {
    let uses = vec![
        place("Studio B", None),
        place("Studio A", Some(1)),
        place("Studio C", None),
    ];
    assert_eq!(
        rank_locations(uses, "studio", 8),
        vec!["Studio A", "Studio B", "Studio C"]
    );
}

#[test]
fn location_suggestions_stop_at_the_limit() {
    let uses = (0..12)
        .map(|index| place(&format!("Room {index}"), Some(index)))
        .collect();
    assert_eq!(
        rank_locations(uses, "room", crate::limits::MAX_LOCATION_SUGGESTIONS).len(),
        crate::limits::MAX_LOCATION_SUGGESTIONS
    );
}

#[tokio::test]
async fn location_search_reads_one_page_of_matching_series_and_skips_cancelled_and_blank_locations()
{
    use axum::{extract::Query, http::HeaderMap, routing::get, Json, Router};
    async fn page(
        headers: HeaderMap,
        Query(query): Query<std::collections::HashMap<String, String>>,
    ) -> Json<serde_json::Value> {
        assert_eq!(headers["authorization"], "Bearer test-token");
        assert_eq!(query["q"], "alloy");
        assert_eq!(
            query["maxResults"],
            crate::limits::MAX_LOCATION_SEARCH_EVENTS.to_string()
        );
        // One entry per recurring series, not one per occurrence.
        assert!(!query.contains_key("singleEvents"));
        assert!(!query.contains_key("pageToken"));
        Json(serde_json::json!({"nextPageToken": "more", "items": [
            {"status": "confirmed", "location": "  Alloy 26,\n100 S Commons ", "start": {"dateTime": "2026-03-04T09:00:00-05:00"}},
            {"status": "confirmed", "location": "Alloy 26", "start": {"date": "2026-05-01"}},
            {"status": "confirmed", "location": "Alloy 26"},
            {"status": "cancelled", "location": "Cancelled Place", "start": {"date": "2026-05-01"}},
            {"status": "confirmed", "location": "   ", "start": {"date": "2026-05-01"}},
            {"status": "confirmed", "start": {"date": "2026-05-01"}},
        ]}))
    }
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let uses = fetch_location_uses(
        &crate::http_client::builder().build().unwrap(),
        "test-token",
        url,
        "alloy",
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(
        uses,
        vec![
            place("Alloy 26, 100 S Commons", Some(1_772_632_800)),
            place("Alloy 26", Some(1_777_593_600)),
            place("Alloy 26", None),
        ]
    );
}

#[test]
fn location_search_also_asks_without_the_word_being_typed() {
    assert_eq!(google_location_queries("alloy"), vec!["alloy"]);
    assert_eq!(google_location_queries(" 140  k "), vec!["140 k", "140"]);
    assert_eq!(
        google_location_queries("140 Kriess Rd"),
        vec!["140 Kriess Rd", "140 Kriess"]
    );
}

#[tokio::test]
async fn location_search_finds_places_while_a_word_is_half_typed() {
    use axum::{extract::Query, http::StatusCode, routing::get, Json, Router};
    // Like Google, this calendar matches whole words: "k" finds nothing.
    async fn page(
        Query(query): Query<std::collections::HashMap<String, String>>,
    ) -> Result<Json<serde_json::Value>, StatusCode> {
        assert_eq!(query["fields"], "items(id,status,location,start)");
        match query["q"].as_str() {
            "140 k" => Ok(Json(serde_json::json!({"items": []}))),
            "140" => Ok(Json(serde_json::json!({"items": [
                {"id": "kriess", "status": "confirmed", "location": "140 Kriess Rd, Butler, PA"},
                {"id": "sixth", "status": "confirmed", "location": "140 6th St, Pittsburgh, PA"},
            ]}))),
            "alloy 2" => Ok(Json(serde_json::json!({"items": [
                {"id": "alloy", "status": "confirmed", "location": "Alloy 26"},
            ]}))),
            "alloy" => Ok(Json(serde_json::json!({"items": [
                {"id": "alloy", "status": "confirmed", "location": "Alloy 26"},
                {"status": "confirmed", "location": "Alloy 26"},
            ]}))),
            "room 4" => Err(StatusCode::INTERNAL_SERVER_ERROR),
            "room" => Ok(Json(serde_json::json!({"items": [
                {"id": "room", "status": "confirmed", "location": "Room 4B"},
            ]}))),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let client = crate::http_client::builder().build().unwrap();
    let search = |text: &'static str| fetch_location_uses(&client, "token", url.clone(), text);
    let half_typed = search("140 k").await.unwrap();
    assert_eq!(
        rank_locations(half_typed, "140 k", 8),
        vec!["140 Kriess Rd, Butler, PA"]
    );
    // An event both searches find counts once; one without an ID cannot be matched up.
    assert_eq!(
        search("alloy 2").await.unwrap(),
        vec![place("Alloy 26", None), place("Alloy 26", None)]
    );
    // One search failing still leaves the other's places.
    assert_eq!(
        search("room 4").await.unwrap(),
        vec![place("Room 4B", None)]
    );
    server.abort();
}

#[tokio::test]
async fn location_search_reports_a_failed_calendar() {
    use axum::{http::StatusCode, routing::get, Router};
    let (origin, server) = crate::test_util::serve(
        Router::new().route("/events", get(|| async { StatusCode::FORBIDDEN })),
    )
    .await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let result = fetch_location_uses(
        &crate::http_client::builder().build().unwrap(),
        "test-token",
        url,
        "alloy",
    )
    .await;
    server.abort();
    assert!(result.is_err());
}

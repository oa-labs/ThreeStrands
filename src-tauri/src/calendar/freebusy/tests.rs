use super::*;

fn located_event() -> serde_json::Value {
    serde_json::json!({
        "location": "123 Main Street",
        "start": {"dateTime": "2099-09-21T14:00:00-04:00"},
        "end": {"dateTime": "2099-09-21T15:00:00-04:00"}
    })
}

#[test]
fn holiday_feeds_are_identified_by_id_instead_of_country_or_display_name() {
    assert!(is_holiday_calendar(
        "en.usa#holiday@group.v.calendar.google.com"
    ));
    assert!(is_holiday_calendar(
        "es.uk.official#holiday@group.v.calendar.google.com"
    ));
    assert!(!is_holiday_calendar("Holidays in United States"));
    assert!(!is_holiday_calendar("team@group.calendar.google.com"));
    assert!(!is_holiday_calendar(
        "en.usa#holiday@group.v.calendar.google.com.evil"
    ));
}

#[test]
fn holidays_block_local_dates_even_when_transparent_and_handle_dst() {
    let event: DriveTimeEvent = serde_json::from_value(serde_json::json!({
        "transparency":"transparent", "start":{"date":"2026-03-08"}, "end":{"date":"2026-03-09"},
    }))
    .unwrap();
    let interval = holiday_interval(event, "America/New_York")
        .unwrap()
        .unwrap();
    assert_eq!(interval.start, "2026-03-08T00:00:00-05:00");
    assert_eq!(interval.end, "2026-03-09T00:00:00-04:00");
    let cancelled = serde_json::from_value(serde_json::json!({"status":"cancelled"})).unwrap();
    assert!(holiday_interval(cancelled, "UTC").unwrap().is_none());
    for event in [
        serde_json::json!({"start":{"date":"bad"},"end":{"date":"2026-03-09"}}),
        serde_json::json!({"start":{"date":"2026-03-09"},"end":{"date":"2026-03-08"}}),
    ] {
        assert!(holiday_interval(serde_json::from_value(event).unwrap(), "UTC").is_err());
    }
}

#[tokio::test]
async fn holiday_reads_every_page_and_avoids_the_whole_holiday() {
    use axum::{extract::Query, routing::get, Json, Router};
    let router = Router::new().route("/events", get(|Query(query): Query<HashMap<String, String>>| async move {
            assert_eq!(query.get("singleEvents").map(String::as_str), Some("true"));
            if query.contains_key("pageToken") {
                Json(serde_json::json!({"items":[{"transparency":"transparent","start":{"date":"2099-09-22"},"end":{"date":"2099-09-23"}}]}))
            } else {
                Json(serde_json::json!({"nextPageToken":"page2","items":[{"transparency":"transparent","start":{"date":"2099-09-21"},"end":{"date":"2099-09-22"}}]}))
            }
        }));
    let (origin, server) = crate::test_util::serve(router).await;
    let url = format!("{origin}/events").parse().unwrap();
    let busy = fetch_busy_pages(
        &reqwest::Client::new(),
        "token",
        url,
        "2099-09-21T00:00:00Z",
        "2099-09-24T00:00:00Z",
        "UTC",
        0,
        true,
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(busy.len(), 2);
    let preferences = crate::models::AvailabilityPreferences {
        time_zone: "UTC".into(),
        working_windows: vec![
            crate::models::AvailabilityWindow {
                weekday: 1,
                start: "09:00".into(),
                end: "17:00".into(),
            },
            crate::models::AvailabilityWindow {
                weekday: 2,
                start: "09:00".into(),
                end: "17:00".into(),
            },
            crate::models::AvailabilityWindow {
                weekday: 3,
                start: "09:00".into(),
                end: "17:00".into(),
            },
        ],
        default_duration_minutes: 30,
        slot_increment_minutes: 30,
        drive_time_buffer_minutes: 0,
        minimum_notice_minutes: 60,
        meeting_break_minutes: 0,
        max_meetings_per_day: 0,
    };
    let slots = crate::availability::find_candidates(
        "2099-09-21T00:00:00Z",
        "2099-09-24T00:00:00Z",
        &preferences,
        &busy,
        1,
        1,
        None,
    )
    .unwrap();
    assert!(!slots.is_empty());
    assert!(slots
        .iter()
        .all(|slot| slot.start.starts_with("2099-09-23")));
}

#[test]
fn drive_time_blocks_haircut_departure_and_return_with_exact_boundaries_free() {
    let event = serde_json::from_value(located_event()).unwrap();
    let interval = drive_time_interval(event, 30).unwrap().unwrap();
    assert_eq!(interval.start, "2099-09-21T17:30:00+00:00");
    assert_eq!(interval.end, "2099-09-21T19:30:00+00:00");
    let busy = [interval];
    for (start, end, expected) in [
        ("17:00", "17:30", "free"),
        ("17:30", "18:00", "conflicting"),
        ("19:00", "19:30", "conflicting"),
        ("19:30", "20:00", "free"),
        ("17:15", "17:45", "conflicting"),
    ] {
        assert_eq!(
            crate::availability::check_time(
                &format!("2099-09-21T{start}:00Z"),
                &format!("2099-09-21T{end}:00Z"),
                &busy,
                1,
                1
            )
            .unwrap(),
            expected
        );
    }
    let preferences = crate::models::AvailabilityPreferences {
        time_zone: "America/New_York".into(),
        working_windows: vec![crate::models::AvailabilityWindow {
            weekday: 1,
            start: "13:00".into(),
            end: "16:00".into(),
        }],
        default_duration_minutes: 30,
        slot_increment_minutes: 30,
        drive_time_buffer_minutes: 30,
        minimum_notice_minutes: 60,
        meeting_break_minutes: 0,
        max_meetings_per_day: 0,
    };
    let slots = crate::availability::find_candidates(
        "2099-09-21T17:00:00Z",
        "2099-09-21T20:00:00Z",
        &preferences,
        &busy,
        1,
        1,
        None,
    )
    .unwrap();
    assert_eq!(
        slots
            .iter()
            .map(|slot| slot.start.as_str())
            .collect::<Vec<_>>(),
        vec!["2099-09-21T17:00:00+00:00", "2099-09-21T19:30:00+00:00"]
    );
}

#[test]
fn drive_time_ignores_unlocated_nonbusy_and_all_day_events() {
    let mut cases = vec![located_event(); 7];
    cases[0]["location"] = serde_json::Value::Null;
    cases[1]["location"] = serde_json::json!("  ");
    cases[2]["status"] = serde_json::json!("cancelled");
    cases[2].as_object_mut().unwrap().remove("start");
    cases[3]["transparency"] = serde_json::json!("transparent");
    cases[4]["attendees"] = serde_json::json!([{"self":true,"responseStatus":"declined"}]);
    cases[5]["start"] = serde_json::json!({"date":"2099-09-21"});
    cases[5]["end"] = serde_json::json!({"date":"2099-09-22"});
    for (index, case) in cases.into_iter().enumerate() {
        let minutes = if index == 6 { 0 } else { 30 };
        assert!(
            drive_time_interval(serde_json::from_value(case).unwrap(), minutes)
                .unwrap()
                .is_none()
        );
    }
    let mut malformed = located_event();
    malformed["end"]["dateTime"] = serde_json::json!("invalid");
    assert!(drive_time_interval(serde_json::from_value(malformed).unwrap(), 30).is_err());
}

#[tokio::test]
async fn drive_time_fetches_every_page_and_widens_the_query_for_neighboring_events() {
    use axum::{extract::Query, routing::get, Json, Router};
    async fn page(Query(query): Query<HashMap<String, String>>) -> Json<serde_json::Value> {
        assert_eq!(query["timeMin"], "2099-09-21T17:00:00+00:00");
        assert_eq!(query["timeMax"], "2099-09-21T20:00:00+00:00");
        assert_eq!(query["singleEvents"], "true");
        if query.contains_key("pageToken") {
            assert_eq!(query["pageToken"], "second");
            Json(serde_json::json!({"items":[located_event()]}))
        } else {
            // A short (even empty) page is not the end of the results.
            Json(serde_json::json!({"items":[],"nextPageToken":"second"}))
        }
    }
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let busy = fetch_drive_time_pages(
        &reqwest::Client::new(),
        "test-token",
        url,
        "2099-09-21T17:30:00Z",
        "2099-09-21T19:30:00Z",
        "America/New_York",
        30,
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(busy.len(), 1);
    assert_eq!(busy[0].end, "2099-09-21T19:30:00+00:00");
}

#[tokio::test]
async fn guest_queries_batch_at_fifty_and_keep_a_failed_batch_unknown() {
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        routing::post,
        Json, Router,
    };
    use std::sync::{Arc, Mutex};
    async fn query(
        State(sizes): State<Arc<Mutex<Vec<usize>>>>,
        headers: HeaderMap,
        Json(body): Json<serde_json::Value>,
    ) -> (StatusCode, Json<serde_json::Value>) {
        assert_eq!(headers["authorization"], "Bearer test-token");
        assert_eq!(body["timeMin"], "2099-09-21T00:00:00Z");
        assert_eq!(body["timeZone"], "UTC");
        let items = body["items"].as_array().unwrap();
        sizes.lock().unwrap().push(items.len());
        if items.len() == 1 {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "denied"})),
            );
        }
        let calendars = items
            .iter()
            .map(|item| {
                (
                    item["id"].as_str().unwrap().to_string(),
                    serde_json::json!({"busy":[]}),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        (
            StatusCode::OK,
            Json(serde_json::json!({"calendars": calendars})),
        )
    }
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let router = Router::new()
        .route("/freeBusy", post(query))
        .with_state(sizes.clone());
    let (origin, server) = crate::test_util::serve(router).await;
    let url = format!("{origin}/freeBusy");
    let emails = (0..51)
        .map(|number| format!("guest{number}@example.com"))
        .collect::<Vec<_>>();
    let result = fetch_guest_batches(
        &reqwest::Client::new(),
        "test-token",
        &url,
        &emails,
        "2099-09-21T00:00:00Z",
        "2099-09-28T00:00:00Z",
        "UTC",
    )
    .await;
    server.abort();
    assert_eq!(*sizes.lock().unwrap(), [50, 1]);
    assert_eq!(result.len(), 51);
    assert!(result[..50].iter().all(|person| person.checked));
    assert_eq!(result[50].email, "guest50@example.com");
    assert!(!result[50].checked);
}

#[test]
fn guest_availability_keeps_identity_and_never_calls_unknown_free() {
    let emails = [
        "a@example.com",
        "b@example.com",
        "c@example.com",
        "d@example.com",
        "e@example.com",
    ]
    .map(String::from);
    let response = serde_json::json!({"calendars": {
        "a@example.com": {"busy": [{"start": "2099-09-21T13:00:00Z", "end": "2099-09-21T14:00:00Z"}]},
        "b@example.com": {"busy": []},
        "c@example.com": {"errors": [{"reason": "notFound"}]},
        "d@example.com": {}
    }});
    let result = guest_availability_result(&emails, Some(&response));
    assert_eq!(
        result
            .iter()
            .map(|person| person.checked)
            .collect::<Vec<_>>(),
        [true, true, false, false, false]
    );
    assert_eq!(result[0].email, emails[0]);
    assert_eq!(result[0].busy.len(), 1);
    assert!(result[1].busy.is_empty());
    assert!(guest_availability_result(&emails, None)
        .iter()
        .all(|person| !person.checked));
}

#[test]
fn malformed_guest_intervals_are_unknown_instead_of_available() {
    let emails = ["a@example.com".to_string()];
    for busy in [
        serde_json::json!([{}]),
        serde_json::json!([{"start":"invalid", "end":"2099-09-21T14:00:00Z"}]),
        serde_json::json!([{"start":"2099-09-21T14:00:00Z", "end":"2099-09-21T13:00:00Z"}]),
        serde_json::json!([{"start":"2099-09-21T14:00:00Z", "end":"2099-09-21T14:00:00Z"}]),
        serde_json::json!(null),
    ] {
        let response = serde_json::json!({"calendars":{"a@example.com":{"busy":busy}}});
        assert!(!guest_availability_result(&emails, Some(&response))[0].checked);
        let own: GoogleFreeBusy = serde_json::from_value(response).unwrap_or(GoogleFreeBusy {
            calendars: HashMap::new(),
        });
        assert_eq!(freebusy_result(&emails, own).checked_calendar_count, 0);
    }
}

#[test]
fn guest_suggestions_avoid_every_known_calendar_and_keep_partial_coverage() {
    let emails = ["a@example.com", "b@example.com"].map(String::from);
    let response = serde_json::json!({"calendars":{
        "a@example.com":{"busy":[{"start":"2099-09-21T13:00:00Z","end":"2099-09-21T14:00:00Z"}]},
        "b@example.com":{"errors":[{"reason":"notFound"}]}
    }});
    let guests = guest_availability_result(&emails, Some(&response));
    let busy = guests
        .iter()
        .flat_map(|person| person.busy.clone())
        .collect::<Vec<_>>();
    let preferences = crate::models::AvailabilityPreferences {
        time_zone: "UTC".into(),
        working_windows: vec![crate::models::AvailabilityWindow {
            weekday: 1,
            start: "13:00".into(),
            end: "16:00".into(),
        }],
        default_duration_minutes: 30,
        slot_increment_minutes: 30,
        drive_time_buffer_minutes: 0,
        minimum_notice_minutes: 60,
        meeting_break_minutes: 0,
        max_meetings_per_day: 0,
    };
    let candidates = crate::availability::find_candidates(
        "2099-09-21T00:00:00Z",
        "2099-09-22T00:00:00Z",
        &preferences,
        &busy,
        1,
        2,
        Some(3),
    )
    .unwrap();
    assert_eq!(candidates[0].start, "2099-09-21T14:00:00+00:00");
    assert!(candidates
        .iter()
        .all(|candidate| candidate.status == "partiallyChecked"));
}

#[test]
fn freebusy_request_uses_google_field_names() {
    let request = FreeBusyRequest {
        time_min: "2026-09-21T00:00:00Z",
        time_max: "2026-09-22T00:00:00Z",
        time_zone: "America/New_York",
        items: vec![FreeBusyItem {
            id: "primary".to_string(),
        }],
    };
    let json = serde_json::to_value(request).unwrap();
    assert_eq!(json["timeMin"], "2026-09-21T00:00:00Z");
    assert!(json.get("time_min").is_none());
}

#[test]
fn freebusy_result_lists_calendars_it_could_not_read() {
    let freebusy: GoogleFreeBusy = serde_json::from_value(serde_json::json!({
            "calendars": {
                "me@example.com": { "busy": [{ "start": "2026-09-21T14:00:00Z", "end": "2026-09-21T15:00:00Z" }] },
                "team@group.calendar.google.com": { "errors": [{ "domain": "global", "reason": "notFound" }] }
            }
        }))
        .unwrap();
    let ids = [
        "me@example.com",
        "team@group.calendar.google.com",
        "missing@group.calendar.google.com",
    ]
    .map(String::from);
    let result = freebusy_result(&ids, freebusy);
    assert_eq!(result.checked_calendar_count, 1);
    assert_eq!(
        result.unchecked_calendar_ids,
        [
            "team@group.calendar.google.com",
            "missing@group.calendar.google.com"
        ]
    );
    assert_eq!(result.busy.len(), 1);
    assert_eq!(result.errors.len(), 2);
    assert!(result.errors[0].contains("notFound"));
    assert!(result.errors[1].contains("was not returned"));
}

#[test]
fn freebusy_result_checks_every_calendar_that_answered() {
    let freebusy: GoogleFreeBusy = serde_json::from_value(serde_json::json!({
            "calendars": { "me@example.com": { "busy": [] }, "family@group.calendar.google.com": { "busy": [] } }
        }))
        .unwrap();
    let ids = ["me@example.com", "family@group.calendar.google.com"].map(String::from);
    let result = freebusy_result(&ids, freebusy);
    assert_eq!(result.checked_calendar_count, 2);
    assert!(result.unchecked_calendar_ids.is_empty());
    assert!(result.errors.is_empty());
}

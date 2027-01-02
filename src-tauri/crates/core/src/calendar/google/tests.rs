use super::super::{count_meetings_per_day, fill_attendee_names};
use super::recurrence::DOES_NOT_REPEAT;
use super::*;
use crate::auth::AccessTokenError;

#[test]
fn normalizes_timed_and_all_day_google_events() {
    let events = normalize_events(
        vec![
            GoogleEvent {
                recurring_event_id: None,
                uid: None,
                id: "timed".into(),
                summary: Some("Planning".into()),
                status: Some("confirmed".into()),
                location: Some("Room 4B".into()),
                description: Some("Review the roadmap".into()),
                hangout_link: Some("https://meet.google.com/abc-defg-hij".into()),
                conference_data: None,
                created: None,
                start: GoogleEventTime {
                    date: None,
                    date_time: Some("2026-09-18T09:30:00-07:00".into()),
                },
                end: GoogleEventTime {
                    date: None,
                    date_time: Some("2026-09-18T10:00:00-07:00".into()),
                },
                attendees: vec![
                    GoogleAttendee {
                        email: Some("work@example.com".into()),
                        display_name: None,
                        response_status: Some("needsAction".into()),
                        is_self: true,
                        resource: false,
                    },
                    GoogleAttendee {
                        email: Some("Jane@Example.com".into()),
                        display_name: None,
                        response_status: Some("accepted".into()),
                        is_self: false,
                        resource: false,
                    },
                    GoogleAttendee {
                        email: Some("bob@example.com".into()),
                        display_name: None,
                        response_status: Some("declined".into()),
                        is_self: false,
                        resource: false,
                    },
                    GoogleAttendee {
                        email: Some("kim@example.com".into()),
                        display_name: None,
                        response_status: Some("delegated".into()),
                        is_self: false,
                        resource: false,
                    },
                    GoogleAttendee {
                        email: Some("room-4b@resource.example.com".into()),
                        display_name: None,
                        response_status: Some("accepted".into()),
                        is_self: false,
                        resource: true,
                    },
                    GoogleAttendee {
                        email: None,
                        display_name: None,
                        response_status: None,
                        is_self: false,
                        resource: false,
                    },
                ],
                organizer: Some(GoogleAttendee {
                    email: Some("jane@example.com".into()),
                    display_name: None,
                    response_status: None,
                    is_self: false,
                    resource: false,
                }),
                extended_properties: None,
                event_type: None,
                working_location_properties: None,
            },
            GoogleEvent {
                recurring_event_id: None,
                uid: None,
                id: "all-day".into(),
                summary: None,
                status: None,
                location: None,
                description: None,
                hangout_link: None,
                conference_data: None,
                created: None,
                start: GoogleEventTime {
                    date: Some("2026-09-18".into()),
                    date_time: None,
                },
                end: GoogleEventTime {
                    date: Some("2026-09-19".into()),
                    date_time: None,
                },
                attendees: Vec::new(),
                organizer: None,
                extended_properties: None,
                event_type: None,
                working_location_properties: None,
            },
        ],
        "work@example.com",
        "team@example.com",
        true,
    );

    assert_eq!(events.len(), 2);
    assert_eq!(events[0].id, "team@example.com:timed");
    assert_eq!(events[0].title, "Planning");
    assert!(!events[0].all_day);
    assert_eq!(events[0].location.as_deref(), Some("Room 4B"));
    assert_eq!(events[0].description.as_deref(), Some("Review the roadmap"));
    assert_eq!(
        events[0].conference_url.as_deref(),
        Some("https://meet.google.com/abc-defg-hij")
    );
    assert_eq!(
        events[0].attendees,
        vec!["jane@example.com", "bob@example.com", "kim@example.com"]
    );
    // The user's own and the room's RSVPs are left out, as are unknown statuses.
    assert_eq!(
        events[0].attendee_responses,
        BTreeMap::from([
            ("bob@example.com".to_string(), "declined".to_string()),
            ("jane@example.com".to_string(), "accepted".to_string())
        ])
    );
    assert_eq!(events[0].response_status.as_deref(), Some("needsAction"));
    assert!(events[0].can_respond);
    assert_eq!(events[0].calendar_id, "team@example.com");
    assert_eq!(events[1].title, "Untitled event");
    assert!(events[1].all_day);
    assert!(events[1].attendees.is_empty());
    assert!(events[1].attendee_responses.is_empty());
    assert_eq!(events[1].response_status, None);
    assert!(!events[1].can_respond);
    // An invitation and an event without a known organizer are not editable.
    assert!(!events[0].can_edit);
    assert!(!events[1].can_edit);
}

#[test]
fn normalize_events_keeps_the_kind_of_entry_that_is_not_an_ordinary_event() {
    let entry = |id: &str, event_type: Option<&str>| -> GoogleEvent {
        let mut value = serde_json::json!({
            "id": id,
            "summary": "Office",
            "start": {"date": "2027-01-05"},
            "end": {"date": "2027-01-06"},
        });
        if let Some(event_type) = event_type {
            value["eventType"] = serde_json::json!(event_type);
        }
        if event_type == Some("workingLocation") {
            value["workingLocationProperties"] =
                serde_json::json!({"type": "officeLocation", "officeLocation": {"label": "HQ"}});
        }
        serde_json::from_value(value).unwrap()
    };
    let events = normalize_events(
        vec![
            entry("location", Some("workingLocation")),
            entry("away", Some("outOfOffice")),
            entry("ordinary", Some("default")),
            entry("unspecified", None),
        ],
        "work@example.com",
        "primary",
        true,
    );
    let kinds: Vec<_> = events
        .iter()
        .map(|event| event.event_type.as_deref())
        .collect();
    assert_eq!(
        kinds,
        vec![Some("workingLocation"), Some("outOfOffice"), None, None]
    );
}

#[test]
fn normalize_events_names_the_kind_of_place_a_working_location_is() {
    let location = |id: &str, properties: serde_json::Value| -> GoogleEvent {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "summary": id,
            "eventType": "workingLocation",
            "workingLocationProperties": properties,
            "start": {"date": "2027-01-05"},
            "end": {"date": "2027-01-06"},
        }))
        .unwrap()
    };
    let events = normalize_events(
        vec![
            location(
                "home",
                serde_json::json!({"type": "homeOffice", "homeOffice": {}}),
            ),
            location(
                "office",
                serde_json::json!({"type": "officeLocation", "officeLocation": {"label": "HQ"}}),
            ),
            location(
                "custom",
                serde_json::json!({"type": "customLocation", "customLocation": {"label": "Cafe"}}),
            ),
            location("unknown", serde_json::json!({"type": "spaceStation"})),
            location("unspecified", serde_json::json!({})),
        ],
        "work@example.com",
        "primary",
        true,
    );
    let kinds: Vec<_> = events
        .iter()
        .map(|event| event.working_location_type.as_deref())
        .collect();
    assert_eq!(
        kinds,
        vec![Some("home"), Some("office"), Some("custom"), None, None]
    );
    assert!(events
        .iter()
        .all(|event| event.event_type.as_deref() == Some("workingLocation")));
}

#[test]
fn a_schedule_event_saved_before_event_types_reads_as_ordinary() {
    let event: ScheduleEvent = serde_json::from_value(serde_json::json!({
            "id": "standup", "accountId": "you@example.com", "calendarId": "work",
            "title": "Standup", "start": "2026-11-12T15:00:00Z", "end": "2026-11-12T15:15:00Z", "allDay": false,
            "attendees": [], "attendeeResponses": {}, "canRespond": false, "canEdit": true,
        }))
        .unwrap();
    assert_eq!(event.event_type, None);
    assert_eq!(event.working_location_type, None);
    assert_eq!(event.organizer, None);
}

fn organized_event(organizer_self: bool) -> GoogleEvent {
    serde_json::from_value(serde_json::json!({
        "id": "owned",
        "summary": "Planning",
        "start": {"dateTime": "2026-09-18T09:30:00-07:00"},
        "end": {"dateTime": "2026-09-18T10:00:00-07:00"},
        "organizer": {"email": "work@example.com", "self": organizer_self}
    }))
    .unwrap()
}

const WINDOW_MIN: &str = "2026-12-02T08:00:00Z";
const WINDOW_MAX: &str = "2026-12-03T08:00:00Z";

fn meeting(id: &str, overrides: serde_json::Value) -> GoogleEvent {
    let mut event = serde_json::json!({
        "id": id,
        "iCalUID": format!("{id}@google.com"),
        "summary": "Kickoff",
        "created": "2026-12-02T15:00:00.000Z",
        "start": {"dateTime": "2027-01-20T09:30:00-07:00"},
        "end": {"dateTime": "2027-01-20T10:00:00-07:00"},
        "organizer": {"email": "me@example.com", "self": true},
        "attendees": [
            {"email": "me@example.com", "self": true},
            {"email": "Ana@Example.com"}
        ]
    });
    for (key, value) in overrides.as_object().unwrap() {
        event[key] = value.clone();
    }
    serde_json::from_value(event).unwrap()
}

fn kept_ids(events: Vec<GoogleEvent>) -> Vec<String> {
    created_meetings(
        events,
        "me@example.com",
        "primary",
        true,
        WINDOW_MIN,
        WINDOW_MAX,
    )
    .into_iter()
    .map(|meeting| meeting.event.id.trim_start_matches("primary:").to_string())
    .collect()
}

#[test]
fn a_meeting_created_in_the_window_counts_whatever_day_it_is_on() {
    let found = created_meetings(
        vec![meeting("future", serde_json::json!({}))],
        "me@example.com",
        "primary",
        true,
        WINDOW_MIN,
        WINDOW_MAX,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].created, "2026-12-02T15:00:00.000Z");
    assert_eq!(found[0].event.start, "2027-01-20T09:30:00-07:00");
    assert_eq!(found[0].event.attendees, ["ana@example.com"]);
    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(json["created"], "2026-12-02T15:00:00.000Z");
    assert_eq!(json["title"], "Kickoff");
}

#[test]
fn creation_time_is_inclusive_at_the_start_and_exclusive_at_the_end() {
    let at = |id: &str, created: &str| meeting(id, serde_json::json!({"created": created}));
    assert_eq!(
        kept_ids(vec![
            at("before", "2026-12-02T07:59:59Z"),
            at("start", "2026-12-02T08:00:00Z"),
            at("last", "2026-12-03T07:59:59.999Z"),
            at("end", "2026-12-03T08:00:00Z"),
            at("offset", "2026-12-02T00:30:00-08:00"),
        ]),
        ["start", "last", "offset"]
    );
    assert!(kept_ids(vec![meeting("none", serde_json::json!({"created": null}))]).is_empty());
    assert!(kept_ids(vec![meeting("bad", serde_json::json!({"created": "soon"}))]).is_empty());
}

#[test]
fn only_meetings_the_user_organizes_with_someone_else_count() {
    let events = vec![
        meeting(
            "invited",
            serde_json::json!({"organizer": {"email": "boss@example.com"}}),
        ),
        meeting("no-organizer", serde_json::json!({"organizer": null})),
        meeting("solo", serde_json::json!({"attendees": []})),
        meeting(
            "only-me",
            serde_json::json!({"attendees": [{"email": "me@example.com", "self": true}]}),
        ),
        meeting(
            "room",
            serde_json::json!({"attendees": [
                {"email": "me@example.com", "self": true},
                {"email": "room@resource.calendar.google.com", "resource": true}
            ]}),
        ),
        meeting("guest", serde_json::json!({})),
    ];
    assert_eq!(kept_ids(events), ["guest"]);
}

#[test]
fn time_blocks_are_left_out_but_events_booked_from_an_email_count() {
    let tagged = |key: &str| serde_json::json!({"extendedProperties": {"private": {key: "x"}}});
    let events = vec![
        meeting("task-block", tagged(SOURCE_TASK_PROPERTY)),
        meeting("plan-block", tagged(SOURCE_PLAN_PROPERTY)),
        meeting("from-email", tagged(SOURCE_MESSAGE_PROPERTY)),
    ];
    assert_eq!(kept_ids(events), ["from-email"]);
}

#[test]
fn cancelled_and_non_default_event_types_are_left_out() {
    let events = vec![
        meeting("cancelled", serde_json::json!({"status": "cancelled"})),
        meeting("focus", serde_json::json!({"eventType": "focusTime"})),
        meeting("ooo", serde_json::json!({"eventType": "outOfOffice"})),
        meeting("default", serde_json::json!({"eventType": "default"})),
        meeting("plain", serde_json::json!({})),
    ];
    assert_eq!(kept_ids(events), ["default", "plain"]);
}

#[test]
fn a_new_recurring_series_counts_once_as_its_master() {
    let events = vec![
        meeting(
            "weekly",
            serde_json::json!({"recurrence": ["RRULE:FREQ=WEEKLY"]}),
        ),
        meeting(
            "weekly_20270127",
            serde_json::json!({"recurringEventId": "weekly"}),
        ),
    ];
    assert_eq!(kept_ids(events), ["weekly"]);
}

#[tokio::test]
async fn created_event_queries_page_by_update_time_without_expanding_series() {
    use axum::{extract::Query, routing::get, Json, Router};
    use std::sync::{Arc, Mutex};
    let seen: Arc<Mutex<Vec<HashMap<String, String>>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = seen.clone();
    let page = move |Query(query): Query<HashMap<String, String>>| {
        let recorded = recorded.clone();
        async move {
            recorded.lock().unwrap().push(query.clone());
            let body = match query.get("pageToken").map(String::as_str) {
                None => {
                    serde_json::json!({"accessRole": "owner", "items": [{"id": "a", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}], "nextPageToken": "second"})
                }
                Some("second") => {
                    serde_json::json!({"accessRole": "owner", "items": [{"id": "b", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}], "nextPageToken": "third"})
                }
                _ => {
                    serde_json::json!({"accessRole": "owner", "items": [{"id": "c", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}]})
                }
            };
            Json(body)
        }
    };
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let (events, writable) = fetch_updated_pages(
        &calendar_client().unwrap(),
        "test-token",
        url,
        WINDOW_MIN,
        "America/Denver",
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(
        events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert!(writable);
    let queries = seen.lock().unwrap();
    assert_eq!(queries.len(), 3);
    for query in queries.iter() {
        assert_eq!(query["updatedMin"], WINDOW_MIN);
        assert_eq!(query["singleEvents"], "false");
        assert_eq!(query["showDeleted"], "false");
        assert_eq!(query["timeZone"], "America/Denver");
        assert_eq!(query["maxResults"], MAX_SCHEDULE_EVENTS.to_string());
        assert!(!query.contains_key("orderBy"));
        assert!(!query.contains_key("timeMin"));
    }
    assert_eq!(queries[1]["pageToken"], "second");
    assert_eq!(queries[2]["pageToken"], "third");
}

#[tokio::test]
async fn deleted_and_cancelled_stubs_do_not_fail_the_page() {
    use axum::{routing::get, Json, Router};
    let page = || async {
        Json(serde_json::json!({"accessRole": "owner", "items": [
            {"kind": "calendar#event", "etag": "\"1\"", "id": "gone", "status": "cancelled"},
            {"kind": "calendar#event", "id": "weekly_20270127", "status": "cancelled",
             "recurringEventId": "weekly", "originalStartTime": {"dateTime": "2027-01-27T09:30:00-07:00"}},
            {"id": "real", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}
        ]}))
    };
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let (events, writable) =
        fetch_updated_pages(&calendar_client().unwrap(), "t", url, WINDOW_MIN, "UTC")
            .await
            .unwrap();
    server.abort();
    assert_eq!(
        events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<Vec<_>>(),
        ["real"]
    );
    assert!(writable);
}

#[test]
fn created_times_stay_paired_when_an_earlier_event_is_dropped() {
    let broken = meeting(
        "broken",
        serde_json::json!({"created": "2026-12-02T09:00:00Z", "start": {}}),
    );
    let first = meeting(
        "first",
        serde_json::json!({"created": "2026-12-02T10:00:00Z"}),
    );
    let second = meeting(
        "second",
        serde_json::json!({"created": "2026-12-02T11:00:00Z"}),
    );
    let found = created_meetings(
        vec![broken, first, second],
        "me@example.com",
        "primary",
        true,
        WINDOW_MIN,
        WINDOW_MAX,
    );
    let pairs: Vec<_> = found
        .iter()
        .map(|m| (m.event.id.as_str(), m.created.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("primary:first", "2026-12-02T10:00:00Z"),
            ("primary:second", "2026-12-02T11:00:00Z")
        ]
    );
}

#[test]
fn google_display_names_are_kept_for_guests_and_blank_ones_ignored() {
    let found = created_meetings(
        vec![meeting(
            "named",
            serde_json::json!({
                "organizer": {"email": "me@example.com", "self": true, "displayName": "Me"},
                "attendees": [
                    {"email": "me@example.com", "self": true, "displayName": "Me"},
                    {"email": "Ana@Example.com", "displayName": "  Ana Diaz "},
                    {"email": "blank@example.com", "displayName": "   "},
                    {"email": "plain@example.com"}
                ]
            }),
        )],
        "me@example.com",
        "primary",
        true,
        WINDOW_MIN,
        WINDOW_MAX,
    );
    assert_eq!(found[0].event.attendee_names.len(), 1);
    assert_eq!(found[0].event.attendee_names["ana@example.com"], "Ana Diaz");
    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(json["attendeeNames"]["ana@example.com"], "Ana Diaz");
}

#[test]
fn guest_names_come_from_google_then_contacts_and_unknown_guests_get_none() {
    let mut found = created_meetings(
        vec![meeting(
            "names",
            serde_json::json!({"attendees": [
                {"email": "me@example.com", "self": true},
                {"email": "ana@example.com", "displayName": "Ana (Google)"},
                {"email": "ben@example.com", "displayName": " "},
                {"email": "cy@example.com"},
                {"email": "stranger@example.com"}
            ]}),
        )],
        "me@example.com",
        "primary",
        true,
        WINDOW_MIN,
        WINDOW_MAX,
    );
    let contacts: HashMap<String, String> = [
        ("ana@example.com", "Ana (Contacts)"),
        ("ben@example.com", "Ben Contact"),
        ("cy@example.com", "Cy Contact"),
    ]
    .into_iter()
    .map(|(email, name)| (email.to_string(), name.to_string()))
    .collect();
    fill_attendee_names(&mut found, &contacts);
    let names = &found[0].event.attendee_names;
    assert_eq!(names["ana@example.com"], "Ana (Google)");
    assert_eq!(names["ben@example.com"], "Ben Contact");
    assert_eq!(names["cy@example.com"], "Cy Contact");
    assert!(!names.contains_key("stranger@example.com"));
    assert!(!names.contains_key("me@example.com"));
}

#[tokio::test]
async fn created_event_paging_stops_at_the_page_cap() {
    use axum::{extract::Query, routing::get, Json, Router};
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits = counter.clone();
    let endless = move |Query(query): Query<HashMap<String, String>>| {
        let hits = hits.clone();
        async move {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let repeated = query.get("pageToken").is_some_and(|token| token == "same");
            let next = if repeated {
                "same".to_string()
            } else {
                format!("t{}", hits.load(std::sync::atomic::Ordering::SeqCst))
            };
            Json(serde_json::json!({"items": [], "nextPageToken": next}))
        }
    };
    let (origin, server) =
        crate::test_util::serve(Router::new().route("/events", get(endless))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let result =
        fetch_updated_pages(&calendar_client().unwrap(), "t", url, WINDOW_MIN, "UTC").await;
    server.abort();
    assert!(result.is_ok());
    assert_eq!(
        counter.load(std::sync::atomic::Ordering::SeqCst),
        MAX_CREATED_EVENT_PAGES
    );
}

#[test]
fn only_self_organized_events_on_writable_calendars_are_editable() {
    let editable = |organizer_self, writable| {
        normalize_events(
            vec![organized_event(organizer_self)],
            "work@example.com",
            "primary",
            writable,
        )[0]
        .can_edit
    };
    assert!(editable(true, true));
    assert!(!editable(true, false));
    assert!(!editable(false, true));
    assert!(!editable(false, false));
}

#[test]
fn events_list_access_role_controls_editability() {
    let list: GoogleEvents =
        serde_json::from_value(serde_json::json!({ "accessRole": "reader", "items": [] })).unwrap();
    assert!(!writable_access_role(&list.access_role));
    let list: GoogleEvents =
        serde_json::from_value(serde_json::json!({ "accessRole": "writer" })).unwrap();
    assert!(writable_access_role(&list.access_role));
    let list: GoogleEvents = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(!writable_access_role(&list.access_role));
}

#[test]
fn schedule_preserves_invitation_uids_across_recurring_instances_and_calendar_copies() {
    let resource = |id: &str, uid: Option<&str>| {
        serde_json::json!({
            "id": id, "iCalUID": uid, "summary": "Monthly call",
            "start": { "dateTime": "2030-01-08T18:00:00Z" },
            "end": { "dateTime": "2030-01-08T20:00:00Z" }
        })
    };
    let uid = "monthly-call@example.com";
    let lookup: GoogleEvents = serde_json::from_value(serde_json::json!({
        "items": [resource("series", Some(uid))]
    }))
    .unwrap();
    let invitation = invitation_from(lookup, "me@example.com").unwrap();
    let schedule = normalize_events(
        vec![
            serde_json::from_value(resource("series_20300108T180000Z", Some(uid))).unwrap(),
            serde_json::from_value(resource("copy", Some(uid))).unwrap(),
            serde_json::from_value(resource("unrelated", None)).unwrap(),
        ],
        "other@example.com",
        "shared",
        false,
    );
    assert_eq!(invitation.uid.as_deref(), Some(uid));
    for event in &schedule[..2] {
        assert_ne!(event.id, invitation.id);
        assert_eq!(event.uid, invitation.uid);
        assert_eq!(serde_json::to_value(event).unwrap()["uid"], uid);
    }
    assert_eq!(schedule[2].uid, None);
}

#[tokio::test]
async fn a_hidden_invitation_can_be_found_and_answered_on_the_primary_calendar() {
    use axum::{extract::Query, routing::get, Json, Router};
    async fn page(
        Query(query): Query<std::collections::HashMap<String, String>>,
    ) -> Json<serde_json::Value> {
        let items = if query.get("iCalUID").map(String::as_str) == Some("review@example.com")
            && query.get("showHiddenInvitations").map(String::as_str) == Some("true")
        {
            vec![serde_json::json!({
                "id": "evt123",
                "iCalUID": "review@example.com",
                "summary": "Launch review",
                "start": { "dateTime": "2026-10-12T15:00:00Z" },
                "end": { "dateTime": "2026-10-12T16:00:00Z" },
                "organizer": { "email": "lead@example.com" },
                "attendees": [
                    { "email": "lead@example.com", "responseStatus": "accepted" },
                    { "email": "me@example.com", "self": true, "responseStatus": "needsAction" }
                ]
            })]
        } else {
            Vec::new()
        };
        Json(serde_json::json!({ "accessRole": "owner", "items": items }))
    }
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let event = fetch_invitation(
        &calendar_client().unwrap(),
        "test-token",
        url::Url::parse(&format!("{origin}/events")).unwrap(),
        "me@example.com",
        "review@example.com",
    )
    .await
    .unwrap()
    .unwrap();
    server.abort();
    assert_eq!(event.calendar_id, "me@example.com");
    assert_eq!(google_event_id(&event.calendar_id, &event.id), Ok("evt123"));
    assert_eq!(event.response_status.as_deref(), Some("needsAction"));
    assert!(event.can_respond);
    assert!(!event.can_edit);
}

#[test]
fn a_cancelled_or_missing_invitation_is_not_found() {
    let missing: GoogleEvents =
        serde_json::from_value(serde_json::json!({ "accessRole": "owner", "items": [] })).unwrap();
    assert!(invitation_from(missing, "me@example.com").is_none());
    let cancelled: GoogleEvents = serde_json::from_value(serde_json::json!({
            "accessRole": "owner",
            "items": [{ "id": "gone", "status": "cancelled", "start": { "date": "2026-10-12" }, "end": { "date": "2026-10-13" } }]
        })).unwrap();
    assert!(invitation_from(cancelled, "me@example.com").is_none());
}

#[test]
fn recognizes_only_events_this_calendar_organizes() {
    assert!(organized_by_self(
        &serde_json::json!({ "organizer": { "email": "me@example.com", "self": true } })
    ));
    assert!(!organized_by_self(
        &serde_json::json!({ "organizer": { "email": "boss@example.com" } })
    ));
    assert!(!organized_by_self(
        &serde_json::json!({ "organizer": { "self": "true" } })
    ));
    assert!(!organized_by_self(&serde_json::json!({})));
}

#[test]
fn schedule_ids_must_belong_to_the_named_calendar() {
    assert_eq!(google_event_id("primary", "primary:abc"), Ok("abc"));
    assert!(google_event_id("primary", "other:abc").is_err());
    assert!(google_event_id("primary", "primary:").is_err());
}

#[test]
fn attendee_merge_keeps_rsvps_owner_and_rooms_and_invites_new_people() {
    let current = vec![
        serde_json::json!({ "email": "me@example.com", "self": true, "organizer": true, "responseStatus": "accepted" }),
        serde_json::json!({ "email": "Jane@Example.com", "responseStatus": "accepted", "comment": "See you" }),
        serde_json::json!({ "email": "removed@example.com", "responseStatus": "declined" }),
        serde_json::json!({ "email": "room@resource.example.com", "resource": true, "responseStatus": "accepted" }),
    ];
    let merged = merged_attendees(
        &current,
        &["jane@example.com".into(), " New@Example.com ".into()],
    );
    assert_eq!(
        merged,
        vec![
            current[0].clone(),
            current[1].clone(),
            current[3].clone(),
            serde_json::json!({ "email": "new@example.com" }),
        ]
    );
    assert!(merged_attendees(&[], &[]).is_empty());
}

pub fn update_request(all_day: bool) -> UpdateCalendarEventRequest {
    UpdateCalendarEventRequest {
        account_id: "work@example.com".into(),
        calendar_id: "primary".into(),
        event_id: "primary:owned".into(),
        title: " Planning ".into(),
        start: if all_day {
            "2026-09-18".into()
        } else {
            "2026-09-18T09:00:00Z".into()
        },
        end: if all_day {
            "2026-09-19".into()
        } else {
            "2026-09-18T10:00:00Z".into()
        },
        all_day,
        location: " Room 4B ".into(),
        description: " Agenda ".into(),
        attendees: vec!["jane@example.com".into()],
        scope: Default::default(),
    }
}

fn create_request(all_day: bool, location: &str) -> CreateCalendarEventRequest {
    CreateCalendarEventRequest {
        account_id: "work@example.com".into(),
        calendar_id: "primary".into(),
        title: " Bonfire ".into(),
        start: if all_day {
            "2026-11-07".into()
        } else {
            "2026-10-17T18:45:00-04:00".into()
        },
        end: if all_day {
            "2026-11-08".into()
        } else {
            "2026-10-17T20:45:00-04:00".into()
        },
        all_day,
        location: location.into(),
        description: " From the email ".into(),
        attendees: Vec::new(),
        source_message_id: None,
        source_task_id: None,
        source_plan_key: None,
        source_sender: None,
    }
}

#[test]
fn create_body_sends_one_time_kind_and_an_optional_location() {
    let timed =
        serde_json::to_value(create_body(&create_request(false, " 224 Fairoaks St "))).unwrap();
    assert_eq!(timed["summary"], "Bonfire");
    assert_eq!(timed["location"], "224 Fairoaks St");
    assert_eq!(
        timed["start"],
        serde_json::json!({ "dateTime": "2026-10-17T18:45:00-04:00" })
    );
    assert_eq!(
        timed["end"],
        serde_json::json!({ "dateTime": "2026-10-17T20:45:00-04:00" })
    );
    let all_day = serde_json::to_value(create_body(&create_request(true, " "))).unwrap();
    assert_eq!(
        all_day["start"],
        serde_json::json!({ "date": "2026-11-07" })
    );
    assert_eq!(all_day["end"], serde_json::json!({ "date": "2026-11-08" }));
    assert!(all_day.get("location").is_none());
}

#[test]
fn create_body_tags_the_source_email_privately_within_googles_limit() {
    let tagged = |id: Option<&str>| {
        let request = CreateCalendarEventRequest {
            source_message_id: id.map(str::to_string),
            ..create_request(false, "")
        };
        serde_json::to_value(create_body(&request))
            .unwrap()
            .get("extendedProperties")
            .cloned()
    };
    assert_eq!(
        tagged(Some(" message-1 ")),
        Some(serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1" } }))
    );
    assert_eq!(tagged(None), None);
    assert_eq!(tagged(Some("  ")), None);
    let at_limit = "m".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES);
    assert!(tagged(Some(&at_limit)).is_some());
    assert!(tagged(Some(&format!("{at_limit}m"))).is_none());
    assert!(tagged(Some(&"m".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES - 1))).is_some());
}

#[test]
fn create_body_tags_the_booked_task_privately_beside_the_source_email() {
    let tags = |message: Option<&str>, task: Option<&str>| {
        let request = CreateCalendarEventRequest {
            source_message_id: message.map(str::to_string),
            source_task_id: task.map(str::to_string),
            ..create_request(false, "")
        };
        serde_json::to_value(create_body(&request))
            .unwrap()
            .get("extendedProperties")
            .cloned()
    };
    assert_eq!(
        tags(None, Some(" task-1 ")),
        Some(serde_json::json!({ "private": { "threestrandsSourceTask": "task-1" } }))
    );
    assert_eq!(
        tags(Some("message-1"), Some("task-1")),
        Some(
            serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1", "threestrandsSourceTask": "task-1" } })
        ),
    );
    // A tag Google could not store is left off without dropping the other.
    let too_long = "t".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES + 1);
    assert_eq!(
        tags(Some("message-1"), Some(&too_long)),
        Some(serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1" } }))
    );
    assert_eq!(tags(None, Some(" ")), None);
    // A note task is booked under its Tasks id, note id and marker id.
    assert_eq!(
        tags(
            None,
            Some("note:daily:2026-11-16:2f0c6f5e-0a7b-4c1e-9d55-3a1f0e2b7c11")
        ),
        Some(
            serde_json::json!({ "private": { "threestrandsSourceTask": "note:daily:2026-11-16:2f0c6f5e-0a7b-4c1e-9d55-3a1f0e2b7c11" } })
        )
    );
}

#[test]
fn reads_the_source_email_tag_and_ignores_other_properties() {
    let event = |properties: serde_json::Value| -> Option<String> {
        let event: GoogleEvent = serde_json::from_value(serde_json::json!({
                "id": "tagged", "summary": "Bonfire",
                "start": {"dateTime": "2026-10-17T18:45:00-04:00"}, "end": {"dateTime": "2026-10-17T20:45:00-04:00"},
                "extendedProperties": properties,
            })).unwrap();
        normalize_events(vec![event], "work@example.com", "primary", true)
            .remove(0)
            .source_message_id
    };
    assert_eq!(event(serde_json::json!({ "private": { "threestrandsSourceMessage": "imap:work@example.com:abc" } })).as_deref(), Some("imap:work@example.com:abc"));
    // Shared properties are visible to every guest; only the private one counts.
    assert_eq!(
        event(serde_json::json!({ "shared": { "threestrandsSourceMessage": "message-1" } })),
        None
    );
    assert_eq!(
        event(serde_json::json!({ "private": { "otherApp": "message-1" } })),
        None
    );
    assert_eq!(
        event(serde_json::json!({ "private": { "threestrandsSourceMessage": " " } })),
        None
    );
    assert!(normalize_events(
        vec![organized_event(true)],
        "work@example.com",
        "primary",
        true
    )[0]
    .source_message_id
    .is_none());
}

#[test]
fn planning_source_tags_round_trip_privately_and_old_cached_events_still_load() {
    let key = "v1:contact:pat@example.org";
    let mut request = create_request(false, "");
    request.source_plan_key = Some(format!(" {key} "));
    let body = serde_json::to_value(create_body(&request)).unwrap();
    assert_eq!(
        body["extendedProperties"]["private"][SOURCE_PLAN_PROPERTY],
        key
    );
    for (scope, expected) in [("private", Some(key)), ("shared", None)] {
        let event: GoogleEvent = serde_json::from_value(serde_json::json!({
            "id": "check-in", "summary": "Check in with Pat",
            "start": {"dateTime": "2026-11-17T14:00:00Z"},
            "end": {"dateTime": "2026-11-17T14:30:00Z"},
            "extendedProperties": {scope: {SOURCE_PLAN_PROPERTY: key}}
        }))
        .unwrap();
        let normalized =
            normalize_events(vec![event], "work@example.com", "primary", true).remove(0);
        assert_eq!(normalized.source_plan_key.as_deref(), expected);
        assert!(normalized.source_task_id.is_none());
        let mut cached = serde_json::to_value(normalized).unwrap();
        cached.as_object_mut().unwrap().remove("sourcePlanKey");
        let previous: ScheduleEvent = serde_json::from_value(cached).unwrap();
        assert!(previous.source_plan_key.is_none());
    }
    for length in [
        MAX_EXTENDED_PROPERTY_VALUE_BYTES - 1,
        MAX_EXTENDED_PROPERTY_VALUE_BYTES,
        MAX_EXTENDED_PROPERTY_VALUE_BYTES + 1,
    ] {
        request.source_plan_key = Some("k".repeat(length));
        let body = serde_json::to_value(create_body(&request)).unwrap();
        assert_eq!(
            body.get("extendedProperties").is_some(),
            length <= MAX_EXTENDED_PROPERTY_VALUE_BYTES
        );
    }
}

#[test]
fn source_sender_and_domain_tags_skip_consumer_domains_and_round_trip_privately() {
    let tags_for = |sender: Option<&str>, message: Option<&str>| {
        let request = CreateCalendarEventRequest {
            source_message_id: message.map(str::to_string),
            source_sender: sender.map(str::to_string),
            ..create_request(false, "")
        };
        serde_json::to_value(create_body(&request))
            .unwrap()
            .get("extendedProperties")
            .cloned()
    };

    assert_eq!(
        tags_for(Some(" Info@NorthWay.org "), None),
        Some(serde_json::json!({
            "private": {
                "threestrandsSourceSender": "info@northway.org",
                "threestrandsSourceDomain": "northway.org"
            }
        }))
    );

    for consumer in [
        "alex@gmail.com",
        "alex@icloud.com",
        "alex@outlook.com",
        "alex@yahoo.com",
        "alex@proton.me",
    ] {
        assert_eq!(
            tags_for(Some(consumer), None),
            Some(serde_json::json!({
                "private": {
                    "threestrandsSourceSender": consumer
                }
            })),
            "consumer domain should not be stored for {consumer}"
        );
    }

    let too_long = format!(
        "{}@northway.org",
        "a".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES)
    );
    for invalid in [
        "not-an-email",
        "a@b",
        "bad @northway.org",
        too_long.as_str(),
    ] {
        assert_eq!(
            tags_for(Some(invalid), Some("message-1")),
            Some(serde_json::json!({
                "private": { "threestrandsSourceMessage": "message-1" }
            })),
            "invalid sender {invalid:?} should be skipped without dropping other tags"
        );
    }

    let normalize = |properties: serde_json::Value| {
        let event: GoogleEvent = serde_json::from_value(serde_json::json!({
            "id": "tagged", "summary": "Gathering",
            "start": {"dateTime": "2027-01-23T08:30:00-05:00"},
            "end": {"dateTime": "2027-01-23T09:00:00-05:00"},
            "extendedProperties": properties,
        }))
        .unwrap();
        normalize_events(vec![event], "work@example.com", "primary", true).remove(0)
    };

    let org = normalize(serde_json::json!({
        "private": {
            "threestrandsSourceSender": " Info@NorthWay.org ",
            "threestrandsSourceDomain": " NorthWay.org "
        }
    }));
    assert_eq!(org.source_sender.as_deref(), Some("info@northway.org"));
    assert_eq!(org.source_domain.as_deref(), Some("northway.org"));

    let derived = normalize(serde_json::json!({
        "private": { "threestrandsSourceSender": "events@northway.org" }
    }));
    assert_eq!(
        derived.source_sender.as_deref(),
        Some("events@northway.org")
    );
    assert_eq!(derived.source_domain.as_deref(), Some("northway.org"));

    let consumer = normalize(serde_json::json!({
        "private": {
            "threestrandsSourceSender": "alex@gmail.com",
            "threestrandsSourceDomain": "gmail.com"
        }
    }));
    assert_eq!(consumer.source_sender.as_deref(), Some("alex@gmail.com"));
    assert_eq!(consumer.source_domain, None);

    let shared_only = normalize(serde_json::json!({
        "shared": {
            "threestrandsSourceSender": "info@northway.org",
            "threestrandsSourceDomain": "northway.org"
        }
    }));
    assert_eq!(shared_only.source_sender, None);
    assert_eq!(shared_only.source_domain, None);

    let mut cached = serde_json::to_value(org).unwrap();
    cached.as_object_mut().unwrap().remove("sourceSender");
    cached.as_object_mut().unwrap().remove("sourceDomain");
    let previous: ScheduleEvent = serde_json::from_value(cached).unwrap();
    assert!(previous.source_sender.is_none());
    assert!(previous.source_domain.is_none());
}

#[test]
fn reads_the_booked_task_tag_only_from_private_properties() {
    let task = |properties: serde_json::Value| -> Option<String> {
        let event: GoogleEvent = serde_json::from_value(serde_json::json!({
                "id": "booked", "summary": "Write proposal",
                "start": {"dateTime": "2026-10-27T14:00:00-04:00"}, "end": {"dateTime": "2026-10-27T14:30:00-04:00"},
                "extendedProperties": properties,
            })).unwrap();
        normalize_events(vec![event], "work@example.com", "primary", true)
            .remove(0)
            .source_task_id
    };
    assert_eq!(
        task(serde_json::json!({ "private": { "threestrandsSourceTask": "task-1" } })).as_deref(),
        Some("task-1")
    );
    assert_eq!(
        task(serde_json::json!({ "shared": { "threestrandsSourceTask": "task-1" } })),
        None
    );
    assert_eq!(
        task(serde_json::json!({ "private": { "threestrandsSourceTask": "  " } })),
        None
    );
    assert_eq!(
        task(serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1" } })),
        None
    );
    assert_eq!(
            task(serde_json::json!({ "private": { "threestrandsSourceTask": "note:daily:2026-11-16:m1" } }))
                .as_deref(),
            Some("note:daily:2026-11-16:m1")
        );
}

#[test]
fn update_patch_sets_fields_and_clears_the_other_time_kind() {
    let current = serde_json::json!({ "attendees": [{ "email": "jane@example.com", "responseStatus": "accepted" }] });
    let timed = update_patch(&update_request(false), &current);
    assert_eq!(timed["summary"], "Planning");
    assert_eq!(timed["location"], "Room 4B");
    assert_eq!(timed["description"], "Agenda");
    assert_eq!(
        timed["start"],
        serde_json::json!({ "dateTime": "2026-09-18T09:00:00Z", "date": null })
    );
    assert_eq!(
        timed["end"],
        serde_json::json!({ "dateTime": "2026-09-18T10:00:00Z", "date": null })
    );
    assert_eq!(
        timed["attendees"],
        serde_json::json!([{ "email": "jane@example.com", "responseStatus": "accepted" }])
    );
    let all_day = update_patch(&update_request(true), &serde_json::json!({}));
    assert_eq!(
        all_day["start"],
        serde_json::json!({ "date": "2026-09-18", "dateTime": null })
    );
    assert_eq!(
        all_day["end"],
        serde_json::json!({ "date": "2026-09-19", "dateTime": null })
    );
    assert_eq!(
        all_day["attendees"],
        serde_json::json!([{ "email": "jane@example.com" }])
    );
}

pub fn series_request() -> UpdateCalendarEventRequest {
    let mut request = update_request(false);
    request.scope = EventChangeScope::Series;
    request.event_id = "primary:instance-1".into();
    request.start = "2026-07-06T10:00:00-06:00".into();
    request.end = "2026-07-06T11:00:00-06:00".into();
    request.attendees = vec!["jane@example.com".into(), "new@example.com".into()];
    request
}

pub fn denver_master() -> serde_json::Value {
    serde_json::json!({
        "id": "master-1", "summary": "Planning",
        "organizer": {"email": "work@example.com", "self": true},
        "attendees": [
            {"email": "work@example.com", "self": true, "responseStatus": "accepted"},
            {"email": "jane@example.com", "responseStatus": "accepted"}
        ],
        "start": {"dateTime": "2026-01-05T09:30:00-07:00", "timeZone": "America/Denver"},
        "end": {"dateTime": "2026-01-05T10:00:00-07:00", "timeZone": "America/Denver"}
    })
}

pub fn denver_instance() -> serde_json::Value {
    serde_json::json!({
        "id": "instance-1", "summary": "Planning",
        "organizer": {"email": "work@example.com", "self": true},
        "attendees": [{"email": "work@example.com", "self": true}],
        "recurringEventId": "master-1",
        "originalStartTime": {"dateTime": "2026-07-06T09:30:00-06:00", "timeZone": "America/Denver"},
        "start": {"dateTime": "2026-07-06T09:30:00-06:00", "timeZone": "America/Denver"},
        "end": {"dateTime": "2026-07-06T10:30:00-06:00", "timeZone": "America/Denver"}
    })
}

#[test]
fn update_requests_without_a_scope_mean_the_one_instance() {
    let base = serde_json::json!({
        "accountId": "work@example.com", "calendarId": "primary",
        "eventId": "primary:owned", "title": "Planning",
        "start": "2026-09-18T09:00:00Z", "end": "2026-09-18T10:00:00Z",
        "allDay": false, "location": "", "description": "", "attendees": []
    });
    let omitted: UpdateCalendarEventRequest = serde_json::from_value(base.clone()).unwrap();
    assert_eq!(omitted.scope, EventChangeScope::Instance);
    let mut series_value = base.clone();
    series_value["scope"] = serde_json::json!("series");
    let series: UpdateCalendarEventRequest = serde_json::from_value(series_value).unwrap();
    assert_eq!(series.scope, EventChangeScope::Series);
    let mut instance_value = base;
    instance_value["scope"] = serde_json::json!("instance");
    let instance: UpdateCalendarEventRequest = serde_json::from_value(instance_value).unwrap();
    assert_eq!(instance.scope, EventChangeScope::Instance);
}

type SeriesRecorded = std::sync::Arc<
    std::sync::Mutex<
        Vec<(
            String,
            String,
            HashMap<String, String>,
            Option<serde_json::Value>,
        )>,
    >,
>;

struct SeriesMock {
    instance: serde_json::Value,
    master: serde_json::Value,
    instances: Vec<serde_json::Value>,
    recorded: SeriesRecorded,
}

async fn series_instance_get(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
) -> axum::Json<serde_json::Value> {
    mock.recorded
        .lock()
        .unwrap()
        .push(("GET".into(), "instance-1".into(), HashMap::new(), None));
    axum::Json(mock.instance.clone())
}

async fn series_master_get(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
) -> axum::Json<serde_json::Value> {
    mock.recorded
        .lock()
        .unwrap()
        .push(("GET".into(), "master-1".into(), HashMap::new(), None));
    axum::Json(mock.master.clone())
}

async fn series_master_patch(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    mock.recorded.lock().unwrap().push((
        "PATCH".into(),
        "master-1".into(),
        query,
        Some(body.clone()),
    ));
    axum::Json(serde_json::json!({
        "id": "master-1",
        "summary": body.get("summary").cloned().unwrap_or(serde_json::Value::Null),
        "organizer": {"email": "work@example.com", "self": true},
        "attendees": body.get("attendees").cloned().unwrap_or(serde_json::json!([])),
        "start": body.get("start").cloned().unwrap_or(serde_json::json!({})),
        "end": body.get("end").cloned().unwrap_or(serde_json::json!({}))
    }))
}

async fn series_instance_delete(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> axum::http::StatusCode {
    mock.recorded
        .lock()
        .unwrap()
        .push(("DELETE".into(), "instance-1".into(), query, None));
    axum::http::StatusCode::NO_CONTENT
}

async fn series_master_delete(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> axum::http::StatusCode {
    mock.recorded
        .lock()
        .unwrap()
        .push(("DELETE".into(), "master-1".into(), query, None));
    axum::http::StatusCode::NO_CONTENT
}

async fn series_master_instances_get(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> axum::Json<serde_json::Value> {
    mock.recorded
        .lock()
        .unwrap()
        .push(("GET".into(), "master-1/instances".into(), query, None));
    axum::Json(serde_json::json!({ "items": mock.instances }))
}

async fn series_exception_delete(
    axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> axum::http::StatusCode {
    mock.recorded
        .lock()
        .unwrap()
        .push(("DELETE".into(), id, query, None));
    axum::http::StatusCode::NO_CONTENT
}

async fn serve_series_mock(
    instance: serde_json::Value,
    master: serde_json::Value,
) -> (String, tokio::task::JoinHandle<()>, SeriesRecorded) {
    serve_series_mock_with_instances(instance, master, Vec::new()).await
}

async fn serve_series_mock_with_instances(
    instance: serde_json::Value,
    master: serde_json::Value,
    instances: Vec<serde_json::Value>,
) -> (String, tokio::task::JoinHandle<()>, SeriesRecorded) {
    let recorded: SeriesRecorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mock = std::sync::Arc::new(SeriesMock {
        instance,
        master,
        instances,
        recorded: recorded.clone(),
    });
    let router = axum::Router::new()
        .route(
            "/calendars/primary/events/instance-1",
            axum::routing::get(series_instance_get).delete(series_instance_delete),
        )
        .route(
            "/calendars/primary/events/master-1",
            axum::routing::get(series_master_get)
                .patch(series_master_patch)
                .delete(series_master_delete),
        )
        .route(
            "/calendars/primary/events/master-1/instances",
            axum::routing::get(series_master_instances_get),
        )
        .route(
            "/calendars/primary/events/{id}",
            axum::routing::delete(series_exception_delete),
        )
        .with_state(mock);
    let (origin, server) = crate::test_util::serve(router).await;
    (origin, server, recorded)
}

fn series_urls(origin: &str) -> (url::Url, url::Url) {
    let base = url::Url::parse(&format!("{origin}/calendars/primary/events")).unwrap();
    let instance_url = event_url_at(&base, "instance-1").unwrap();
    (base, instance_url)
}

#[tokio::test]
async fn series_update_patches_the_master_with_send_updates_and_its_time_zone() {
    let (origin, server, recorded) = serve_series_mock(denver_instance(), denver_master()).await;
    let (base, instance_url) = series_urls(&origin);
    let event = update_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        &series_request(),
    )
    .await
    .unwrap();
    server.abort();
    // The series master comes back, under the master's own ID.
    assert_eq!(event.id, "primary:master-1");
    assert_eq!(event.start, "2026-01-05T10:00:00-07:00");
    assert_eq!(event.end, "2026-01-05T11:00:00-07:00");
    let recorded = recorded.lock().unwrap();
    let patches: Vec<_> = recorded.iter().filter(|entry| entry.0 == "PATCH").collect();
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].1, "master-1");
    assert_eq!(patches[0].2["sendUpdates"], "all");
    let body = patches[0].3.as_ref().unwrap();
    assert_eq!(
        body["start"],
        serde_json::json!({"dateTime": "2026-01-05T10:00:00-07:00", "date": null, "timeZone": "America/Denver"})
    );
    assert_eq!(
        body["end"],
        serde_json::json!({"dateTime": "2026-01-05T11:00:00-07:00", "date": null, "timeZone": "America/Denver"})
    );
    assert!(body["attendees"]
        .as_array()
        .unwrap()
        .iter()
        .any(|attendee| attendee["email"] == "jane@example.com"
            && attendee["responseStatus"] == "accepted"));
}

#[tokio::test]
async fn series_update_of_a_non_repeating_event_is_refused() {
    let mut instance = denver_instance();
    instance.as_object_mut().unwrap().remove("recurringEventId");
    let (origin, server, recorded) = serve_series_mock(instance, denver_master()).await;
    let (base, instance_url) = series_urls(&origin);
    let error = update_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        &series_request(),
    )
    .await
    .unwrap_err();
    server.abort();
    assert_eq!(error.message(), DOES_NOT_REPEAT);
    assert!(recorded
        .lock()
        .unwrap()
        .iter()
        .all(|entry| entry.0 != "PATCH"));
}

#[tokio::test]
async fn series_update_refuses_a_master_this_account_does_not_organize() {
    let mut master = denver_master();
    master["organizer"] = serde_json::json!({"email": "other@example.com", "self": false});
    let (origin, server, recorded) = serve_series_mock(denver_instance(), master).await;
    let (base, instance_url) = series_urls(&origin);
    let error = update_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        &series_request(),
    )
    .await
    .unwrap_err();
    server.abort();
    assert_eq!(error.message(), "Only events you organize can be changed");
    assert!(recorded
        .lock()
        .unwrap()
        .iter()
        .all(|entry| entry.0 != "PATCH"));
}

#[tokio::test]
async fn series_delete_targets_the_master_and_instance_delete_the_instance() {
    let (origin, server, recorded) = serve_series_mock(denver_instance(), denver_master()).await;
    let (base, instance_url) = series_urls(&origin);
    let client = calendar_client().unwrap();
    let series = delete_event_at(
        &client,
        "test-token",
        &base,
        &instance_url,
        EventDeleteScope::Series,
    )
    .await
    .unwrap();
    assert_eq!(series.as_deref(), Some("master-1"));
    let instance = delete_event_at(
        &client,
        "test-token",
        &base,
        &instance_url,
        EventDeleteScope::Instance,
    )
    .await
    .unwrap();
    assert_eq!(instance, None);
    server.abort();
    let recorded = recorded.lock().unwrap();
    let deletes: Vec<_> = recorded
        .iter()
        .filter(|entry| entry.0 == "DELETE")
        .collect();
    assert_eq!(deletes.len(), 2);
    assert_eq!(deletes[0].1, "master-1");
    assert_eq!(deletes[0].2["sendUpdates"], "all");
    assert_eq!(deletes[1].1, "instance-1");
    assert_eq!(deletes[1].2["sendUpdates"], "all");
}

#[tokio::test]
async fn following_delete_truncates_master_and_cleans_up_future_owned_exceptions() {
    let mut master = denver_master();
    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY;COUNT=20"]);
    let instances = vec![
        serde_json::json!({
            "id": "earlier-exc",
            "status": "confirmed",
            "organizer": {"email": "work@example.com", "self": true},
            "originalStartTime": {"dateTime": "2026-06-29T09:30:00-06:00"}
        }),
        serde_json::json!({
            "id": "cancelled-exc",
            "status": "cancelled",
            "organizer": {"email": "work@example.com", "self": true},
            "originalStartTime": {"dateTime": "2026-07-06T09:30:00-06:00"}
        }),
        serde_json::json!({
            "id": "foreign-exc",
            "status": "confirmed",
            "organizer": {"email": "other@example.com", "self": false},
            "originalStartTime": {"dateTime": "2026-07-13T09:30:00-06:00"}
        }),
        serde_json::json!({
            "id": "future-exc",
            "status": "confirmed",
            "organizer": {"email": "work@example.com", "self": true},
            "originalStartTime": {"dateTime": "2026-07-20T09:30:00-06:00"}
        }),
    ];
    let (origin, server, recorded) =
        serve_series_mock_with_instances(denver_instance(), master, instances).await;
    let (base, instance_url) = series_urls(&origin);
    let result = delete_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        EventDeleteScope::Following,
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(result.as_deref(), Some("master-1"));
    let recorded = recorded.lock().unwrap();
    let patches: Vec<_> = recorded.iter().filter(|entry| entry.0 == "PATCH").collect();
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].1, "master-1");
    assert_eq!(patches[0].2["sendUpdates"], "all");
    assert_eq!(
        patches[0].3.as_ref().unwrap()["recurrence"],
        serde_json::json!(["RRULE:FREQ=WEEKLY;UNTIL=20260706T152959Z"])
    );
    let deletes: Vec<_> = recorded
        .iter()
        .filter(|entry| entry.0 == "DELETE")
        .collect();
    assert_eq!(deletes.len(), 1);
    assert_eq!(deletes[0].1, "future-exc");
    assert_eq!(deletes[0].2["sendUpdates"], "all");
}

#[tokio::test]
async fn following_delete_of_first_occurrence_deletes_the_master() {
    let mut master = denver_master();
    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY"]);
    let mut first = denver_instance();
    first["originalStartTime"] = serde_json::json!({"dateTime": "2026-01-05T09:30:00-07:00"});
    let (origin, server, recorded) = serve_series_mock(first, master).await;
    let (base, instance_url) = series_urls(&origin);
    let result = delete_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        EventDeleteScope::Following,
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(result.as_deref(), Some("master-1"));
    let recorded = recorded.lock().unwrap();
    assert!(recorded.iter().all(|entry| entry.0 != "PATCH"));
    let deletes: Vec<_> = recorded
        .iter()
        .filter(|entry| entry.0 == "DELETE")
        .collect();
    assert_eq!(deletes.len(), 1);
    assert_eq!(deletes[0].1, "master-1");
    assert_eq!(deletes[0].2["sendUpdates"], "all");
}

#[tokio::test]
async fn following_delete_refuses_non_repeating_and_non_owned_events() {
    let mut non_repeating = denver_instance();
    non_repeating
        .as_object_mut()
        .unwrap()
        .remove("recurringEventId");
    let (origin, server, recorded) = serve_series_mock(non_repeating, denver_master()).await;
    let (base, instance_url) = series_urls(&origin);
    let err = delete_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        EventDeleteScope::Following,
    )
    .await
    .unwrap_err();
    server.abort();
    assert_eq!(err.message(), DOES_NOT_REPEAT);
    assert!(recorded
        .lock()
        .unwrap()
        .iter()
        .all(|entry| entry.0 != "PATCH" && entry.0 != "DELETE"));

    let mut foreign_master = denver_master();
    foreign_master["organizer"] = serde_json::json!({"email": "other@example.com", "self": false});
    foreign_master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY"]);
    let (origin, server, recorded) = serve_series_mock(denver_instance(), foreign_master).await;
    let (base, instance_url) = series_urls(&origin);
    let err = delete_event_at(
        &calendar_client().unwrap(),
        "test-token",
        &base,
        &instance_url,
        EventDeleteScope::Following,
    )
    .await
    .unwrap_err();
    server.abort();
    assert_eq!(err.message(), "Only events you organize can be changed");
    assert!(recorded
        .lock()
        .unwrap()
        .iter()
        .all(|entry| entry.0 != "PATCH" && entry.0 != "DELETE"));
}

#[test]
fn reads_only_the_calendar_owners_response_and_builds_a_scoped_patch() {
    for status in ["accepted", "declined", "tentative", "needsAction"] {
        let attendees: Vec<GoogleAttendee> = serde_json::from_value(serde_json::json!([
            {"email": "guest@example.com", "responseStatus": "accepted"},
            {"email": "me@example.com", "self": true, "responseStatus": status}
        ]))
        .unwrap();
        assert_eq!(
            self_response(&attendees, "me@example.com"),
            (Some(status.into()), true)
        );
        assert_eq!(
            self_response(&attendees, "other@example.com"),
            (None, false)
        );
    }
    let attendees: Vec<GoogleAttendee> = serde_json::from_value(serde_json::json!([
        {"email": "guest@example.com", "responseStatus": "accepted"}
    ]))
    .unwrap();
    assert_eq!(self_response(&attendees, "me@example.com"), (None, false));
    let patch = serde_json::to_value(ResponsePatch {
        attendees_omitted: true,
        attendees: vec![ResponseAttendee {
            email: "me@example.com",
            response_status: "tentative",
        }],
    })
    .unwrap();
    assert_eq!(
        patch,
        serde_json::json!({
            "attendeesOmitted": true,
            "attendees": [{"email": "me@example.com", "responseStatus": "tentative"}]
        })
    );
    assert_eq!(
        event_url("team@example.com", "event/one").unwrap().as_str(),
        "https://www.googleapis.com/calendar/v3/calendars/team%40example.com/events/event%2Fone"
    );
}

#[test]
fn reads_event_people_from_google_json_and_bounds_them() {
    let event: GoogleEvent = serde_json::from_value(serde_json::json!({
            "id": "e1",
            "start": {"dateTime": "2026-09-18T09:30:00Z"},
            "end": {"dateTime": "2026-09-18T10:00:00Z"},
            "organizer": {"email": "me@example.com", "self": true},
            "attendees": [{"email": "bob@example.com", "responseStatus": "accepted"}, {"email": "not-an-address"}],
        }))
        .unwrap();
    assert_eq!(
        event_people(event.organizer.as_ref(), &event.attendees),
        vec!["bob@example.com"]
    );
    let without_people: GoogleEvent = serde_json::from_value(serde_json::json!({
        "id": "e2", "start": {"date": "2026-09-18"}, "end": {"date": "2026-09-19"},
    }))
    .unwrap();
    assert!(event_people(without_people.organizer.as_ref(), &without_people.attendees).is_empty());

    let attendees = |count: usize| {
        (0..count)
            .map(|index| GoogleAttendee {
                email: Some(format!("person{index}@example.com")),
                display_name: None,
                response_status: None,
                is_self: false,
                resource: false,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        event_people(None, &attendees(MAX_EVENT_ATTENDEES - 1)).len(),
        MAX_EVENT_ATTENDEES - 1
    );
    assert_eq!(
        event_people(None, &attendees(MAX_EVENT_ATTENDEES)).len(),
        MAX_EVENT_ATTENDEES
    );
    assert_eq!(
        event_people(None, &attendees(MAX_EVENT_ATTENDEES + 1)).len(),
        MAX_EVENT_ATTENDEES
    );
}

#[test]
fn organizer_is_kept_for_self_and_other_organizers() {
    let google_event = |organizer: Option<serde_json::Value>| {
        let mut value = serde_json::json!({
            "id": "e1",
            "summary": "Planning",
            "start": {"dateTime": "2026-09-18T09:30:00Z"},
            "end": {"dateTime": "2026-09-18T10:00:00Z"},
            "attendees": [{"email": "guest@example.com"}],
        });
        if let Some(organizer) = organizer {
            value["organizer"] = organizer;
        }
        serde_json::from_value::<GoogleEvent>(value).unwrap()
    };
    let normalized = |organizer: Option<serde_json::Value>| {
        normalize_events(
            vec![google_event(organizer)],
            "me@example.com",
            "primary",
            true,
        )
        .remove(0)
    };

    // Self-organized: the organizer is kept (lowercased) even though
    // attendees still leave the calendar owner out.
    let self_organized = normalized(Some(
        serde_json::json!({"email": " Me@Example.com ", "self": true}),
    ));
    assert_eq!(self_organized.organizer.as_deref(), Some("me@example.com"));
    assert_eq!(self_organized.attendees, vec!["guest@example.com"]);
    assert!(self_organized.can_edit);

    // Organized by someone else: kept too, and not editable here.
    let other_organized = normalized(Some(
        serde_json::json!({"email": "Boss@Example.com", "self": false}),
    ));
    assert_eq!(
        other_organized.organizer.as_deref(),
        Some("boss@example.com")
    );
    assert_eq!(
        other_organized.attendees,
        vec!["boss@example.com", "guest@example.com"]
    );
    assert!(!other_organized.can_edit);

    // Missing organizer, and one whose address has no `@`, read as none.
    assert_eq!(normalized(None).organizer, None);
    assert_eq!(
        normalized(Some(serde_json::json!({"email": "not-an-address"}))).organizer,
        None
    );
    assert_eq!(
        normalized(Some(serde_json::json!({"self": true}))).organizer,
        None
    );
}

#[test]
fn maps_calendar_list_entries_for_selection_ui() {
    let options = calendar_options(
        vec![
            GoogleCalendarListEntry {
                id: "primary@example.com".into(),
                summary: "My calendar".into(),
                primary: true,
                access_role: "owner".into(),
            },
            GoogleCalendarListEntry {
                id: "team@example.com".into(),
                summary: "Team".into(),
                primary: false,
                access_role: "reader".into(),
            },
        ],
        "work@example.com",
    );

    assert_eq!(options.len(), 2);
    assert_eq!(options[0].name, "My calendar");
    assert!(options[0].primary);
    assert!(options[0].writable);
    assert!(!options[1].writable);
    assert_eq!(options[1].account_id, "work@example.com");
}

#[test]
fn google_calendar_access_role_controls_writable_options() {
    let entry: GoogleCalendarListEntry = serde_json::from_value(serde_json::json!({
        "id": "team@example.com", "summary": "Team", "accessRole": "writer"
    }))
    .unwrap();
    assert!(calendar_options(vec![entry], "work@example.com")[0].writable);
}

#[test]
fn create_payload_preserves_times_description_and_attendees() {
    let payload = GoogleCreateEvent {
        summary: "Planning",
        description: "Agenda",
        location: "",
        start: GoogleCreateEventTime::new("2026-09-22T09:00:00Z", false),
        end: GoogleCreateEventTime::new("2026-09-22T10:00:00Z", false),
        attendees: vec![GoogleCreateAttendee {
            email: "guest@example.com",
        }],
        extended_properties: None,
    };
    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        serde_json::json!({
            "summary": "Planning", "description": "Agenda",
            "start": { "dateTime": "2026-09-22T09:00:00Z" },
            "end": { "dateTime": "2026-09-22T10:00:00Z" },
            "attendees": [{ "email": "guest@example.com" }],
        })
    );
}

#[test]
fn builds_encoded_event_urls_without_empty_segments() {
    let url = events_url("person@example.com").unwrap().unwrap();
    assert_eq!(
        url.as_str(),
        "https://www.googleapis.com/calendar/v3/calendars/person%40example.com/events"
    );

    let group_url = events_url("team#contacts@group.v.calendar.google.com")
        .unwrap()
        .unwrap();
    assert!(group_url
        .as_str()
        .ends_with("team%23contacts%40group.v.calendar.google.com/events"));
    assert!(!group_url.path().contains("calendars//"));
}

#[test]
fn does_not_build_an_event_url_for_an_empty_calendar_id() {
    assert_eq!(events_url("").unwrap(), None);
    assert_eq!(events_url("   ").unwrap(), None);
}

#[tokio::test]
async fn discovers_hidden_holiday_subscriptions_on_later_calendar_list_pages() {
    use axum::{extract::Query, routing::get, Json, Router};
    let router = Router::new().route("/calendars", get(|Query(query): Query<HashMap<String, String>>| async move {
            assert_eq!(query.get("showHidden").map(String::as_str), Some("true"));
            if query.contains_key("pageToken") {
                Json(serde_json::json!({"items":[{"id":"en.usa#holiday@group.v.calendar.google.com","summary":"Holidays","hidden":true}]}))
            } else {
                Json(serde_json::json!({"nextPageToken":"page2","items":[{"id":"me@example.com","summary":"Primary","primary":true}]}))
            }
        }));
    let (origin, server) = crate::test_util::serve(router).await;
    let url = format!("{origin}/calendars");
    let entries = fetch_calendar_list_pages(&reqwest::Client::new(), "token", &url)
        .await
        .unwrap();
    server.abort();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].primary);
    assert!(is_holiday_calendar(&entries[1].id));
}

fn counted_event() -> serde_json::Value {
    serde_json::json!({
        "id": "evt-1",
        "iCalUID": "uid-1",
        "status": "confirmed",
        "transparency": "opaque",
        "eventType": "default",
        "start": {"dateTime": "2099-09-21T14:00:00Z"},
        "end": {"dateTime": "2099-09-21T15:00:00Z"},
        "attendees": [{"self": true, "responseStatus": "accepted"}]
    })
}

fn counted(events: Vec<serde_json::Value>, zone: &str) -> Vec<(chrono::NaiveDate, u32)> {
    let parsed: Vec<MeetingCountEvent> = events
        .into_iter()
        .map(|event| {
            MeetingCountEvent::from(
                serde_json::from_value::<GoogleMeetingCountEvent>(event).unwrap(),
            )
        })
        .collect();
    count_meetings_per_day(&parsed, zone.parse().unwrap())
}

fn day(month_day: (i32, u32, u32)) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(month_day.0, month_day.1, month_day.2).unwrap()
}

#[test]
fn daily_limit_counts_only_ordinary_timed_opaque_meetings() {
    assert_eq!(
        counted(vec![counted_event()], "UTC"),
        vec![(day((2099, 9, 21)), 1)]
    );
    // Absent transparency and eventType still count, as does a tentative
    // answer and another guest declining.
    let mutations: [fn(&mut serde_json::Value); 4] = [
        |event: &mut serde_json::Value| {
            event.as_object_mut().unwrap().remove("transparency");
        },
        |event: &mut serde_json::Value| {
            event.as_object_mut().unwrap().remove("eventType");
        },
        |event: &mut serde_json::Value| {
            event["attendees"][0]["responseStatus"] = serde_json::json!("tentative");
        },
        |event: &mut serde_json::Value| {
            event["attendees"] = serde_json::json!([{"responseStatus": "declined"}]);
        },
    ];
    for mutate in mutations {
        let mut event = counted_event();
        mutate(&mut event);
        assert_eq!(counted(vec![event], "UTC"), vec![(day((2099, 9, 21)), 1)]);
    }
    // Transparent, cancelled, declined-by-me, all-day, non-default event
    // types, and malformed times never count.
    let mut skipped = vec![counted_event(); 12];
    skipped[0]["transparency"] = serde_json::json!("transparent");
    skipped[1]["status"] = serde_json::json!("cancelled");
    skipped[2]["attendees"] = serde_json::json!([{"self": true, "responseStatus": "declined"}]);
    skipped[3]["start"] = serde_json::json!({"date": "2099-09-21"});
    skipped[3]["end"] = serde_json::json!({"date": "2099-09-22"});
    for (index, event_type) in [
        "focusTime",
        "outOfOffice",
        "workingLocation",
        "birthday",
        "fromGmail",
    ]
    .iter()
    .enumerate()
    {
        skipped[4 + index]["eventType"] = serde_json::json!(event_type);
    }
    skipped[9]["start"]["dateTime"] = serde_json::json!("invalid");
    skipped[10]["end"] = serde_json::json!({"dateTime": "2099-09-21T13:00:00Z"});
    skipped[11].as_object_mut().unwrap().remove("start");
    for event in skipped {
        assert_eq!(counted(vec![event], "UTC"), vec![]);
    }
}

#[test]
fn daily_limit_deduplicates_copies_but_counts_recurring_instances() {
    // The same meeting on two calendars: one iCalUID and start, two ids.
    let mut copy = counted_event();
    copy["id"] = serde_json::json!("evt-copy");
    assert_eq!(
        counted(vec![counted_event(), copy], "UTC"),
        vec![(day((2099, 9, 21)), 1)]
    );
    // Instances of one series share the iCalUID but start a day apart.
    let mut instance = counted_event();
    instance["id"] = serde_json::json!("evt-2");
    instance["start"] = serde_json::json!({"dateTime": "2099-09-22T14:00:00Z"});
    instance["end"] = serde_json::json!({"dateTime": "2099-09-22T15:00:00Z"});
    assert_eq!(
        counted(vec![counted_event(), instance], "UTC"),
        vec![(day((2099, 9, 21)), 1), (day((2099, 9, 22)), 1)]
    );
    // Without an iCalUID the event id is the identity.
    let mut bare = counted_event();
    bare.as_object_mut().unwrap().remove("iCalUID");
    assert_eq!(
        counted(vec![bare.clone(), bare], "UTC"),
        vec![(day((2099, 9, 21)), 1)]
    );
}

#[test]
fn daily_limit_counts_each_local_day_a_meeting_spans() {
    let mut overnight = counted_event();
    overnight["start"] = serde_json::json!({"dateTime": "2099-09-21T23:00:00Z"});
    overnight["end"] = serde_json::json!({"dateTime": "2099-09-22T01:00:00Z"});
    assert_eq!(
        counted(vec![overnight], "UTC"),
        vec![(day((2099, 9, 21)), 1), (day((2099, 9, 22)), 1)]
    );
    // Ending at local midnight occupies only the first day.
    let mut to_midnight = counted_event();
    to_midnight["start"] = serde_json::json!({"dateTime": "2099-09-21T23:00:00Z"});
    to_midnight["end"] = serde_json::json!({"dateTime": "2099-09-22T00:00:00Z"});
    assert_eq!(
        counted(vec![to_midnight], "UTC"),
        vec![(day((2099, 9, 21)), 1)]
    );
    // Days are local to the profile zone: 01:00Z is the prior evening in
    // New York.
    let mut early = counted_event();
    early["start"] = serde_json::json!({"dateTime": "2099-09-21T01:00:00Z"});
    early["end"] = serde_json::json!({"dateTime": "2099-09-21T02:00:00Z"});
    assert_eq!(
        counted(vec![early], "America/New_York"),
        vec![(day((2099, 9, 20)), 1)]
    );
}

#[tokio::test]
async fn meeting_count_fetch_reads_every_page() {
    use axum::{extract::Query, routing::get, Json, Router};
    async fn page(Query(query): Query<HashMap<String, String>>) -> Json<serde_json::Value> {
        assert_eq!(query["timeMin"], "2099-09-21T00:00:00Z");
        assert_eq!(query["timeMax"], "2099-09-22T00:00:00Z");
        assert_eq!(query["timeZone"], "UTC");
        assert_eq!(query["singleEvents"], "true");
        assert!(query["fields"].contains("iCalUID"));
        if query.contains_key("pageToken") {
            assert_eq!(query["pageToken"], "second");
            Json(serde_json::json!({"items":[counted_event()]}))
        } else {
            Json(serde_json::json!({"items":[],"nextPageToken":"second"}))
        }
    }
    let (origin, server) = crate::test_util::serve(Router::new().route("/events", get(page))).await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let events = fetch_meeting_count_pages(
        &reqwest::Client::new(),
        "test-token",
        url,
        "2099-09-21T00:00:00Z",
        "2099-09-22T00:00:00Z",
        "UTC",
    )
    .await
    .unwrap();
    server.abort();
    assert_eq!(events.len(), 1);
    assert_eq!(
        count_meetings_per_day(&events, "UTC".parse().unwrap()),
        vec![(day((2099, 9, 21)), 1)]
    );
}

#[tokio::test]
async fn meeting_count_fetch_reports_an_unreadable_calendar_as_an_error() {
    use axum::{http::StatusCode, routing::get, Router};
    let (origin, server) = crate::test_util::serve(Router::new().route(
        "/events",
        get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "broken") }),
    ))
    .await;
    let url = url::Url::parse(&format!("{origin}/events")).unwrap();
    let result = fetch_meeting_count_pages(
        &reqwest::Client::new(),
        "test-token",
        url,
        "2099-09-21T00:00:00Z",
        "2099-09-22T00:00:00Z",
        "UTC",
    )
    .await;
    server.abort();
    assert!(result.is_err());
}

#[test]
fn only_a_rejected_refresh_maps_to_reauthentication_required() {
    let reauth: CalendarError =
        AccessTokenError::ReauthenticationRequired("invalid_grant".into()).into();
    assert!(matches!(
        reauth,
        CalendarError::ReauthenticationRequired(ref message) if message == "invalid_grant"
    ));
    assert!(reauth.needs_reconnect());
    assert!(!reauth.is_unsupported());
    assert_eq!(reauth.to_string(), "invalid_grant");
    assert_eq!(String::from(reauth.clone()), "invalid_grant");
    let app_error: crate::AppError = reauth.into();
    assert_eq!(app_error.to_string(), "invalid_grant");

    let transient: CalendarError = AccessTokenError::Transient("offline".into()).into();
    assert!(matches!(transient, CalendarError::Transient(ref message) if message == "offline"));
    assert!(!transient.needs_reconnect());
    assert!(!transient.is_unsupported());
    assert_eq!(transient.to_string(), "offline");

    // A calendarList fetch failure (e.g. an HTTP 401) arrives as a plain
    // string and must not force a reconnect.
    let other: CalendarError = "401 Unauthorized".into();
    assert!(matches!(other, CalendarError::Other(_)));
    assert!(!other.needs_reconnect());
    assert!(!other.is_unsupported());
    assert_eq!(other.to_string(), "401 Unauthorized");

    let unsupported = CalendarError::Unsupported("not here".into());
    assert!(unsupported.is_unsupported());
    assert!(!unsupported.needs_reconnect());
    assert_eq!(unsupported.message(), "not here");

    let not_found = CalendarError::NotFound("gone".into());
    assert!(!not_found.needs_reconnect());
    assert!(!not_found.is_unsupported());
    assert_eq!(not_found.message(), "gone");

    // HTTP statuses classify by kind, keeping the caller's exact message:
    // 429/5xx transient, 404/410 not found, everything else (401 included)
    // other, so a transient API 401 never forces a reconnect.
    let message = "Google Calendar request failed (401 Unauthorized).".to_string();
    assert!(matches!(
        calendar_error_for_status(reqwest::StatusCode::TOO_MANY_REQUESTS, message.clone()),
        CalendarError::Transient(ref text) if *text == message
    ));
    assert!(matches!(
        calendar_error_for_status(reqwest::StatusCode::INTERNAL_SERVER_ERROR, message.clone()),
        CalendarError::Transient(ref text) if *text == message
    ));
    assert!(matches!(
        calendar_error_for_status(reqwest::StatusCode::NOT_FOUND, message.clone()),
        CalendarError::NotFound(ref text) if *text == message
    ));
    assert!(matches!(
        calendar_error_for_status(reqwest::StatusCode::GONE, message.clone()),
        CalendarError::NotFound(ref text) if *text == message
    ));
    assert!(matches!(
        calendar_error_for_status(reqwest::StatusCode::UNAUTHORIZED, message.clone()),
        CalendarError::Other(ref text) if *text == message
    ));
    assert!(matches!(
        calendar_error_for_status(reqwest::StatusCode::FORBIDDEN, message),
        CalendarError::Other(_)
    ));
}

#[tokio::test]
async fn checked_json_classifies_http_statuses_and_decode_errors() {
    use axum::{http::StatusCode, routing::get, Router};
    let (origin, server) = crate::test_util::serve(
        Router::new()
            .route("/bad-json", get(|| async { (StatusCode::OK, "{not json") }))
            .route(
                "/missing",
                get(|| async { (StatusCode::NOT_FOUND, "missing") }),
            )
            .route("/gone", get(|| async { (StatusCode::GONE, "gone") }))
            .route(
                "/limited",
                get(|| async { (StatusCode::TOO_MANY_REQUESTS, "slow") }),
            )
            .route(
                "/fault",
                get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "boom") }),
            )
            .route(
                "/unauth",
                get(|| async { (StatusCode::UNAUTHORIZED, "denied") }),
            ),
    )
    .await;
    let client = reqwest::Client::new();
    let call = |path: &str| {
        let client = &client;
        let url = format!("{origin}{path}");
        async move {
            let response = client.get(url).send().await.unwrap();
            checked_json::<serde_json::Value>(response)
                .await
                .unwrap_err()
        }
    };
    assert!(matches!(call("/bad-json").await, CalendarError::Other(_)));
    assert!(matches!(call("/missing").await, CalendarError::NotFound(_)));
    assert!(matches!(call("/gone").await, CalendarError::NotFound(_)));
    assert!(matches!(
        call("/limited").await,
        CalendarError::Transient(_)
    ));
    assert!(matches!(call("/fault").await, CalendarError::Transient(_)));
    let unauth = call("/unauth").await;
    assert!(matches!(unauth, CalendarError::Other(_)));
    assert!(!unauth.needs_reconnect());
    server.abort();
}

#[test]
fn google_provider_reports_full_capabilities_and_holiday_override() {
    let provider = GoogleCalendarProvider::new(OAuthCredential::in_memory_for_test(
        "http://127.0.0.1:1/token",
        crate::auth::Tokens {
            access_token: "token".into(),
            refresh_token: None,
            expires_at: u64::MAX,
        },
    ));
    assert_eq!(
        provider.capabilities(),
        CalendarCapabilities {
            writable: true,
            supports_rsvp: true,
            supports_following_delete: true,
            supports_guest_availability: true,
            supports_created_between: true,
            supports_location_search: true,
            auto_holiday_feeds: true,
        }
    );
    assert!(provider.is_holiday_calendar("en.usa#holiday@group.v.calendar.google.com"));
    assert!(!provider.is_holiday_calendar("primary"));
}

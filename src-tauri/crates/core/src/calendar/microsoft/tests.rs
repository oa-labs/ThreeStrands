use super::recurrence::{graph_recurrence_lines, series_update_patch};
use super::*;
use crate::auth::{OAuthCredential, Tokens};
use crate::calendar::{CalendarError, CalendarProvider};
use crate::models::{
    CreateCalendarEventRequest, EventChangeScope, EventDeleteScope, UpdateCalendarEventRequest,
};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::{Json, Router};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const WINDOW_MIN: &str = "2026-09-18T00:00:00Z";
const WINDOW_MAX: &str = "2026-09-20T00:00:00Z";
const ACCOUNT: &str = "me@example.com";
const CALENDAR: &str = "cal";

fn test_credential() -> OAuthCredential {
    OAuthCredential::in_memory_microsoft_for_test(
        "http://127.0.0.1/token",
        Tokens {
            access_token: "test-token".into(),
            refresh_token: Some("refresh-token".into()),
            expires_at: u64::MAX,
        },
    )
}

fn test_provider(origin: &str) -> MicrosoftCalendarProvider {
    MicrosoftCalendarProvider::with_base_url(test_credential(), &format!("{origin}/v1.0/me"))
        .unwrap()
}

fn recorded_waits(provider: &MicrosoftCalendarProvider) -> Vec<Duration> {
    provider
        .wait_recorder()
        .map(|recorder| recorder.lock().unwrap().clone())
        .unwrap_or_default()
}

/// A timed Graph event this account organizes, in New York wall time.
fn graph_event(id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "subject": "Planning",
        "iCalUId": format!("{id}@uid.example"),
        "isAllDay": false,
        "isCancelled": false,
        "isOrganizer": true,
        "responseRequested": false,
        "showAs": "busy",
        "start": { "dateTime": "2026-09-18T09:30:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2026-09-18T10:00:00", "timeZone": "America/New_York" },
        "organizer": {
            "emailAddress": { "address": "me@example.com", "name": "Me" },
            "type": "organizer"
        },
        "attendees": [
            { "emailAddress": { "address": "me@example.com", "name": "Me" },
              "type": "organizer", "status": { "response": "organizer" } },
            { "emailAddress": { "address": "Jane@Example.com", "name": "Jane Diaz" },
              "type": "required", "status": { "response": "accepted" } }
        ],
        "responseStatus": { "response": "organizer" }
    })
}

fn typed(value: serde_json::Value) -> MicrosoftEvent {
    serde_json::from_value(value).unwrap()
}

fn normalized(value: serde_json::Value, writable: bool) -> ScheduleEvent {
    normalize_event(typed(value), ACCOUNT, CALENDAR, writable).unwrap()
}

fn normalized_opt(value: serde_json::Value, writable: bool) -> Option<ScheduleEvent> {
    normalize_event(typed(value), ACCOUNT, CALENDAR, writable)
}

fn graph_time(date_time: &str, time_zone: &str) -> GraphDateTimeTimeZone {
    GraphDateTimeTimeZone {
        date_time: Some(date_time.into()),
        time_zone: Some(time_zone.into()),
    }
}

#[test]
fn timezone_conversion_handles_iana_summer_and_winter() {
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-07-18T09:30:00", "America/New_York")).unwrap(),
        "2026-07-18T09:30:00-04:00"
    );
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-01-18T09:30:00", "America/New_York")).unwrap(),
        "2026-01-18T09:30:00-05:00"
    );
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-09-18T09:30:00", "America/Los_Angeles")).unwrap(),
        "2026-09-18T09:30:00-07:00"
    );
}

#[test]
fn timezone_conversion_handles_windows_names_case_insensitively() {
    let cases = [
        (
            "2026-01-18T09:30:00",
            "Eastern Standard Time",
            "2026-01-18T09:30:00-05:00",
        ),
        (
            "2026-07-18T09:30:00",
            "eastern standard time",
            "2026-07-18T09:30:00-04:00",
        ),
        (
            "2026-07-18T09:30:00",
            "Pacific Standard Time",
            "2026-07-18T09:30:00-07:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Mountain Standard Time",
            "2026-01-18T09:30:00-07:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Central Standard Time",
            "2026-01-18T09:30:00-06:00",
        ),
        (
            "2026-07-18T09:30:00",
            "GMT Standard Time",
            "2026-07-18T09:30:00+01:00",
        ),
        (
            "2026-01-18T09:30:00",
            "W. Europe Standard Time",
            "2026-01-18T09:30:00+01:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Romance Standard Time",
            "2026-01-18T09:30:00+01:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Central European Standard Time",
            "2026-01-18T09:30:00+01:00",
        ),
        (
            "2026-01-18T09:30:00",
            "India Standard Time",
            "2026-01-18T09:30:00+05:30",
        ),
        (
            "2026-01-18T09:30:00",
            "China Standard Time",
            "2026-01-18T09:30:00+08:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Tokyo Standard Time",
            "2026-01-18T09:30:00+09:00",
        ),
        (
            "2026-01-18T09:30:00",
            "AUS Eastern Standard Time",
            "2026-01-18T09:30:00+11:00",
        ),
        (
            "2026-07-18T09:30:00",
            "New Zealand Standard Time",
            "2026-07-18T09:30:00+12:00",
        ),
        ("2026-01-18T09:30:00", "UTC", "2026-01-18T09:30:00Z"),
        (
            "2026-01-18T09:30:00",
            "Coordinated Universal Time",
            "2026-01-18T09:30:00Z",
        ),
        ("2026-01-18T09:30:00", "GMT", "2026-01-18T09:30:00Z"),
    ];
    for (date_time, zone, expected) in cases {
        assert_eq!(
            convert_graph_datetime(&graph_time(date_time, zone)).unwrap(),
            expected,
            "zone {zone}"
        );
    }
}

#[test]
fn timezone_conversion_handles_fractional_seconds_and_rfc3339() {
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-09-18T09:30:00.0000000", "UTC")).unwrap(),
        "2026-09-18T09:30:00Z"
    );
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-09-18T09:30:00.5", "UTC")).unwrap(),
        "2026-09-18T09:30:00Z"
    );
    // An offset-carrying value renders as written, ignoring the named zone.
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-09-18T09:30:00-07:00", "America/New_York"))
            .unwrap(),
        "2026-09-18T09:30:00-07:00"
    );
}

#[test]
fn timezone_conversion_refuses_unknown_and_gap_times() {
    assert!(
        convert_graph_datetime(&graph_time("2026-09-18T09:30:00", "Mars Standard Time")).is_err()
    );
    // 2026-03-08T02:30 does not exist in New York (spring forward).
    assert!(
        convert_graph_datetime(&graph_time("2026-03-08T02:30:00", "America/New_York")).is_err()
    );
    // 2026-11-01T01:30 happens twice; the first (EDT) instant wins.
    assert_eq!(
        convert_graph_datetime(&graph_time("2026-11-01T01:30:00", "America/New_York")).unwrap(),
        "2026-11-01T01:30:00-04:00"
    );
    // An absent zone reads as UTC.
    let unnamed = GraphDateTimeTimeZone {
        date_time: Some("2026-09-18T09:30:00".into()),
        time_zone: None,
    };
    assert_eq!(
        convert_graph_datetime(&unnamed).unwrap(),
        "2026-09-18T09:30:00Z"
    );
}

#[test]
fn windows_timezone_table_covers_the_added_cldr_ids() {
    let cases = [
        ("US Eastern Standard Time", "America/Indiana/Indianapolis"),
        ("Central America Standard Time", "America/Guatemala"),
        ("Central Brazil Standard Time", "America/Cuiaba"),
        ("Central Brazilian Standard Time", "America/Cuiaba"),
        ("Pacific SA Standard Time", "America/Santiago"),
        ("Easter Island Standard Time", "Pacific/Easter"),
        ("UTC+14", "Pacific/Kiritimati"),
        ("Alberta Standard Time", "America/Edmonton"),
        ("Aleutian Standard Time", "America/Adak"),
        ("Aus Central W. Standard Time", "Australia/Eucla"),
        ("Belarus Standard Time", "Europe/Minsk"),
        ("Bougainville Standard Time", "Pacific/Bougainville"),
        ("British Columbia Standard Time", "America/Vancouver"),
        ("Cuba Standard Time", "America/Havana"),
        ("Dateline Standard Time", "Etc/GMT+12"),
        ("Haiti Standard Time", "America/Port-au-Prince"),
        ("Lord Howe Standard Time", "Australia/Lord_Howe"),
        ("Magallanes Standard Time", "America/Punta_Arenas"),
        ("Manitoba Standard Time", "America/Winnipeg"),
        ("Marquesas Standard Time", "Pacific/Marquesas"),
        ("Norfolk Standard Time", "Pacific/Norfolk"),
        ("North Korea Standard Time", "Asia/Pyongyang"),
        ("Omsk Standard Time", "Asia/Omsk"),
        ("Russia Time Zone 10", "Asia/Srednekolymsk"),
        ("Russia Time Zone 11", "Asia/Kamchatka"),
        ("Saint Pierre Standard Time", "America/Miquelon"),
        ("Sao Tome Standard Time", "Africa/Sao_Tome"),
        ("South Sudan Standard Time", "Africa/Juba"),
        ("Turks And Caicos Standard Time", "America/Grand_Turk"),
        ("W. Australia Standard Time", "Australia/Perth"),
        ("West Bank Standard Time", "Asia/Hebron"),
        ("UTC-08", "Etc/GMT+8"),
        ("UTC-09", "Etc/GMT+9"),
    ];
    for (windows, iana) in cases {
        assert_eq!(windows_timezone_iana(windows), Some(iana), "{windows}");
        assert_eq!(
            windows_timezone_iana(&windows.to_ascii_uppercase()),
            Some(iana),
            "{windows}"
        );
        let expected_zone: chrono_tz::Tz = iana.parse().unwrap();
        assert_eq!(
            resolve_timezone(Some(windows)).unwrap(),
            expected_zone,
            "{windows}"
        );
        assert!(
            convert_graph_datetime(&graph_time("2026-01-18T09:30:00", windows)).is_ok(),
            "{windows}"
        );
    }
    // The misspelled alias stays gone; the correct spelling resolves.
    assert_eq!(windows_timezone_iana("chaina standard time"), None);
    assert_eq!(
        windows_timezone_iana("China Standard Time"),
        Some("Asia/Shanghai")
    );
}

#[test]
fn timezone_conversion_handles_the_added_windows_names() {
    let cases = [
        (
            "2026-01-18T09:30:00",
            "US Eastern Standard Time",
            "2026-01-18T09:30:00-05:00",
        ),
        (
            "2026-07-18T09:30:00",
            "US Eastern Standard Time",
            "2026-07-18T09:30:00-04:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Central America Standard Time",
            "2026-01-18T09:30:00-06:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Central Brazilian Standard Time",
            "2026-01-18T09:30:00-04:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Pacific SA Standard Time",
            "2026-01-18T09:30:00-03:00",
        ),
        (
            "2026-01-18T09:30:00",
            "Easter Island Standard Time",
            "2026-01-18T09:30:00-05:00",
        ),
        ("2026-01-18T09:30:00", "UTC+14", "2026-01-18T09:30:00+14:00"),
        (
            "2026-01-18T09:30:00",
            "W. Australia Standard Time",
            "2026-01-18T09:30:00+08:00",
        ),
    ];
    for (date_time, zone, expected) in cases {
        assert_eq!(
            convert_graph_datetime(&graph_time(date_time, zone)).unwrap(),
            expected,
            "zone {zone}"
        );
    }
}

#[test]
fn normalization_maps_a_timed_invitation() {
    let mut value = graph_event("evt1");
    value["subject"] = serde_json::json!("  Sprint review  ");
    value["seriesMasterId"] = serde_json::json!("master1");
    value["isOrganizer"] = serde_json::json!(false);
    value["responseRequested"] = serde_json::json!(true);
    value["location"] = serde_json::json!({ "displayName": " Room 4B " });
    value["body"] = serde_json::json!({ "contentType": "text", "content": " Agenda " });
    value["onlineMeeting"] = serde_json::json!({ "joinUrl": "https://teams.example.com/join/1" });
    value["organizer"] = serde_json::json!({
        "emailAddress": { "address": "Lead@Example.com", "name": "Lead" }, "type": "organizer"
    });
    value["attendees"] = serde_json::json!([
        { "emailAddress": { "address": "me@example.com" }, "type": "required",
          "status": { "response": "notResponded" } },
        { "emailAddress": { "address": "Jane@Example.com", "name": "Jane Diaz" }, "type": "required",
          "status": { "response": "accepted" } },
        { "emailAddress": { "address": "bob@example.com" }, "type": "optional",
          "status": { "response": "declined" } },
        { "emailAddress": { "address": "kim@example.com" }, "type": "required",
          "status": { "response": "tentativelyAccepted" } },
        { "emailAddress": { "address": "room@example.com" }, "type": "resource",
          "status": { "response": "accepted" } },
        { "status": { "response": "accepted" } }
    ]);
    value["responseStatus"] = serde_json::json!({ "response": "notResponded" });
    let event = normalized(value, true);
    assert_eq!(event.id, "cal:evt1");
    assert_eq!(event.series_id.as_deref(), Some("cal:master1"));
    assert_eq!(event.uid.as_deref(), Some("evt1@uid.example"));
    assert_eq!(event.title, "Sprint review");
    assert_eq!(event.start, "2026-09-18T09:30:00-04:00");
    assert_eq!(event.end, "2026-09-18T10:00:00-04:00");
    assert!(!event.all_day);
    assert_eq!(event.location.as_deref(), Some("Room 4B"));
    assert_eq!(event.description.as_deref(), Some("Agenda"));
    assert_eq!(
        event.conference_url.as_deref(),
        Some("https://teams.example.com/join/1")
    );
    assert_eq!(event.organizer.as_deref(), Some("lead@example.com"));
    assert_eq!(
        event.attendees,
        vec![
            "lead@example.com",
            "jane@example.com",
            "bob@example.com",
            "kim@example.com"
        ]
    );
    assert_eq!(
        event.attendee_responses,
        BTreeMap::from([
            ("bob@example.com".to_string(), "declined".to_string()),
            ("jane@example.com".to_string(), "accepted".to_string()),
            ("kim@example.com".to_string(), "tentative".to_string()),
        ])
    );
    assert_eq!(event.attendee_names["jane@example.com"], "Jane Diaz");
    assert_eq!(event.response_status.as_deref(), Some("needsAction"));
    assert!(event.can_respond);
    assert!(!event.can_edit);
    assert_eq!(event.event_type, None);
    assert_eq!(event.source_message_id, None);
    assert_eq!(event.source_task_id, None);
    assert_eq!(event.source_plan_key, None);
    assert_eq!(event.source_sender, None);
    assert_eq!(event.source_domain, None);
}

#[test]
fn normalization_handles_all_day_and_fallback_title() {
    let mut value = graph_event("day1");
    value["subject"] = serde_json::json!("   ");
    value["isAllDay"] = serde_json::json!(true);
    value["start"] = serde_json::json!({ "dateTime": "2026-09-18T00:00:00", "timeZone": "UTC" });
    value["end"] = serde_json::json!({ "dateTime": "2026-09-19T00:00:00", "timeZone": "UTC" });
    let event = normalized(value, true);
    assert_eq!(event.title, "(No title)");
    assert!(event.all_day);
    assert_eq!(event.start, "2026-09-18");
    assert_eq!(event.end, "2026-09-19");
    assert!(event.can_edit);

    let mut backwards = graph_event("day2");
    backwards["isAllDay"] = serde_json::json!(true);
    backwards["start"] =
        serde_json::json!({ "dateTime": "2026-09-19T00:00:00", "timeZone": "UTC" });
    backwards["end"] = serde_json::json!({ "dateTime": "2026-09-19T00:00:00", "timeZone": "UTC" });
    assert!(normalized_opt(backwards, true).is_none());
}

#[test]
fn normalization_skips_cancelled_and_unusable_events() {
    let mut cancelled = graph_event("gone");
    cancelled["isCancelled"] = serde_json::json!(true);
    assert!(normalized_opt(cancelled, true).is_none());

    let mut no_start = graph_event("nostart");
    no_start.as_object_mut().unwrap().remove("start");
    assert!(normalized_opt(no_start, true).is_none());

    let mut bad_zone = graph_event("badzone");
    bad_zone["start"] =
        serde_json::json!({ "dateTime": "2026-09-18T09:30:00", "timeZone": "Nowhere" });
    assert!(normalized_opt(bad_zone, true).is_none());

    let mut no_id = graph_event("noid");
    no_id.as_object_mut().unwrap().remove("id");
    assert!(normalized_opt(no_id, true).is_none());
}

#[test]
fn normalization_skips_timed_events_ending_at_or_before_their_start() {
    let mut zero = graph_event("zero");
    zero["end"] =
        serde_json::json!({ "dateTime": "2026-09-18T09:30:00", "timeZone": "America/New_York" });
    assert!(normalized_opt(zero, true).is_none());

    let mut backwards = graph_event("backwards");
    backwards["end"] =
        serde_json::json!({ "dateTime": "2026-09-18T09:00:00", "timeZone": "America/New_York" });
    assert!(normalized_opt(backwards, true).is_none());

    assert!(normalized_opt(graph_event("ok"), true).is_some());
}

#[test]
fn normalization_rejects_non_http_conference_urls() {
    let mut value = graph_event("conf1");
    value["onlineMeeting"] = serde_json::json!({ "joinUrl": "javascript:alert(1)" });
    value["onlineMeetingUrl"] = serde_json::json!("https://example.com/meet");
    assert_eq!(
        normalized(value, true).conference_url.as_deref(),
        Some("https://example.com/meet")
    );

    let mut value = graph_event("conf2");
    value["onlineMeeting"] = serde_json::json!({ "joinUrl": "javascript:alert(1)" });
    value["onlineMeetingUrl"] = serde_json::json!("ftp://example.com/meet");
    assert_eq!(normalized(value, true).conference_url, None);

    let mut value = graph_event("conf3");
    value["onlineMeetingUrl"] = serde_json::json!("http://example.com/meet");
    assert_eq!(
        normalized(value, true).conference_url.as_deref(),
        Some("http://example.com/meet")
    );
}

#[test]
fn normalization_marks_out_of_office_and_editability() {
    let mut oof = graph_event("oof1");
    oof["showAs"] = serde_json::json!("oof");
    assert_eq!(
        normalized(oof, true).event_type.as_deref(),
        Some("outOfOffice")
    );

    // Organizer on a writable calendar edits but never responds.
    let organized = normalized(graph_event("own1"), true);
    assert!(organized.can_edit);
    assert!(!organized.can_respond);
    assert_eq!(organized.response_status.as_deref(), Some("accepted"));

    // The same event on a read-only calendar is neither.
    let read_only = normalized(graph_event("own1"), false);
    assert!(!read_only.can_edit);
    assert!(!read_only.can_respond);
}

#[test]
fn normalization_maps_every_response_status() {
    let cases = [
        ("accepted", Some("accepted")),
        ("declined", Some("declined")),
        ("tentativelyAccepted", Some("tentative")),
        ("notResponded", Some("needsAction")),
        ("none", Some("needsAction")),
        ("organizer", Some("accepted")),
    ];
    for (wire, expected) in cases {
        let mut value = graph_event("resp");
        value["isOrganizer"] = serde_json::json!(false);
        value["responseRequested"] = serde_json::json!(true);
        value["responseStatus"] = serde_json::json!({ "response": wire });
        let event = normalized(value, true);
        assert_eq!(event.response_status.as_deref(), expected, "wire {wire}");
        assert!(event.can_respond, "wire {wire}");
    }
    // No status at all: an organizer defaults to accepted, a guest to none.
    let mut organizer = graph_event("resp");
    organizer.as_object_mut().unwrap().remove("responseStatus");
    assert_eq!(
        normalized(organizer, true).response_status.as_deref(),
        Some("accepted")
    );
    let mut guest = graph_event("resp");
    guest["isOrganizer"] = serde_json::json!(false);
    guest.as_object_mut().unwrap().remove("responseStatus");
    let guest = normalized(guest, true);
    assert_eq!(guest.response_status, None);
    assert!(!guest.can_respond);
    // Not requested: no responding even with a status.
    let mut unasked = graph_event("resp");
    unasked["isOrganizer"] = serde_json::json!(false);
    unasked["responseStatus"] = serde_json::json!({ "response": "notResponded" });
    assert!(!normalized(unasked, true).can_respond);
}

#[test]
fn normalization_bounds_attendees_at_the_cap() {
    let mut value = graph_event("many");
    let attendees: Vec<serde_json::Value> = (0..105)
        .map(|index| {
            serde_json::json!({
                "emailAddress": { "address": format!("person{index}@example.com") },
                "type": "required",
                "status": { "response": "accepted" }
            })
        })
        .collect();
    value["attendees"] = serde_json::json!(attendees);
    let event = normalized(value, true);
    assert_eq!(event.attendees.len(), MAX_EVENT_ATTENDEES);
    assert_eq!(event.attendees[0], "person0@example.com");
}

#[test]
fn merged_attendees_preserve_rooms_types_and_statuses() {
    let organizer = serde_json::json!({
        "emailAddress": { "address": "me@example.com" }, "type": "organizer",
        "status": { "response": "organizer" }
    });
    let room = serde_json::json!({
        "emailAddress": { "address": "room@example.com" }, "type": "resource"
    });
    let jane = serde_json::json!({
        "emailAddress": { "address": "Jane@Example.com", "name": "Jane" }, "type": "optional",
        "status": { "response": "accepted" }
    });
    let bob = serde_json::json!({
        "emailAddress": { "address": "bob@example.com" }, "type": "required",
        "status": { "response": "declined" }
    });
    let current = vec![organizer.clone(), room.clone(), jane.clone(), bob];
    let merged = merged_attendees(
        &current,
        &["jane@example.com".into(), "new@example.com".into()],
    );
    assert_eq!(
        merged,
        vec![
            organizer,
            room,
            jane,
            serde_json::json!({
                "emailAddress": { "address": "new@example.com" }, "type": "required"
            })
        ]
    );
}

fn rrule(pattern: serde_json::Value, range: serde_json::Value) -> Result<Vec<String>, String> {
    let recurrence = serde_json::json!({ "pattern": pattern, "range": range });
    graph_recurrence_lines(Some(&recurrence))
}

fn no_end() -> serde_json::Value {
    serde_json::json!({ "type": "noEnd", "startDate": "2026-09-18" })
}

#[test]
fn recurrence_conversion_covers_the_whole_matrix() {
    assert_eq!(
        rrule(
            serde_json::json!({ "type": "daily", "interval": 1 }),
            no_end()
        )
        .unwrap(),
        vec!["RRULE:FREQ=DAILY"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({ "type": "daily", "interval": 3 }),
            serde_json::json!({ "type": "numbered", "numberOfOccurrences": 10 }),
        )
        .unwrap(),
        vec!["RRULE:FREQ=DAILY;INTERVAL=3;COUNT=10"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({
                "type": "weekly", "interval": 2,
                "daysOfWeek": ["wednesday", "monday", "friday"]
            }),
            serde_json::json!({ "type": "endDate", "endDate": "2027-01-31" }),
        )
        .unwrap(),
        vec!["RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE,FR;UNTIL=20270131"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({ "type": "absoluteMonthly", "dayOfMonth": 15 }),
            no_end()
        )
        .unwrap(),
        vec!["RRULE:FREQ=MONTHLY;BYMONTHDAY=15"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({
                "type": "relativeMonthly", "index": "third", "daysOfWeek": ["thursday"]
            }),
            no_end()
        )
        .unwrap(),
        vec!["RRULE:FREQ=MONTHLY;BYDAY=3TH"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({
                "type": "relativeMonthly", "index": "last", "daysOfWeek": ["friday"]
            }),
            no_end()
        )
        .unwrap(),
        vec!["RRULE:FREQ=MONTHLY;BYDAY=-1FR"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({ "type": "absoluteYearly", "month": 3, "dayOfMonth": 15 }),
            serde_json::json!({ "type": "numbered", "numberOfOccurrences": 5 }),
        )
        .unwrap(),
        vec!["RRULE:FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=15;COUNT=5"]
    );
    assert_eq!(
        rrule(
            serde_json::json!({
                "type": "relativeYearly", "month": 11, "index": "fourth",
                "daysOfWeek": ["thursday"]
            }),
            no_end()
        )
        .unwrap(),
        vec!["RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=4TH"]
    );
    assert_eq!(graph_recurrence_lines(None).unwrap(), Vec::<String>::new());
    let null = serde_json::Value::Null;
    assert_eq!(
        graph_recurrence_lines(Some(&null)).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn recurrence_conversion_refuses_malformed_and_out_of_range_rules() {
    let bad: Vec<serde_json::Value> = vec![
        serde_json::json!({ "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "hourly" }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "daily", "interval": 0 }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "daily", "interval": 1000 }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "absoluteMonthly", "dayOfMonth": 32 }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "absoluteMonthly" }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "absoluteYearly", "month": 13, "dayOfMonth": 1 }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "weekly", "daysOfWeek": ["funday"] }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "relativeMonthly", "index": "third", "daysOfWeek": ["monday", "tuesday"] }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "relativeMonthly", "index": "sixth", "daysOfWeek": ["monday"] }, "range": no_end() }),
        serde_json::json!({ "pattern": { "type": "daily" }, "range": { "type": "numbered", "numberOfOccurrences": 0 } }),
        serde_json::json!({ "pattern": { "type": "daily" }, "range": { "type": "endDate", "endDate": "2027-02-30" } }),
        serde_json::json!({ "pattern": { "type": "daily" }, "range": { "type": "whenever" } }),
        serde_json::json!("just a string"),
        serde_json::json!({ "pattern": "daily", "range": no_end() }),
    ];
    for value in &bad {
        assert!(
            graph_recurrence_lines(Some(value)).is_err(),
            "must refuse {value}"
        );
    }
}

fn update_request(
    start: &str,
    end: &str,
    all_day: bool,
    attendees: Vec<String>,
    scope: EventChangeScope,
) -> UpdateCalendarEventRequest {
    UpdateCalendarEventRequest {
        account_id: ACCOUNT.into(),
        calendar_id: CALENDAR.into(),
        event_id: format!("{CALENDAR}:occ1"),
        title: "Renamed".into(),
        start: start.into(),
        end: end.into(),
        all_day,
        location: "Room 9".into(),
        description: "New notes".into(),
        attendees,
        scope,
    }
}

#[test]
fn series_patch_shifts_the_master_in_its_own_timezone_across_dst() {
    let master = serde_json::json!({
        "id": "master1", "isAllDay": false, "isOrganizer": true,
        "start": { "dateTime": "2026-10-01T09:00:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2026-10-01T10:00:00", "timeZone": "America/New_York" },
        "attendees": [
            { "emailAddress": { "address": "jane@example.com" }, "type": "optional",
              "status": { "response": "accepted" } },
            { "emailAddress": { "address": "room@example.com" }, "type": "resource" }
        ]
    });
    let instance = serde_json::json!({
        "id": "occ1", "seriesMasterId": "master1", "isOrganizer": true,
        "start": { "dateTime": "2026-11-05T09:00:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2026-11-05T10:00:00", "timeZone": "America/New_York" }
    });
    // The occurrence moves one day later and one hour later (10:00 EST).
    let request = update_request(
        "2026-11-06T15:00:00Z",
        "2026-11-06T16:00:00Z",
        false,
        vec!["jane@example.com".into(), "new@example.com".into()],
        EventChangeScope::Series,
    );
    let patch = series_update_patch(&request, &instance, &master).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({ "dateTime": "2026-10-02T10:00:00", "timeZone": "America/New_York" })
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({ "dateTime": "2026-10-02T11:00:00", "timeZone": "America/New_York" })
    );
    assert_eq!(patch["isAllDay"], serde_json::json!(false));
    assert_eq!(patch["subject"], serde_json::json!("Renamed"));
    assert!(patch.get("recurrence").is_none());
    let attendees = patch["attendees"].as_array().unwrap();
    assert_eq!(attendees.len(), 3);
    assert_eq!(attendees[0]["type"], serde_json::json!("optional"));
    assert_eq!(attendees[1]["type"], serde_json::json!("resource"));
    assert_eq!(attendees[2]["type"], serde_json::json!("required"));
}

#[test]
fn series_patch_preserves_a_windows_zone_name() {
    let master = serde_json::json!({
        "id": "master1", "isAllDay": false,
        "start": { "dateTime": "2026-10-01T09:00:00", "timeZone": "Eastern Standard Time" },
        "end": { "dateTime": "2026-10-01T10:00:00", "timeZone": "Eastern Standard Time" },
        "attendees": []
    });
    let instance = serde_json::json!({
        "id": "occ1", "seriesMasterId": "master1",
        "start": { "dateTime": "2026-11-05T09:00:00", "timeZone": "Eastern Standard Time" },
        "end": { "dateTime": "2026-11-05T10:00:00", "timeZone": "Eastern Standard Time" }
    });
    let request = update_request(
        "2026-11-06T15:00:00Z",
        "2026-11-06T16:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Series,
    );
    let patch = series_update_patch(&request, &instance, &master).unwrap();
    assert_eq!(
        patch["start"]["timeZone"],
        serde_json::json!("Eastern Standard Time")
    );
    assert_eq!(
        patch["start"]["dateTime"],
        serde_json::json!("2026-10-02T10:00:00")
    );
}

#[test]
fn series_patch_shifts_all_day_masters_by_whole_days() {
    let master = serde_json::json!({
        "id": "master1", "isAllDay": true,
        "start": { "dateTime": "2026-10-01T00:00:00", "timeZone": "UTC" },
        "end": { "dateTime": "2026-10-02T00:00:00", "timeZone": "UTC" },
        "attendees": []
    });
    let instance = serde_json::json!({
        "id": "occ1", "seriesMasterId": "master1", "isAllDay": true,
        "start": { "dateTime": "2026-10-08T00:00:00", "timeZone": "UTC" },
        "end": { "dateTime": "2026-10-09T00:00:00", "timeZone": "UTC" }
    });
    let request = update_request(
        "2026-10-09",
        "2026-10-11",
        true,
        Vec::new(),
        EventChangeScope::Series,
    );
    let patch = series_update_patch(&request, &instance, &master).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({ "dateTime": "2026-10-02T00:00:00", "timeZone": "UTC" })
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({ "dateTime": "2026-10-04T00:00:00", "timeZone": "UTC" })
    );
    assert_eq!(patch["isAllDay"], serde_json::json!(true));
}

#[test]
fn series_patch_refuses_all_day_switches_and_non_repeating_events() {
    let master = serde_json::json!({
        "id": "master1", "isAllDay": false,
        "start": { "dateTime": "2026-10-01T09:00:00", "timeZone": "UTC" },
        "end": { "dateTime": "2026-10-01T10:00:00", "timeZone": "UTC" },
        "attendees": []
    });
    let instance = serde_json::json!({
        "id": "occ1", "seriesMasterId": "master1",
        "start": { "dateTime": "2026-10-08T09:00:00", "timeZone": "UTC" },
        "end": { "dateTime": "2026-10-08T10:00:00", "timeZone": "UTC" }
    });
    let switch = update_request(
        "2026-10-09",
        "2026-10-10",
        true,
        Vec::new(),
        EventChangeScope::Series,
    );
    assert_eq!(
        series_update_patch(&switch, &instance, &master).unwrap_err(),
        "To switch a repeating event between all-day and timed, change one event at a time."
    );
    let mut orphan = instance.clone();
    orphan.as_object_mut().unwrap().remove("seriesMasterId");
    let timed = update_request(
        "2026-10-09T09:00:00Z",
        "2026-10-09T10:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Series,
    );
    assert_eq!(
        series_update_patch(&timed, &orphan, &master).unwrap_err(),
        "This event doesn't repeat."
    );
}

#[test]
fn update_patches_always_send_location_so_it_can_be_cleared() {
    // Instance scope: a blank location still sends an empty displayName.
    let mut instance_request = update_request(
        "2026-09-19T15:00:00Z",
        "2026-09-19T16:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Instance,
    );
    instance_request.location = "   ".into();
    let instance_patch = update_patch(&instance_request, &graph_event("evt1")).unwrap();
    assert_eq!(
        instance_patch["location"],
        serde_json::json!({ "displayName": "" })
    );

    // Series scope: the same clearing goes to the master patch.
    let mut series_request = update_request(
        "2026-11-06T15:00:00Z",
        "2026-11-06T16:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Series,
    );
    series_request.location = "".into();
    let series_patch =
        series_update_patch(&series_request, &series_instance(), &series_master()).unwrap();
    assert_eq!(
        series_patch["location"],
        serde_json::json!({ "displayName": "" })
    );

    // Create still omits a blank location, and trims a named one.
    let mut blank_create = create_request("2026-09-18T13:30:00Z", "2026-09-18T14:00:00Z", false);
    blank_create.location = "  ".into();
    let blank_body = create_body(&blank_create).unwrap();
    assert!(blank_body.get("location").is_none(), "{blank_body}");
    let named_body = create_body(&create_request(
        "2026-09-18T13:30:00Z",
        "2026-09-18T14:00:00Z",
        false,
    ))
    .unwrap();
    assert_eq!(
        named_body["location"],
        serde_json::json!({ "displayName": "Room 4B" })
    );
}

#[test]
fn series_patch_uses_graph_original_start_for_exception_occurrences() {
    let master = serde_json::json!({
        "id": "master1", "isAllDay": false, "isOrganizer": true,
        "start": { "dateTime": "2026-10-01T09:00:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2026-10-01T10:00:00", "timeZone": "America/New_York" },
        "attendees": []
    });
    // The occurrence was moved from Nov 5 to Nov 6; Graph reports the
    // move in `start` but keeps the original slot in `originalStart`.
    let instance = serde_json::json!({
        "id": "occ1", "seriesMasterId": "master1", "isOrganizer": true,
        "start": { "dateTime": "2026-11-06T09:00:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2026-11-06T10:00:00", "timeZone": "America/New_York" },
        "originalStart": "2026-11-05T09:00:00",
        "originalStartTimeZone": "America/New_York"
    });
    // Editing the exception to Nov 7 shifts the master by two days from
    // the original slot (Nov 5), not one day from the moved start.
    let request = update_request(
        "2026-11-07T15:00:00Z",
        "2026-11-07T16:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Series,
    );
    let patch = series_update_patch(&request, &instance, &master).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({ "dateTime": "2026-10-03T10:00:00", "timeZone": "America/New_York" })
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({ "dateTime": "2026-10-03T11:00:00", "timeZone": "America/New_York" })
    );
}

#[test]
fn meeting_count_mapping_covers_each_flag() {
    let timed = meeting_count_event(&typed(graph_event("m1")));
    assert_eq!(timed.id.as_deref(), Some("m1"));
    assert_eq!(timed.ical_uid.as_deref(), Some("m1@uid.example"));
    assert_eq!(
        timed.start_date_time.as_deref(),
        Some("2026-09-18T09:30:00-04:00")
    );
    assert_eq!(
        timed.end_date_time.as_deref(),
        Some("2026-09-18T10:00:00-04:00")
    );
    assert!(
        !timed.cancelled && !timed.transparent && !timed.non_meeting_type && !timed.self_declined
    );

    let mut variants = graph_event("m2");
    variants["isAllDay"] = serde_json::json!(true);
    let all_day = meeting_count_event(&typed(variants));
    assert_eq!(all_day.start_date_time, None);
    assert_eq!(all_day.end_date_time, None);

    let mut cancelled = graph_event("m3");
    cancelled["isCancelled"] = serde_json::json!(true);
    assert!(meeting_count_event(&typed(cancelled)).cancelled);

    let mut free = graph_event("m4");
    free["showAs"] = serde_json::json!("free");
    assert!(meeting_count_event(&typed(free)).transparent);

    for show_as in ["oof", "workingElsewhere"] {
        let mut value = graph_event("m5");
        value["showAs"] = serde_json::json!(show_as);
        assert!(
            meeting_count_event(&typed(value)).non_meeting_type,
            "{show_as}"
        );
    }

    let mut declined = graph_event("m6");
    declined["responseStatus"] = serde_json::json!({ "response": "declined" });
    assert!(meeting_count_event(&typed(declined)).self_declined);
}

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    query: HashMap<String, String>,
    prefer: Option<String>,
    authorization: Option<String>,
    body: Option<serde_json::Value>,
}

type RecordedList = Arc<Mutex<Vec<Recorded>>>;

fn new_recorded() -> RecordedList {
    Arc::new(Mutex::new(Vec::new()))
}

fn record(
    list: &RecordedList,
    method: &str,
    uri: &Uri,
    headers: &HeaderMap,
    query: HashMap<String, String>,
    body: Option<serde_json::Value>,
) {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    };
    list.lock().unwrap().push(Recorded {
        method: method.to_string(),
        path: uri.path().to_string(),
        query,
        prefer: header("prefer"),
        authorization: header("authorization"),
        body,
    });
}

fn recorded_snapshot(list: &RecordedList) -> Vec<Recorded> {
    list.lock().unwrap().clone()
}

fn create_request(start: &str, end: &str, all_day: bool) -> CreateCalendarEventRequest {
    CreateCalendarEventRequest {
        account_id: ACCOUNT.into(),
        calendar_id: CALENDAR.into(),
        title: "  Planning  ".into(),
        start: start.into(),
        end: end.into(),
        all_day,
        location: " Room 4B ".into(),
        description: " Agenda ".into(),
        attendees: vec!["jane@example.com".into()],
        source_message_id: None,
        source_task_id: None,
        source_plan_key: None,
        source_sender: None,
    }
}

#[tokio::test]
async fn list_calendar_options_paginates_and_maps_fields() {
    let recorded = new_recorded();
    let origin_cell: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let list = {
        let recorded = recorded.clone();
        let origin_cell = origin_cell.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            let origin_cell = origin_cell.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query.clone(), None);
                if query.get("$skiptoken").map(String::as_str) == Some("page2") {
                    Json(serde_json::json!({
                        "value": [
                            { "id": "cal-2", "name": "Work", "isDefaultCalendar": false, "canEdit": true }
                        ]
                    }))
                } else {
                    let origin = origin_cell.lock().unwrap().clone();
                    Json(serde_json::json!({
                        "value": [
                            { "id": "cal-1", "name": "Personal", "isDefaultCalendar": true, "canEdit": true },
                            { "id": "cal-0", "name": "Read only", "isDefaultCalendar": false, "canEdit": false }
                        ],
                        "@odata.nextLink": format!("{origin}/v1.0/me/calendars?$skiptoken=page2")
                    }))
                }
            }
        }
    };
    let (origin, server) = crate::test_util::serve(
        Router::new().route("/v1.0/me/calendars", axum::routing::get(list)),
    )
    .await;
    *origin_cell.lock().unwrap() = origin.clone();
    let provider = test_provider(&origin);
    let options = provider.list_calendar_options(ACCOUNT).await.unwrap();
    server.abort();
    assert_eq!(options.len(), 3);
    assert_eq!(options[0].id, "cal-1");
    assert_eq!(options[0].name, "Personal");
    assert_eq!(options[0].account_id, ACCOUNT);
    assert!(options[0].primary);
    assert!(!options[0].selected);
    assert!(options[0].availability_selected);
    assert!(options[0].writable);
    assert!(!options[1].primary && !options[1].availability_selected && !options[1].writable);
    assert_eq!(options[2].id, "cal-2");
    let requests = recorded_snapshot(&recorded);
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].query.get("$top").map(String::as_str),
        Some("100")
    );
    assert_eq!(
        requests[0].query.get("$select").map(String::as_str),
        Some("id,name,isDefaultCalendar,canEdit")
    );
    assert_eq!(
        requests[0].authorization.as_deref(),
        Some("Bearer test-token")
    );
    assert_eq!(
        requests[1].query.get("$skiptoken").map(String::as_str),
        Some("page2")
    );
}

#[tokio::test]
async fn next_link_to_another_origin_is_refused_without_sending_the_token() {
    let evil_hits = Arc::new(Mutex::new(0_usize));
    let evil_router = {
        let hits = evil_hits.clone();
        Router::new().route(
            "/v1.0/me/calendars",
            axum::routing::get(move || {
                let hits = hits.clone();
                async move {
                    *hits.lock().unwrap() += 1;
                    Json(serde_json::json!({ "value": [] }))
                }
            }),
        )
    };
    let (evil_origin, evil_server) = crate::test_util::serve(evil_router).await;
    let router = Router::new().route(
        "/v1.0/me/calendars",
        axum::routing::get(move || {
            let evil_origin = evil_origin.clone();
            async move {
                Json(serde_json::json!({
                    "value": [{ "id": "cal-1", "name": "Personal" }],
                    "@odata.nextLink": format!("{evil_origin}/v1.0/me/calendars?$skiptoken=x")
                }))
            }
        }),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let error = provider.list_calendar_options(ACCOUNT).await.unwrap_err();
    server.abort();
    evil_server.abort();
    assert!(
        matches!(error, CalendarError::Other(ref message) if message.contains("another origin")),
        "{error:?}"
    );
    assert_eq!(*evil_hits.lock().unwrap(), 0);
}

#[tokio::test]
async fn next_link_loop_is_refused() {
    let hits = Arc::new(Mutex::new(0_usize));
    let origin_cell: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let list = {
        let hits = hits.clone();
        let origin_cell = origin_cell.clone();
        move || {
            let hits = hits.clone();
            let origin_cell = origin_cell.clone();
            async move {
                *hits.lock().unwrap() += 1;
                let origin = origin_cell.lock().unwrap().clone();
                Json(serde_json::json!({
                    "value": [{ "id": "cal-1", "name": "Personal" }],
                    "@odata.nextLink": format!("{origin}/v1.0/me/calendars?$skiptoken=same")
                }))
            }
        }
    };
    let (origin, server) = crate::test_util::serve(
        Router::new().route("/v1.0/me/calendars", axum::routing::get(list)),
    )
    .await;
    *origin_cell.lock().unwrap() = origin.clone();
    let provider = test_provider(&origin);
    let error = provider.list_calendar_options(ACCOUNT).await.unwrap_err();
    server.abort();
    assert!(
        matches!(error, CalendarError::Other(ref message) if message.contains("repeated")),
        "{error:?}"
    );
    assert_eq!(*hits.lock().unwrap(), 2);
}

#[tokio::test]
async fn fetch_schedule_encodes_ids_sorts_and_respects_can_edit() {
    let recorded = new_recorded();
    let encoded_id = "AAMk+foo/bar=";
    let list = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({
                    "value": [
                        { "id": encoded_id, "name": "Encoded", "isDefaultCalendar": true, "canEdit": true },
                        { "id": "cal-b", "name": "Bee", "isDefaultCalendar": false, "canEdit": false }
                    ]
                }))
            }
        }
    };
    let view = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                let mut late = graph_event("late");
                late["start"] = serde_json::json!({ "dateTime": "2026-09-19T09:30:00", "timeZone": "America/New_York" });
                late["end"] = serde_json::json!({ "dateTime": "2026-09-19T10:00:00", "timeZone": "America/New_York" });
                let mut mid = graph_event("mid");
                mid["start"] = serde_json::json!({ "dateTime": "2026-09-18T12:00:00", "timeZone": "America/New_York" });
                mid["end"] = serde_json::json!({ "dateTime": "2026-09-18T12:30:00", "timeZone": "America/New_York" });
                if calendar == encoded_id {
                    Json(serde_json::json!({ "value": [late, graph_event("early")] }))
                } else {
                    Json(serde_json::json!({ "value": [mid] }))
                }
            }
        }
    };
    let router = Router::new()
        .route("/v1.0/me/calendars", axum::routing::get(list))
        .route(
            "/v1.0/me/calendars/{calendar}/calendarView",
            axum::routing::get(view),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let events = provider
        .fetch_schedule(
            ACCOUNT,
            &[encoded_id.to_string(), "cal-b".to_string()],
            WINDOW_MIN,
            WINDOW_MAX,
            "America/New_York",
        )
        .await
        .unwrap();
    server.abort();
    assert_eq!(
        events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<Vec<_>>(),
        vec![
            format!("{encoded_id}:early").as_str(),
            "cal-b:mid",
            format!("{encoded_id}:late").as_str(),
        ]
    );
    assert!(events[0].can_edit);
    assert!(!events[1].can_edit);
    assert!(events[2].can_edit);
    let requests = recorded_snapshot(&recorded);
    let views: Vec<_> = requests
        .iter()
        .filter(|request| request.path.ends_with("/calendarView"))
        .collect();
    assert_eq!(views.len(), 2);
    for view in &views {
        let prefer = view.prefer.as_deref().unwrap_or_default();
        assert!(
            prefer.contains("outlook.timezone=\"America/New_York\""),
            "{prefer}"
        );
        assert!(
            prefer.contains("outlook.body-content-type=\"text\""),
            "{prefer}"
        );
        assert_eq!(
            view.query.get("startDateTime").map(String::as_str),
            Some(WINDOW_MIN)
        );
        assert_eq!(
            view.query.get("endDateTime").map(String::as_str),
            Some(WINDOW_MAX)
        );
        assert_eq!(view.query.get("$top").map(String::as_str), Some("250"));
    }
    assert!(
        views
            .iter()
            .any(|view| view.path.contains("AAMk%2Bfoo%2Fbar%3D")),
        "encoded path missing: {:?}",
        views
            .iter()
            .map(|view| view.path.clone())
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn fetch_schedule_falls_back_to_a_single_calendar_lookup() {
    let recorded = new_recorded();
    let list = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({
                    "value": [{ "id": "cal-a", "name": "A", "canEdit": false }]
                }))
            }
        }
    };
    let single = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({ "id": calendar, "canEdit": true }))
            }
        }
    };
    let view = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                let id = format!("evt-{calendar}");
                Json(serde_json::json!({ "value": [graph_event(&id)] }))
            }
        }
    };
    let router = Router::new()
        .route("/v1.0/me/calendars", axum::routing::get(list))
        .route("/v1.0/me/calendars/{calendar}", axum::routing::get(single))
        .route(
            "/v1.0/me/calendars/{calendar}/calendarView",
            axum::routing::get(view),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let events = provider
        .fetch_schedule(
            ACCOUNT,
            &["cal-a".to_string(), "cal-missing".to_string()],
            WINDOW_MIN,
            WINDOW_MAX,
            "UTC",
        )
        .await
        .unwrap();
    server.abort();
    assert_eq!(events.len(), 2);
    let missing = events
        .iter()
        .find(|event| event.calendar_id == "cal-missing")
        .unwrap();
    assert!(missing.can_edit, "single-calendar canEdit must apply");
    let listed = events
        .iter()
        .find(|event| event.calendar_id == "cal-a")
        .unwrap();
    assert!(!listed.can_edit);
    let requests = recorded_snapshot(&recorded);
    assert!(requests
        .iter()
        .any(|request| request.path.contains("cal-missing")
            && request.query.get("$select").map(String::as_str) == Some("canEdit")));
}

#[tokio::test]
async fn fetch_event_reads_one_event_with_utc_text_preference() {
    let recorded = new_recorded();
    let handler = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(graph_event("evt1"))
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let event = provider
        .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
        .await
        .unwrap();
    server.abort();
    assert_eq!(event.id, "cal:evt1");
    assert_eq!(event.account_id, ACCOUNT);
    assert_eq!(event.calendar_id, CALENDAR);
    assert_eq!(event.title, "Planning");
    assert!(event.can_edit);
    let requests = recorded_snapshot(&recorded);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].prefer.as_deref(),
        Some("outlook.timezone=\"UTC\", outlook.body-content-type=\"text\"")
    );
    // A schedule ID from another calendar is refused before any request.
    let wrong = provider.fetch_event(ACCOUNT, CALENDAR, "other:evt1").await;
    assert!(matches!(wrong, Err(CalendarError::Other(_))));
}

#[tokio::test]
async fn create_event_sends_timed_and_all_day_bodies() {
    let recorded = new_recorded();
    let handler = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
              Json(body): Json<serde_json::Value>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "POST", &uri, &headers, query, Some(body.clone()));
                let mut created = graph_event("created1");
                created["subject"] = body["subject"].clone();
                created["start"] = body["start"].clone();
                created["end"] = body["end"].clone();
                created["isAllDay"] = body["isAllDay"].clone();
                Json(created)
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events",
        axum::routing::post(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let timed = provider
        .create_event(&create_request(
            "2026-09-18T13:30:00Z",
            "2026-09-18T14:00:00Z",
            false,
        ))
        .await
        .unwrap();
    assert_eq!(timed.id, "cal:created1");
    assert_eq!(timed.start, "2026-09-18T13:30:00Z");
    let all_day = provider
        .create_event(&create_request("2026-09-18", "2026-09-19", true))
        .await
        .unwrap();
    assert!(all_day.all_day);
    assert_eq!(all_day.start, "2026-09-18");
    server.abort();
    let requests = recorded_snapshot(&recorded);
    assert_eq!(requests.len(), 2);
    let timed_body = requests[0].body.as_ref().unwrap();
    assert_eq!(timed_body["subject"], serde_json::json!("Planning"));
    assert_eq!(
        timed_body["body"],
        serde_json::json!({ "contentType": "text", "content": "Agenda" })
    );
    assert_eq!(
        timed_body["location"],
        serde_json::json!({ "displayName": "Room 4B" })
    );
    assert_eq!(
        timed_body["start"],
        serde_json::json!({ "dateTime": "2026-09-18T13:30:00", "timeZone": "UTC" })
    );
    assert_eq!(timed_body["isAllDay"], serde_json::json!(false));
    assert_eq!(
        timed_body["attendees"],
        serde_json::json!([{ "emailAddress": { "address": "jane@example.com" }, "type": "required" }])
    );
    assert_eq!(
        requests[0].prefer.as_deref(),
        Some("outlook.timezone=\"UTC\", outlook.body-content-type=\"text\"")
    );
    let day_body = requests[1].body.as_ref().unwrap();
    assert_eq!(day_body["isAllDay"], serde_json::json!(true));
    assert_eq!(
        day_body["start"],
        serde_json::json!({ "dateTime": "2026-09-18T00:00:00", "timeZone": "UTC" })
    );
    assert_eq!(
        day_body["end"],
        serde_json::json!({ "dateTime": "2026-09-19T00:00:00", "timeZone": "UTC" })
    );
}

#[tokio::test]
async fn create_event_refuses_a_blank_calendar() {
    let provider = test_provider("http://127.0.0.1:1");
    let mut request = create_request("2026-09-18T13:30:00Z", "2026-09-18T14:00:00Z", false);
    request.calendar_id = "  ".into();
    let error = provider.create_event(&request).await.unwrap_err();
    assert!(matches!(error, CalendarError::Other(_)), "{error:?}");
}

#[tokio::test]
async fn update_event_instance_merges_attendees_and_patches() {
    let recorded = new_recorded();
    let mut current = graph_event("evt1");
    current["attendees"] = serde_json::json!([
        { "emailAddress": { "address": "jane@example.com" }, "type": "optional",
          "status": { "response": "accepted" } },
        { "emailAddress": { "address": "bob@example.com" }, "type": "required" },
        { "emailAddress": { "address": "room@example.com" }, "type": "resource" }
    ]);
    let get_handler = {
        let recorded = recorded.clone();
        let current = current.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            let current = current.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(current)
            }
        }
    };
    let patch_handler = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
              Json(body): Json<serde_json::Value>| {
            let recorded = recorded.clone();
            async move {
                record(
                    &recorded,
                    "PATCH",
                    &uri,
                    &headers,
                    query,
                    Some(body.clone()),
                );
                let mut saved = graph_event("evt1");
                saved["subject"] = body["subject"].clone();
                saved["start"] = body["start"].clone();
                saved["end"] = body["end"].clone();
                saved["attendees"] = body["attendees"].clone();
                Json(saved)
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(get_handler).patch(patch_handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let mut request = update_request(
        "2026-09-19T15:00:00Z",
        "2026-09-19T16:00:00Z",
        false,
        vec!["jane@example.com".into(), "new@example.com".into()],
        EventChangeScope::Instance,
    );
    request.event_id = "cal:evt1".into();
    let saved = provider.update_event(&request).await.unwrap();
    server.abort();
    assert_eq!(saved.title, "Renamed");
    let requests = recorded_snapshot(&recorded);
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method.as_str())
            .collect::<Vec<_>>(),
        vec!["GET", "PATCH"]
    );
    let patch = requests[1].body.as_ref().unwrap();
    assert_eq!(
        patch["attendees"],
        serde_json::json!([
            { "emailAddress": { "address": "jane@example.com" }, "type": "optional",
              "status": { "response": "accepted" } },
            { "emailAddress": { "address": "room@example.com" }, "type": "resource" },
            { "emailAddress": { "address": "new@example.com" }, "type": "required" }
        ])
    );
    assert_eq!(
        patch["start"],
        serde_json::json!({ "dateTime": "2026-09-19T15:00:00", "timeZone": "UTC" })
    );
    assert_eq!(
        requests[1].prefer.as_deref(),
        Some("outlook.timezone=\"UTC\", outlook.body-content-type=\"text\"")
    );
}

#[tokio::test]
async fn update_event_instance_refuses_non_organizer() {
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(move || async move {
            let mut value = graph_event("evt1");
            value["isOrganizer"] = serde_json::json!(false);
            Json(value)
        }),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let mut request = update_request(
        "2026-09-19T15:00:00Z",
        "2026-09-19T16:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Instance,
    );
    request.event_id = "cal:evt1".into();
    let error = provider.update_event(&request).await.unwrap_err();
    server.abort();
    assert!(
        matches!(error, CalendarError::Other(ref message) if message == "Only events you organize can be changed"),
        "{error:?}"
    );
}

fn series_instance() -> serde_json::Value {
    serde_json::json!({
        "id": "occ1", "seriesMasterId": "master1", "isOrganizer": true,
        "subject": "Weekly",
        "start": { "dateTime": "2026-11-05T09:00:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2026-11-05T10:00:00", "timeZone": "America/New_York" },
        "organizer": { "emailAddress": { "address": "me@example.com" }, "type": "organizer" },
        "attendees": [
            { "emailAddress": { "address": "jane@example.com" }, "type": "required",
              "status": { "response": "accepted" } }
        ],
        "responseStatus": { "response": "organizer" }
    })
}

fn series_master() -> serde_json::Value {
    let mut master = series_instance();
    master["id"] = serde_json::json!("master1");
    master["start"] =
        serde_json::json!({ "dateTime": "2026-10-01T09:00:00", "timeZone": "America/New_York" });
    master["end"] =
        serde_json::json!({ "dateTime": "2026-10-01T10:00:00", "timeZone": "America/New_York" });
    master
}

#[tokio::test]
async fn update_event_series_patches_the_master_without_a_utc_preference_on_its_read() {
    let recorded = new_recorded();
    let instance_get = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(series_instance())
            }
        }
    };
    let master_get = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(series_master())
            }
        }
    };
    let master_patch = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
              Json(body): Json<serde_json::Value>| {
            let recorded = recorded.clone();
            async move {
                record(
                    &recorded,
                    "PATCH",
                    &uri,
                    &headers,
                    query,
                    Some(body.clone()),
                );
                let mut saved = series_master();
                saved["subject"] = body["subject"].clone();
                saved["start"] = body["start"].clone();
                saved["end"] = body["end"].clone();
                saved["attendees"] = body["attendees"].clone();
                Json(saved)
            }
        }
    };
    let router = Router::new()
        .route(
            "/v1.0/me/calendars/cal/events/occ1",
            axum::routing::get(instance_get),
        )
        .route(
            "/v1.0/me/calendars/cal/events/master1",
            axum::routing::get(master_get).patch(master_patch),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let request = update_request(
        "2026-11-06T15:00:00Z",
        "2026-11-06T16:00:00Z",
        false,
        vec!["jane@example.com".into()],
        EventChangeScope::Series,
    );
    let saved = provider.update_event(&request).await.unwrap();
    server.abort();
    assert_eq!(saved.id, "cal:master1");
    assert_eq!(saved.start, "2026-10-02T10:00:00-04:00");
    let requests = recorded_snapshot(&recorded);
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method.as_str())
            .collect::<Vec<_>>(),
        vec!["GET", "GET", "PATCH"]
    );
    // The master read keeps its own zones: text bodies only, no UTC timezone.
    assert_eq!(
        requests[1].prefer.as_deref(),
        Some("outlook.body-content-type=\"text\"")
    );
    assert_eq!(
        requests[2].prefer.as_deref(),
        Some("outlook.timezone=\"UTC\", outlook.body-content-type=\"text\"")
    );
    let patch = requests[2].body.as_ref().unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({ "dateTime": "2026-10-02T10:00:00", "timeZone": "America/New_York" })
    );
    assert!(requests[2].path.ends_with("/master1"));
}

#[tokio::test]
async fn delete_event_instance_series_following_and_gone() {
    let recorded = new_recorded();
    let instance = series_instance();
    let get_instance = {
        let recorded = recorded.clone();
        let instance = instance.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            let instance = instance.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(instance)
            }
        }
    };
    let delete_instance = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "DELETE", &uri, &headers, query, None);
                StatusCode::NO_CONTENT
            }
        }
    };
    let get_master = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(series_master())
            }
        }
    };
    let delete_master = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "DELETE", &uri, &headers, query, None);
                StatusCode::NO_CONTENT
            }
        }
    };
    let router = Router::new()
        .route(
            "/v1.0/me/calendars/cal/events/occ1",
            axum::routing::get(get_instance).delete(delete_instance),
        )
        .route(
            "/v1.0/me/calendars/cal/events/master1",
            axum::routing::get(get_master).delete(delete_master),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    assert_eq!(
        provider
            .delete_event(CALENDAR, "cal:occ1", EventDeleteScope::Instance)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        provider
            .delete_event(CALENDAR, "cal:occ1", EventDeleteScope::Series)
            .await
            .unwrap(),
        Some("cal:master1".to_string())
    );
    let following = provider
        .delete_event(CALENDAR, "cal:occ1", EventDeleteScope::Following)
        .await
        .unwrap_err();
    server.abort();
    assert_eq!(
        following,
        CalendarError::Unsupported(
            "Deleting this and following events is not yet supported for Microsoft Calendar."
                .into()
        )
    );
    let requests = recorded_snapshot(&recorded);
    let deletes: Vec<_> = requests
        .iter()
        .filter(|request| request.method == "DELETE")
        .map(|request| request.path.clone())
        .collect();
    assert_eq!(
        deletes,
        vec![
            "/v1.0/me/calendars/cal/events/occ1".to_string(),
            "/v1.0/me/calendars/cal/events/master1".to_string(),
        ]
    );

    // A 410 on DELETE means another device already deleted it: success.
    let gone_router = Router::new().route(
        "/v1.0/me/calendars/cal/events/occ1",
        axum::routing::get(move || async move { Json(series_instance()) })
            .delete(move || async move { StatusCode::GONE }),
    );
    let (origin, server) = crate::test_util::serve(gone_router).await;
    let provider = test_provider(&origin);
    assert_eq!(
        provider
            .delete_event(CALENDAR, "cal:occ1", EventDeleteScope::Instance)
            .await
            .unwrap(),
        None
    );
    server.abort();
}

fn invitation_event(id: &str) -> serde_json::Value {
    let mut event = graph_event(id);
    event["isOrganizer"] = serde_json::json!(false);
    event["responseRequested"] = serde_json::json!(true);
    event["organizer"] = serde_json::json!({
        "emailAddress": { "address": "lead@example.com", "name": "Lead" }, "type": "organizer"
    });
    event["attendees"] = serde_json::json!([
        { "emailAddress": { "address": "lead@example.com" }, "type": "organizer",
          "status": { "response": "accepted" } },
        { "emailAddress": { "address": "me@example.com" }, "type": "required",
          "status": { "response": "notResponded" } }
    ]);
    event["responseStatus"] = serde_json::json!({ "response": "notResponded" });
    event
}

#[tokio::test]
async fn update_response_accepts_declines_and_maybes_from_the_snapshot() {
    let recorded = new_recorded();
    let get_hits = Arc::new(Mutex::new(0_usize));
    let get_handler = {
        let recorded = recorded.clone();
        let get_hits = get_hits.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            let get_hits = get_hits.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                *get_hits.lock().unwrap() += 1;
                Json(invitation_event("evt1"))
            }
        }
    };
    let make_action = |action: &'static str| {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
              Json(body): Json<serde_json::Value>| {
            let recorded = recorded.clone();
            async move {
                record(
                    &recorded,
                    &format!("POST {action}"),
                    &uri,
                    &headers,
                    query,
                    Some(body),
                );
                StatusCode::ACCEPTED
            }
        }
    };
    let router = Router::new()
        .route(
            "/v1.0/me/calendars/cal/events/evt1",
            axum::routing::get(get_handler),
        )
        .route(
            "/v1.0/me/calendars/cal/events/evt1/accept",
            axum::routing::post(make_action("accept")),
        )
        .route(
            "/v1.0/me/calendars/cal/events/evt1/decline",
            axum::routing::post(make_action("decline")),
        )
        .route(
            "/v1.0/me/calendars/cal/events/evt1/tentativelyAccept",
            axum::routing::post(make_action("tentativelyAccept")),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);

    let accepted = provider
        .update_response(ACCOUNT, CALENDAR, "cal:evt1", "accepted")
        .await
        .unwrap();
    assert_eq!(accepted.response_status.as_deref(), Some("accepted"));
    assert!(accepted.can_respond);
    assert_eq!(accepted.title, "Planning");
    // Self's RSVP lives in response_status, never in attendee_responses.
    assert!(!accepted.attendee_responses.contains_key(ACCOUNT));
    assert_eq!(
        accepted
            .attendee_responses
            .get("lead@example.com")
            .map(String::as_str),
        Some("accepted")
    );

    let declined = provider
        .update_response(ACCOUNT, CALENDAR, "cal:evt1", "declined")
        .await
        .unwrap();
    assert_eq!(declined.response_status.as_deref(), Some("declined"));
    assert_eq!(declined.id, "cal:evt1");
    assert!(!declined.attendee_responses.contains_key(ACCOUNT));

    let tentative = provider
        .update_response(ACCOUNT, CALENDAR, "cal:evt1", "tentative")
        .await
        .unwrap();
    assert_eq!(tentative.response_status.as_deref(), Some("tentative"));
    server.abort();

    // One snapshot read per reply, never a re-read afterwards.
    assert_eq!(*get_hits.lock().unwrap(), 3);
    let requests = recorded_snapshot(&recorded);
    let posts: Vec<_> = requests
        .iter()
        .filter(|request| request.method.starts_with("POST"))
        .collect();
    assert_eq!(posts.len(), 3);
    assert!(posts[0].path.ends_with("/accept"));
    assert!(posts[1].path.ends_with("/decline"));
    assert!(posts[2].path.ends_with("/tentativelyAccept"));
    for post in &posts {
        assert_eq!(post.body, Some(serde_json::json!({ "sendResponse": true })));
    }
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method.as_str())
            .collect::<Vec<_>>(),
        vec![
            "GET",
            "POST accept",
            "GET",
            "POST decline",
            "GET",
            "POST tentativelyAccept"
        ]
    );
}

#[tokio::test]
async fn update_response_refuses_organizers_and_invalid_answers() {
    let recorded = new_recorded();
    let post_hits = Arc::new(Mutex::new(0_usize));
    let get_handler = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(graph_event("evt1"))
            }
        }
    };
    let post_handler = {
        let post_hits = post_hits.clone();
        move |Json(_body): Json<serde_json::Value>| {
            let post_hits = post_hits.clone();
            async move {
                *post_hits.lock().unwrap() += 1;
                StatusCode::ACCEPTED
            }
        }
    };
    let router = Router::new()
        .route(
            "/v1.0/me/calendars/cal/events/evt1",
            axum::routing::get(get_handler),
        )
        .route(
            "/v1.0/me/calendars/cal/events/evt1/accept",
            axum::routing::post(post_handler),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let error = provider
        .update_response(ACCOUNT, CALENDAR, "cal:evt1", "accepted")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        CalendarError::Other("This event has no RSVP for your calendar".into())
    );
    let invalid = provider
        .update_response(ACCOUNT, CALENDAR, "cal:evt1", "maybe")
        .await
        .unwrap_err();
    assert_eq!(
        invalid,
        CalendarError::Other("Choose Yes, No, or Maybe".into())
    );
    server.abort();
    assert_eq!(*post_hits.lock().unwrap(), 0);
}

fn busy_event(id: &str, show_as: &str, start: &str, end: &str) -> serde_json::Value {
    let mut event = graph_event(id);
    event["showAs"] = serde_json::json!(show_as);
    event["start"] = serde_json::json!({ "dateTime": start, "timeZone": "America/New_York" });
    event["end"] = serde_json::json!({ "dateTime": end, "timeZone": "America/New_York" });
    event
}

#[tokio::test]
async fn fetch_freebusy_primary_filters_events_and_bounds_all_day() {
    let recorded = new_recorded();
    let handler = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                let mut cancelled =
                    busy_event("can", "busy", "2026-09-18T11:00:00", "2026-09-18T12:00:00");
                cancelled["isCancelled"] = serde_json::json!(true);
                let mut declined =
                    busy_event("dec", "busy", "2026-09-18T13:00:00", "2026-09-18T14:00:00");
                declined["responseStatus"] = serde_json::json!({ "response": "declined" });
                let mut all_day = graph_event("day");
                all_day["isAllDay"] = serde_json::json!(true);
                all_day["showAs"] = serde_json::json!("busy");
                all_day["start"] =
                    serde_json::json!({ "dateTime": "2026-09-19T00:00:00", "timeZone": "UTC" });
                all_day["end"] =
                    serde_json::json!({ "dateTime": "2026-09-20T00:00:00", "timeZone": "UTC" });
                Json(serde_json::json!({
                    "value": [
                        busy_event("busy", "busy", "2026-09-18T09:00:00", "2026-09-18T10:00:00"),
                        busy_event("tent", "tentative", "2026-09-18T10:00:00", "2026-09-18T11:00:00"),
                        busy_event("oof", "oof", "2026-09-18T12:00:00", "2026-09-18T13:00:00"),
                        busy_event("free", "free", "2026-09-18T14:00:00", "2026-09-18T15:00:00"),
                        cancelled,
                        declined,
                        all_day
                    ]
                }))
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendar/calendarView",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let result = provider
        .fetch_freebusy(ACCOUNT, None, WINDOW_MIN, WINDOW_MAX, "America/New_York", 0)
        .await
        .unwrap();
    server.abort();
    assert_eq!(result.checked_calendar_count, 1);
    assert!(result.unchecked_calendar_ids.is_empty());
    assert!(result.errors.is_empty());
    assert_eq!(
        result.busy,
        vec![
            crate::models::BusyInterval {
                start: "2026-09-18T09:00:00-04:00".into(),
                end: "2026-09-18T10:00:00-04:00".into(),
            },
            crate::models::BusyInterval {
                start: "2026-09-18T10:00:00-04:00".into(),
                end: "2026-09-18T11:00:00-04:00".into(),
            },
            crate::models::BusyInterval {
                start: "2026-09-18T12:00:00-04:00".into(),
                end: "2026-09-18T13:00:00-04:00".into(),
            },
            crate::models::BusyInterval {
                start: "2026-09-19T00:00:00-04:00".into(),
                end: "2026-09-20T00:00:00-04:00".into(),
            },
        ]
    );
    let requests = recorded_snapshot(&recorded);
    assert_eq!(requests.len(), 1);
    assert!(requests[0].path.ends_with("/calendar/calendarView"));
    assert!(requests[0]
        .prefer
        .as_deref()
        .unwrap_or_default()
        .contains("outlook.timezone=\"America/New_York\""));
}

#[tokio::test]
async fn fetch_freebusy_selected_calendars_buffer_and_report_partial_failures() {
    let recorded = new_recorded();
    let view = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                if calendar == "cal-b" {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({})),
                    );
                }
                let mut located = graph_event("located");
                located["showAs"] = serde_json::json!("busy");
                located["location"] = serde_json::json!({ "displayName": "Office" });
                located["start"] =
                    serde_json::json!({ "dateTime": "2026-09-18T13:00:00", "timeZone": "UTC" });
                located["end"] =
                    serde_json::json!({ "dateTime": "2026-09-18T14:00:00", "timeZone": "UTC" });
                (
                    StatusCode::OK,
                    Json(serde_json::json!({ "value": [located] })),
                )
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/{calendar}/calendarView",
        axum::routing::get(view),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let result = provider
        .fetch_freebusy(
            ACCOUNT,
            Some(&["cal-a".to_string(), "cal-b".to_string()]),
            "2026-09-18T12:00:00Z",
            "2026-09-18T15:00:00Z",
            "UTC",
            60,
        )
        .await
        .unwrap();
    server.abort();
    assert_eq!(result.checked_calendar_count, 1);
    assert_eq!(result.unchecked_calendar_ids, vec!["cal-b".to_string()]);
    assert_eq!(result.errors.len(), 1);
    assert!(result.errors[0].contains("cal-b"));
    assert_eq!(result.busy.len(), 2, "{:?}", result.busy);
    assert_eq!(result.busy[0].start, "2026-09-18T13:00:00Z");
    assert_eq!(result.busy[0].end, "2026-09-18T14:00:00Z");
    // The buffered copy widens the located event by the drive-time buffer.
    assert!(
        result.busy[1].start.starts_with("2026-09-18T12:00:00"),
        "{:?}",
        result.busy[1]
    );
    assert!(
        result.busy[1].end.starts_with("2026-09-18T15:00:00"),
        "{:?}",
        result.busy[1]
    );
    let requests = recorded_snapshot(&recorded);
    let cal_a = requests
        .iter()
        .find(|request| request.path.contains("cal-a"))
        .unwrap();
    // The query window widened by the same buffer.
    assert!(
        cal_a
            .query
            .get("startDateTime")
            .map(String::as_str)
            .unwrap_or_default()
            .starts_with("2026-09-18T11:00:00"),
        "{:?}",
        cal_a.query
    );
    assert!(
        cal_a
            .query
            .get("endDateTime")
            .map(String::as_str)
            .unwrap_or_default()
            .starts_with("2026-09-18T16:00:00"),
        "{:?}",
        cal_a.query
    );
    // The failing calendar was retried to the cap (3 attempts, waits recorded).
    let cal_b_hits = requests
        .iter()
        .filter(|request| request.path.contains("cal-b"))
        .count();
    assert_eq!(cal_b_hits, 3);
    assert_eq!(
        recorded_waits(&provider),
        vec![Duration::from_millis(500), Duration::from_millis(1500)]
    );
}

#[tokio::test]
async fn fetch_meeting_count_events_primary_and_explicit() {
    let recorded = new_recorded();
    let primary = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                let mut cancelled = graph_event("mc1");
                cancelled["isCancelled"] = serde_json::json!(true);
                Json(serde_json::json!({ "value": [cancelled, graph_event("mc2")] }))
            }
        }
    };
    let explicit = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(_calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({ "value": [graph_event("mc3")] }))
            }
        }
    };
    let router = Router::new()
        .route(
            "/v1.0/me/calendar/calendarView",
            axum::routing::get(primary),
        )
        .route(
            "/v1.0/me/calendars/{calendar}/calendarView",
            axum::routing::get(explicit),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let primary_events = provider
        .fetch_meeting_count_events(ACCOUNT, None, WINDOW_MIN, WINDOW_MAX, "America/New_York")
        .await
        .unwrap();
    assert_eq!(primary_events.len(), 2);
    assert!(primary_events[0].cancelled);
    assert_eq!(
        primary_events[1].start_date_time.as_deref(),
        Some("2026-09-18T09:30:00-04:00")
    );
    let explicit_events = provider
        .fetch_meeting_count_events(ACCOUNT, Some("cal-x"), WINDOW_MIN, WINDOW_MAX, "UTC")
        .await
        .unwrap();
    server.abort();
    assert_eq!(explicit_events.len(), 1);
    assert_eq!(explicit_events[0].id.as_deref(), Some("mc3"));
    let requests = recorded_snapshot(&recorded);
    assert!(requests[0].path.ends_with("/calendar/calendarView"));
    assert!(requests[0]
        .prefer
        .as_deref()
        .unwrap_or_default()
        .contains("outlook.timezone=\"America/New_York\""));
    assert!(requests[1].path.contains("/calendars/cal-x/calendarView"));
    assert!(requests[1]
        .prefer
        .as_deref()
        .unwrap_or_default()
        .contains("outlook.timezone=\"UTC\""));
}

#[tokio::test]
async fn find_invitation_uses_the_opaque_primary_id_and_escapes_quotes() {
    let recorded = new_recorded();
    let primary = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({ "id": "opaque-primary-123", "canEdit": true }))
            }
        }
    };
    let events = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query.clone(), None);
                if query.get("$filter").map(String::as_str)
                    == Some("iCalUId eq 'o''brien@uid.example'")
                {
                    Json(serde_json::json!({ "value": [graph_event("evt9")] }))
                } else {
                    Json(serde_json::json!({ "value": [] }))
                }
            }
        }
    };
    let router = Router::new()
        .route("/v1.0/me/calendar", axum::routing::get(primary))
        .route("/v1.0/me/calendar/events", axum::routing::get(events));
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let found = provider
        .find_invitation(ACCOUNT, "o'brien@uid.example")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.calendar_id, "opaque-primary-123");
    assert_eq!(found.id, "opaque-primary-123:evt9");
    assert!(found.can_edit);
    let missing = provider
        .find_invitation(ACCOUNT, "nobody@uid.example")
        .await
        .unwrap();
    assert!(missing.is_none());
    server.abort();
    let requests = recorded_snapshot(&recorded);
    assert_eq!(
        requests[0].query.get("$select").map(String::as_str),
        Some("id,canEdit")
    );
    assert_eq!(
        requests[1].query.get("$filter").map(String::as_str),
        Some("iCalUId eq 'o''brien@uid.example'")
    );
    assert_eq!(requests[1].query.get("$top").map(String::as_str), Some("1"));
    assert_eq!(
        requests[1].prefer.as_deref(),
        Some("outlook.timezone=\"UTC\", outlook.body-content-type=\"text\"")
    );

    // Blank, control-carrying, and oversize UIDs never reach the network.
    let offline = test_provider("http://127.0.0.1:1");
    assert!(offline
        .find_invitation(ACCOUNT, "  ")
        .await
        .unwrap()
        .is_none());
    assert!(offline
        .find_invitation(ACCOUNT, "a\nb")
        .await
        .unwrap()
        .is_none());
    assert!(offline
        .find_invitation(ACCOUNT, &"x".repeat(1025))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn validate_rescheduling_event_rules() {
    let handler =
        |uri: Uri,
         headers: HeaderMap,
         axum::extract::Path(id): axum::extract::Path<String>,
         axum::extract::Query(_query): axum::extract::Query<HashMap<String, String>>| async move {
            let _ = (uri, headers);
            let mut event = graph_event(&id);
            match id.as_str() {
                "master1" => {
                    event["type"] = serde_json::json!("seriesMaster");
                }
                "occ1" => {
                    event["type"] = serde_json::json!("occurrence");
                    event["recurrence"] = serde_json::Value::Null;
                }
                "single1" => {
                    event["type"] = serde_json::json!("singleInstance");
                }
                "rec1" => {
                    event["type"] = serde_json::json!("occurrence");
                    event["recurrence"] = serde_json::json!({ "pattern": { "type": "daily" } });
                }
                _ => {
                    event["type"] = serde_json::json!("occurrence");
                    event["isOrganizer"] = serde_json::json!(false);
                }
            }
            Json(event)
        };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/{id}",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let series_message =
        "Open a specific occurrence from the calendar to reschedule a recurring meeting";
    assert_eq!(
        provider
            .validate_rescheduling_event(CALENDAR, "cal:master1")
            .await
            .unwrap_err(),
        CalendarError::Other(series_message.into())
    );
    assert_eq!(
        provider
            .validate_rescheduling_event(CALENDAR, "cal:rec1")
            .await
            .unwrap_err(),
        CalendarError::Other(series_message.into())
    );
    provider
        .validate_rescheduling_event(CALENDAR, "cal:occ1")
        .await
        .unwrap();
    provider
        .validate_rescheduling_event(CALENDAR, "cal:single1")
        .await
        .unwrap();
    assert_eq!(
        provider
            .validate_rescheduling_event(CALENDAR, "cal:other1")
            .await
            .unwrap_err(),
        CalendarError::Other("Only events you organize can be changed".into())
    );
    server.abort();
}

#[tokio::test]
async fn fetch_series_recurrence_end_to_end() {
    let recorded = new_recorded();
    let handler = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(id): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                if id == "plain1" {
                    Json(serde_json::json!({ "id": "plain1", "recurrence": null }))
                } else {
                    Json(serde_json::json!({
                        "id": id,
                        "recurrence": {
                            "pattern": {
                                "type": "weekly", "interval": 2,
                                "daysOfWeek": ["monday", "wednesday"]
                            },
                            "range": { "type": "numbered", "numberOfOccurrences": 12 }
                        }
                    }))
                }
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/{id}",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let lines = provider
        .fetch_series_recurrence(CALENDAR, "cal:master1")
        .await
        .unwrap();
    assert_eq!(
        lines,
        vec!["RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;COUNT=12"]
    );
    let plain = provider
        .fetch_series_recurrence(CALENDAR, "cal:plain1")
        .await
        .unwrap();
    assert!(plain.is_empty());
    server.abort();
    let requests = recorded_snapshot(&recorded);
    assert_eq!(
        requests[0].query.get("$select").map(String::as_str),
        Some("recurrence")
    );
}

fn stale_credential(token_url: &str) -> OAuthCredential {
    OAuthCredential::in_memory_microsoft_for_test(
        token_url,
        Tokens {
            access_token: "stale-token".into(),
            refresh_token: Some("refresh-token".into()),
            expires_at: u64::MAX,
        },
    )
}

fn provider_for_origin(origin: &str, credential: OAuthCredential) -> MicrosoftCalendarProvider {
    MicrosoftCalendarProvider::with_base_url(credential, &format!("{origin}/v1.0/me")).unwrap()
}

type TokenHits = Arc<Mutex<usize>>;

async fn serve_token_endpoint(
    mode: &'static str,
) -> (String, tokio::task::JoinHandle<()>, TokenHits) {
    let hits: TokenHits = Arc::new(Mutex::new(0));
    let counter = hits.clone();
    let handler =
        move |axum::extract::Form(_form): axum::extract::Form<HashMap<String, String>>| {
            let counter = counter.clone();
            async move {
                *counter.lock().unwrap() += 1;
                if mode == "invalid_grant" {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "error": "invalid_grant" })),
                    )
                } else {
                    (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "access_token": "fresh-token",
                            "refresh_token": "refresh-2",
                            "token_type": "Bearer",
                            "expires_in": 3600
                        })),
                    )
                }
            }
        };
    let (origin, server) =
        crate::test_util::serve(Router::new().route("/token", axum::routing::post(handler))).await;
    (format!("{origin}/token"), server, hits)
}

#[tokio::test]
async fn http_401_forces_one_refresh_and_retries_with_the_fresh_token() {
    let (token_url, token_server, token_hits) = serve_token_endpoint("ok").await;
    let graph_hits = Arc::new(Mutex::new(0_usize));
    let auths = Arc::new(Mutex::new(Vec::<String>::new()));
    let handler = {
        let graph_hits = graph_hits.clone();
        let auths = auths.clone();
        move |headers: HeaderMap| {
            let graph_hits = graph_hits.clone();
            let auths = auths.clone();
            async move {
                *graph_hits.lock().unwrap() += 1;
                let authorization = headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
                auths.lock().unwrap().push(authorization.clone());
                if authorization == "Bearer fresh-token" {
                    (StatusCode::OK, Json(graph_event("evt1")))
                } else {
                    (StatusCode::UNAUTHORIZED, Json(serde_json::json!({})))
                }
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = provider_for_origin(&origin, stale_credential(&token_url));
    let event = provider
        .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
        .await
        .unwrap();
    server.abort();
    token_server.abort();
    assert_eq!(event.title, "Planning");
    assert_eq!(*graph_hits.lock().unwrap(), 2);
    assert_eq!(*token_hits.lock().unwrap(), 1);
    assert_eq!(
        *auths.lock().unwrap(),
        vec![
            "Bearer stale-token".to_string(),
            "Bearer fresh-token".to_string()
        ]
    );
}

#[tokio::test]
async fn http_401_with_a_rejected_refresh_needs_reauthentication() {
    let (token_url, token_server, token_hits) = serve_token_endpoint("invalid_grant").await;
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(
            || async move { (StatusCode::UNAUTHORIZED, Json(serde_json::json!({}))) },
        ),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = provider_for_origin(&origin, stale_credential(&token_url));
    let error = provider
        .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
        .await
        .unwrap_err();
    server.abort();
    token_server.abort();
    assert!(
        matches!(error, CalendarError::ReauthenticationRequired(_)),
        "{error:?}"
    );
    assert!(error.needs_reconnect());
    assert_eq!(*token_hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn http_401_after_a_successful_refresh_is_other_not_reconnect() {
    let (token_url, token_server, token_hits) = serve_token_endpoint("ok").await;
    let graph_hits = Arc::new(Mutex::new(0_usize));
    let handler = {
        let graph_hits = graph_hits.clone();
        move || {
            let graph_hits = graph_hits.clone();
            async move {
                *graph_hits.lock().unwrap() += 1;
                (StatusCode::UNAUTHORIZED, Json(serde_json::json!({})))
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = provider_for_origin(&origin, stale_credential(&token_url));
    let error = provider
        .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
        .await
        .unwrap_err();
    server.abort();
    token_server.abort();
    assert!(matches!(error, CalendarError::Other(_)), "{error:?}");
    assert!(!error.needs_reconnect());
    assert_eq!(*graph_hits.lock().unwrap(), 2);
    assert_eq!(*token_hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn http_429_honors_retry_after_without_sleeping() {
    let hits = Arc::new(Mutex::new(0_usize));
    let handler = {
        let hits = hits.clone();
        move || {
            let hits = hits.clone();
            async move {
                let count = {
                    let mut hits = hits.lock().unwrap();
                    *hits += 1;
                    *hits
                };
                if count == 1 {
                    let mut headers = HeaderMap::new();
                    headers.insert(
                        axum::http::header::RETRY_AFTER,
                        axum::http::HeaderValue::from_static("2"),
                    );
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        headers,
                        Json(serde_json::json!({})),
                    )
                } else {
                    (StatusCode::OK, HeaderMap::new(), Json(graph_event("evt1")))
                }
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let waits: Arc<Mutex<Vec<Duration>>> = Arc::new(Mutex::new(Vec::new()));
    let provider = test_provider(&origin).with_wait_recorder(waits.clone());
    let event = provider
        .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
        .await
        .unwrap();
    server.abort();
    assert_eq!(event.id, "cal:evt1");
    assert_eq!(*hits.lock().unwrap(), 2);
    assert_eq!(*waits.lock().unwrap(), vec![Duration::from_secs(2)]);
}

#[tokio::test]
async fn http_exhausted_429_and_503_are_transient() {
    for status in [
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::SERVICE_UNAVAILABLE,
    ] {
        let hits = Arc::new(Mutex::new(0_usize));
        let handler = {
            let hits = hits.clone();
            move || {
                let hits = hits.clone();
                async move {
                    *hits.lock().unwrap() += 1;
                    (status, Json(serde_json::json!({})))
                }
            }
        };
        let router = Router::new().route(
            "/v1.0/me/calendars/cal/events/evt1",
            axum::routing::get(handler),
        );
        let (origin, server) = crate::test_util::serve(router).await;
        let provider = test_provider(&origin);
        let error = provider
            .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
            .await
            .unwrap_err();
        server.abort();
        assert!(
            matches!(error, CalendarError::Transient(_)),
            "{status}: {error:?}"
        );
        assert_eq!(*hits.lock().unwrap(), 3, "{status}");
        assert_eq!(
            recorded_waits(&provider),
            vec![Duration::from_millis(500), Duration::from_millis(1500)],
            "{status}"
        );
    }
}

#[tokio::test]
async fn http_404_is_not_found_and_a_gone_read_is_not_found() {
    for status in [StatusCode::NOT_FOUND, StatusCode::GONE] {
        let router = Router::new().route(
            "/v1.0/me/calendars/cal/events/evt1",
            axum::routing::get(move || async move { (status, Json(serde_json::json!({}))) }),
        );
        let (origin, server) = crate::test_util::serve(router).await;
        let provider = test_provider(&origin);
        let error = provider
            .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
            .await
            .unwrap_err();
        server.abort();
        assert!(
            matches!(error, CalendarError::NotFound(_)),
            "{status}: {error:?}"
        );
    }
}

#[tokio::test]
async fn http_malformed_json_is_other() {
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(|| async move {
            axum::http::Response::builder()
                .header("content-type", "application/json")
                .body(axum::body::Body::from("this is not json"))
                .unwrap()
        }),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let error = provider
        .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
        .await
        .unwrap_err();
    server.abort();
    assert!(matches!(error, CalendarError::Other(_)), "{error:?}");
}

#[tokio::test]
async fn http_write_403_asks_for_a_reconnect() {
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events",
        axum::routing::post(|| async move { (StatusCode::FORBIDDEN, Json(serde_json::json!({}))) }),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let error = provider
        .create_event(&create_request(
            "2026-09-18T13:30:00Z",
            "2026-09-18T14:00:00Z",
            false,
        ))
        .await
        .unwrap_err();
    server.abort();
    assert_eq!(
        error,
        CalendarError::Other(
            "Calendar write access was denied. Reconnect this calendar account in Settings to grant event access."
                .into()
        )
    );
}

#[tokio::test]
async fn post_retries_429_but_not_5xx() {
    let cases: Vec<(StatusCode, usize, Vec<Duration>)> = vec![
        (StatusCode::SERVICE_UNAVAILABLE, 1, Vec::new()),
        (
            StatusCode::TOO_MANY_REQUESTS,
            3,
            vec![Duration::from_millis(500), Duration::from_millis(1500)],
        ),
    ];
    for (status, expected_hits, expected_waits) in cases {
        let hits = Arc::new(Mutex::new(0_usize));
        let counter = hits.clone();
        let handler = move |Json(_body): Json<serde_json::Value>| {
            let counter = counter.clone();
            async move {
                *counter.lock().unwrap() += 1;
                (status, Json(serde_json::json!({})))
            }
        };
        let router = Router::new().route(
            "/v1.0/me/calendars/cal/events",
            axum::routing::post(handler),
        );
        let (origin, server) = crate::test_util::serve(router).await;
        let provider = test_provider(&origin);
        let error = provider
            .create_event(&create_request(
                "2026-09-18T13:30:00Z",
                "2026-09-18T14:00:00Z",
                false,
            ))
            .await
            .unwrap_err();
        server.abort();
        assert!(
            matches!(error, CalendarError::Transient(_)),
            "{status}: {error:?}"
        );
        assert_eq!(*hits.lock().unwrap(), expected_hits, "{status}");
        assert_eq!(recorded_waits(&provider), expected_waits, "{status}");
    }
}

#[tokio::test]
async fn patch_and_delete_retry_5xx_up_to_the_cap() {
    // PATCH (instance update): the ownership read succeeds, the patch 503s.
    let patch_hits = Arc::new(Mutex::new(0_usize));
    let counter = patch_hits.clone();
    let patch_handler = move |Json(_body): Json<serde_json::Value>| {
        let counter = counter.clone();
        async move {
            *counter.lock().unwrap() += 1;
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({})))
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(|| async move { Json(graph_event("evt1")) }).patch(patch_handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let mut request = update_request(
        "2026-09-19T15:00:00Z",
        "2026-09-19T16:00:00Z",
        false,
        Vec::new(),
        EventChangeScope::Instance,
    );
    request.event_id = "cal:evt1".into();
    let error = provider.update_event(&request).await.unwrap_err();
    server.abort();
    assert!(matches!(error, CalendarError::Transient(_)), "{error:?}");
    assert_eq!(*patch_hits.lock().unwrap(), 3);
    assert_eq!(
        recorded_waits(&provider),
        vec![Duration::from_millis(500), Duration::from_millis(1500)]
    );

    // DELETE (instance delete): the same retry cap applies.
    let delete_hits = Arc::new(Mutex::new(0_usize));
    let counter = delete_hits.clone();
    let delete_handler = move || {
        let counter = counter.clone();
        async move {
            *counter.lock().unwrap() += 1;
            StatusCode::SERVICE_UNAVAILABLE
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/cal/events/evt1",
        axum::routing::get(|| async move { Json(graph_event("evt1")) }).delete(delete_handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let error = provider
        .delete_event(CALENDAR, "cal:evt1", EventDeleteScope::Instance)
        .await
        .unwrap_err();
    server.abort();
    assert!(matches!(error, CalendarError::Transient(_)), "{error:?}");
    assert_eq!(*delete_hits.lock().unwrap(), 3);
}

#[tokio::test]
async fn resolve_writable_fallback_propagates_transient_errors() {
    let recorded = new_recorded();
    let single_hits = Arc::new(Mutex::new(0_usize));
    let list = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({
                    "value": [{ "id": "cal-a", "name": "A", "canEdit": false }]
                }))
            }
        }
    };
    let single = {
        let recorded = recorded.clone();
        let single_hits = single_hits.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(_calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            let single_hits = single_hits.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                *single_hits.lock().unwrap() += 1;
                (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({})))
            }
        }
    };
    let view = {
        let recorded = recorded.clone();
        move |uri: Uri,
              headers: HeaderMap,
              axum::extract::Path(_calendar): axum::extract::Path<String>,
              axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                record(&recorded, "GET", &uri, &headers, query, None);
                Json(serde_json::json!({ "value": [] }))
            }
        }
    };
    let router = Router::new()
        .route("/v1.0/me/calendars", axum::routing::get(list))
        .route("/v1.0/me/calendars/{calendar}", axum::routing::get(single))
        .route(
            "/v1.0/me/calendars/{calendar}/calendarView",
            axum::routing::get(view),
        );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = test_provider(&origin);
    let error = provider
        .fetch_schedule(
            ACCOUNT,
            &["cal-missing".to_string()],
            WINDOW_MIN,
            WINDOW_MAX,
            "UTC",
        )
        .await
        .unwrap_err();
    server.abort();
    assert!(matches!(error, CalendarError::Transient(_)), "{error:?}");
    // The single-calendar lookup retried its GET to the cap, then failed
    // the whole fetch instead of caching the calendar as read-only.
    assert_eq!(*single_hits.lock().unwrap(), 3);
    let requests = recorded_snapshot(&recorded);
    assert!(
        !requests
            .iter()
            .any(|request| request.path.ends_with("/calendarView")),
        "{requests:?}"
    );
}

#[tokio::test]
async fn fetch_schedule_with_no_calendars_makes_no_requests() {
    // An unreachable origin proves no request is attempted: any call
    // would fail instead of returning an empty schedule.
    let provider = test_provider("http://127.0.0.1:1");
    let empty: Vec<String> = Vec::new();
    assert!(provider
        .fetch_schedule(ACCOUNT, &empty, WINDOW_MIN, WINDOW_MAX, "UTC")
        .await
        .unwrap()
        .is_empty());
    let blanks = vec!["  ".to_string(), "".to_string()];
    assert!(provider
        .fetch_schedule(ACCOUNT, &blanks, WINDOW_MIN, WINDOW_MAX, "UTC")
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn fetch_freebusy_stops_at_the_first_reauthentication_failure() {
    let (token_url, token_server, token_hits) = serve_token_endpoint("invalid_grant").await;
    let hits_a = Arc::new(Mutex::new(0_usize));
    let hits_b = Arc::new(Mutex::new(0_usize));
    let handler = {
        let hits_a = hits_a.clone();
        let hits_b = hits_b.clone();
        move |axum::extract::Path(calendar): axum::extract::Path<String>| {
            let hits_a = hits_a.clone();
            let hits_b = hits_b.clone();
            async move {
                if calendar == "cal-a" {
                    *hits_a.lock().unwrap() += 1;
                } else {
                    *hits_b.lock().unwrap() += 1;
                }
                (StatusCode::UNAUTHORIZED, Json(serde_json::json!({})))
            }
        }
    };
    let router = Router::new().route(
        "/v1.0/me/calendars/{calendar}/calendarView",
        axum::routing::get(handler),
    );
    let (origin, server) = crate::test_util::serve(router).await;
    let provider = provider_for_origin(&origin, stale_credential(&token_url));
    let error = provider
        .fetch_freebusy(
            ACCOUNT,
            Some(&["cal-a".to_string(), "cal-b".to_string()]),
            WINDOW_MIN,
            WINDOW_MAX,
            "UTC",
            0,
        )
        .await
        .unwrap_err();
    server.abort();
    token_server.abort();
    assert!(
        matches!(error, CalendarError::ReauthenticationRequired(_)),
        "{error:?}"
    );
    // The first calendar's 401 and its refresh both fail; cal-b is never checked.
    assert_eq!(*hits_a.lock().unwrap(), 1);
    assert_eq!(*hits_b.lock().unwrap(), 0);
    assert_eq!(*token_hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn retry_after_is_capped_and_bad_values_fall_back_to_backoff() {
    let cases: Vec<(&'static str, Duration)> = vec![
        ("120", Duration::from_secs(30)),
        ("Wed, 21 Oct 2015 07:28:00 GMT", Duration::from_millis(500)),
        ("soon", Duration::from_millis(500)),
    ];
    for (header_value, expected_wait) in cases {
        let hits = Arc::new(Mutex::new(0_usize));
        let handler = {
            let hits = hits.clone();
            move || {
                let hits = hits.clone();
                async move {
                    let count = {
                        let mut hits = hits.lock().unwrap();
                        *hits += 1;
                        *hits
                    };
                    if count == 1 {
                        let mut headers = HeaderMap::new();
                        headers.insert(
                            axum::http::header::RETRY_AFTER,
                            axum::http::HeaderValue::from_static(header_value),
                        );
                        (
                            StatusCode::TOO_MANY_REQUESTS,
                            headers,
                            Json(serde_json::json!({})),
                        )
                    } else {
                        (StatusCode::OK, HeaderMap::new(), Json(graph_event("evt1")))
                    }
                }
            }
        };
        let router = Router::new().route(
            "/v1.0/me/calendars/cal/events/evt1",
            axum::routing::get(handler),
        );
        let (origin, server) = crate::test_util::serve(router).await;
        let waits: Arc<Mutex<Vec<Duration>>> = Arc::new(Mutex::new(Vec::new()));
        let provider = test_provider(&origin).with_wait_recorder(waits.clone());
        let event = provider
            .fetch_event(ACCOUNT, CALENDAR, "cal:evt1")
            .await
            .unwrap();
        server.abort();
        assert_eq!(event.id, "cal:evt1", "{header_value}");
        assert_eq!(*hits.lock().unwrap(), 2, "{header_value}");
        assert_eq!(
            *waits.lock().unwrap(),
            vec![expected_wait],
            "{header_value}"
        );
    }
}

/// Serves one calendar-list page whose next link is `template` with
/// `{origin}` (the server origin) and `{hostport}` substituted, then
/// lists calendars and reports the error and the hit count. A
/// rejected link is never followed, so hits stays at 1.
async fn rejected_next_link(template: &str) -> (CalendarError, usize) {
    let hits = Arc::new(Mutex::new(0_usize));
    let origin_cell: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let handler = {
        let hits = hits.clone();
        let origin_cell = origin_cell.clone();
        let template = template.to_string();
        move || {
            let hits = hits.clone();
            let origin_cell = origin_cell.clone();
            let template = template.clone();
            async move {
                *hits.lock().unwrap() += 1;
                let origin = origin_cell.lock().unwrap().clone();
                let hostport = origin.strip_prefix("http://").unwrap_or(&origin);
                let next_link = template
                    .replace("{hostport}", hostport)
                    .replace("{origin}", &origin);
                Json(serde_json::json!({
                    "value": [{ "id": "cal-1", "name": "Personal" }],
                    "@odata.nextLink": next_link
                }))
            }
        }
    };
    let router = Router::new().route("/v1.0/me/calendars", axum::routing::get(handler));
    let (origin, server) = crate::test_util::serve(router).await;
    *origin_cell.lock().unwrap() = origin.clone();
    let provider = test_provider(&origin);
    let error = provider.list_calendar_options(ACCOUNT).await.unwrap_err();
    server.abort();
    let hits = *hits.lock().unwrap();
    (error, hits)
}

#[tokio::test]
async fn next_link_rejections_cover_scheme_port_and_userinfo() {
    // Scheme mismatch: an https link back to this http origin.
    let (error, hits) =
        rejected_next_link("https://{hostport}/v1.0/me/calendars?$skiptoken=x").await;
    assert!(
        matches!(error, CalendarError::Other(ref message) if message.contains("another origin")),
        "{error:?}"
    );
    assert_eq!(hits, 1);

    // Userinfo present: an otherwise same-origin link naming a user.
    let (error, hits) =
        rejected_next_link("http://user:pass@{hostport}/v1.0/me/calendars?$skiptoken=x").await;
    assert!(
        matches!(error, CalendarError::Other(ref message) if message.contains("another origin")),
        "{error:?}"
    );
    assert_eq!(hits, 1);

    // Port mismatch: same scheme and host, another port. That origin
    // is never contacted, so the bearer token never reaches it.
    let evil_hits = Arc::new(Mutex::new(0_usize));
    let evil_router = {
        let hits = evil_hits.clone();
        Router::new().route(
            "/v1.0/me/calendars",
            axum::routing::get(move || {
                let hits = hits.clone();
                async move {
                    *hits.lock().unwrap() += 1;
                    Json(serde_json::json!({ "value": [] }))
                }
            }),
        )
    };
    let (evil_origin, evil_server) = crate::test_util::serve(evil_router).await;
    let (error, hits) =
        rejected_next_link(&format!("{evil_origin}/v1.0/me/calendars?$skiptoken=x")).await;
    evil_server.abort();
    assert!(
        matches!(error, CalendarError::Other(ref message) if message.contains("another origin")),
        "{error:?}"
    );
    assert_eq!(hits, 1);
    assert_eq!(*evil_hits.lock().unwrap(), 0);
}

#[tokio::test]
async fn calendar_list_stops_at_the_page_cap() {
    let hits = Arc::new(Mutex::new(0_usize));
    let origin_cell: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let handler = {
        let hits = hits.clone();
        let origin_cell = origin_cell.clone();
        move || {
            let hits = hits.clone();
            let origin_cell = origin_cell.clone();
            async move {
                let page = {
                    let mut hits = hits.lock().unwrap();
                    *hits += 1;
                    *hits
                };
                let origin = origin_cell.lock().unwrap().clone();
                Json(serde_json::json!({
                    "value": [{ "id": format!("cal-{page}"), "name": "Paged" }],
                    "@odata.nextLink":
                        format!("{origin}/v1.0/me/calendars?$skiptoken={}", page + 1)
                }))
            }
        }
    };
    let router = Router::new().route("/v1.0/me/calendars", axum::routing::get(handler));
    let (origin, server) = crate::test_util::serve(router).await;
    *origin_cell.lock().unwrap() = origin.clone();
    let provider = test_provider(&origin);
    let options = provider.list_calendar_options(ACCOUNT).await.unwrap();
    server.abort();
    // Every page links onward with a fresh token, so only the page cap
    // stops the walk; it returns what it collected instead of looping.
    assert_eq!(options.len(), MAX_CALENDAR_LIST_PAGES);
    assert_eq!(*hits.lock().unwrap(), MAX_CALENDAR_LIST_PAGES);
    assert_eq!(options[0].id, "cal-1");
    assert_eq!(
        options[MAX_CALENDAR_LIST_PAGES - 1].id,
        format!("cal-{MAX_CALENDAR_LIST_PAGES}")
    );
}

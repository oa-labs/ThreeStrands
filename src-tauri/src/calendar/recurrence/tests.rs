use super::super::tests::{denver_instance, denver_master, series_request, update_request};
use super::*;
use crate::models::EventChangeScope;

#[test]
fn series_patch_reads_a_utc_request_as_wall_clock_time_in_the_series_zone() {
    // The edit dialog sends UTC. 10:00 in Denver in July is 16:00Z, and
    // 17:30 in Denver is 23:30Z, still the same Denver day though the
    // instance's date in UTC differs at the evening end.
    let mut request = series_request();
    request.start = "2026-07-08T16:00:00.000Z".into();
    request.end = "2026-07-08T17:00:00.000Z".into();
    let patch = series_update_patch(&request, &denver_instance(), &denver_master()).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({"dateTime": "2026-01-07T10:00:00-07:00", "date": null, "timeZone": "America/Denver"})
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({"dateTime": "2026-01-07T11:00:00-07:00", "date": null, "timeZone": "America/Denver"})
    );

    let mut evening = series_request();
    evening.start = "2026-07-06T23:30:00Z".into();
    evening.end = "2026-07-07T00:30:00Z".into();
    let patch = series_update_patch(&evening, &denver_instance(), &denver_master()).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({"dateTime": "2026-01-05T17:30:00-07:00", "date": null, "timeZone": "America/Denver"})
    );
}

#[test]
fn series_patch_applies_wall_clock_date_time_and_duration_to_the_master() {
    // The January master is on standard time (-07:00), the July instance
    // on daylight time (-06:00); moving it two days later and an hour
    // later must move the master two days and to 10:00 wall-clock.
    let mut request = series_request();
    request.start = "2026-07-08T10:00:00-06:00".into();
    request.end = "2026-07-08T11:00:00-06:00".into();
    let patch = series_update_patch(&request, &denver_instance(), &denver_master()).unwrap();
    assert_eq!(patch["summary"], "Planning");
    assert_eq!(
        patch["start"],
        serde_json::json!({"dateTime": "2026-01-07T10:00:00-07:00", "date": null, "timeZone": "America/Denver"})
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({"dateTime": "2026-01-07T11:00:00-07:00", "date": null, "timeZone": "America/Denver"})
    );
    // Attendees merge against the master's list, keeping Jane's RSVP
    // even though the instance copy Google returned did not list her.
    assert_eq!(
        patch["attendees"],
        serde_json::json!([
            {"email": "work@example.com", "self": true, "responseStatus": "accepted"},
            {"email": "jane@example.com", "responseStatus": "accepted"},
            {"email": "new@example.com"}
        ])
    );
}

#[test]
fn series_patch_uses_the_masters_offset_when_it_has_no_time_zone() {
    let master = serde_json::json!({
        "id": "master-1",
        "start": {"dateTime": "2026-01-05T09:30:00-07:00"},
        "end": {"dateTime": "2026-01-05T10:00:00-07:00"}
    });
    // With no named zone there is no daylight saving to follow: the UTC
    // request is read at the master's fixed offset (17:00Z is 10:00 at -07:00).
    let mut request = series_request();
    request.start = "2026-07-06T17:00:00Z".into();
    request.end = "2026-07-06T18:00:00Z".into();
    let patch = series_update_patch(&request, &denver_instance(), &master).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({"dateTime": "2026-01-05T10:00:00-07:00", "date": null})
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({"dateTime": "2026-01-05T11:00:00-07:00", "date": null})
    );
    assert!(patch["start"].get("timeZone").is_none());
    assert!(patch["end"].get("timeZone").is_none());
}

#[test]
fn series_patch_shifts_an_all_day_series_by_whole_days() {
    let mut request = update_request(true);
    request.scope = EventChangeScope::Series;
    request.start = "2026-07-08".into();
    request.end = "2026-07-10".into();
    let instance = serde_json::json!({
        "id": "instance-1", "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-07-06"}
    });
    let master = serde_json::json!({
        "id": "master-1",
        "start": {"date": "2026-01-05"}, "end": {"date": "2026-01-07"}
    });
    let patch = series_update_patch(&request, &instance, &master).unwrap();
    assert_eq!(
        patch["start"],
        serde_json::json!({"date": "2026-01-07", "dateTime": null})
    );
    assert_eq!(
        patch["end"],
        serde_json::json!({"date": "2026-01-09", "dateTime": null})
    );
}

#[test]
fn series_patch_refuses_timed_all_day_switches_and_missing_series_data() {
    let mut all_day_request = update_request(true);
    all_day_request.scope = EventChangeScope::Series;
    assert_eq!(
        series_update_patch(&all_day_request, &denver_instance(), &denver_master()).unwrap_err(),
        SERIES_TIME_SWITCH
    );
    let all_day_instance = serde_json::json!({
        "id": "instance-1", "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-07-06"}
    });
    let all_day_master = serde_json::json!({
        "id": "master-1",
        "start": {"date": "2026-01-05"}, "end": {"date": "2026-01-06"}
    });
    assert_eq!(
        series_update_patch(&series_request(), &all_day_instance, &all_day_master).unwrap_err(),
        SERIES_TIME_SWITCH
    );
    let without_original = serde_json::json!({
        "id": "instance-1", "recurringEventId": "master-1"
    });
    assert_eq!(
        series_update_patch(&series_request(), &without_original, &denver_master()).unwrap_err(),
        DOES_NOT_REPEAT
    );
}

#[test]
fn reads_series_recurrence_lines_and_refuses_untrusted_shapes() {
    assert_eq!(
        recurrence_lines(&serde_json::json!({
            "recurrence": ["RRULE:FREQ=MONTHLY;BYDAY=3MO", "EXDATE:20261215T170000Z"]
        }))
        .unwrap(),
        vec![
            "RRULE:FREQ=MONTHLY;BYDAY=3MO".to_string(),
            "EXDATE:20261215T170000Z".to_string()
        ]
    );
    // A master with no recurrence has no lines.
    assert_eq!(
        recurrence_lines(&serde_json::json!({})).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        recurrence_lines(&serde_json::json!({"recurrence": []})).unwrap(),
        Vec::<String>::new()
    );
    // A recurrence that is not a list is refused, never guessed at.
    assert!(recurrence_lines(&serde_json::json!({"recurrence": "RRULE:FREQ=DAILY"})).is_err());
    assert!(recurrence_lines(&serde_json::json!({"recurrence": {"rule": "DAILY"}})).is_err());
    assert!(recurrence_lines(&serde_json::json!({"recurrence": null})).is_err());
    // Non-string entries are dropped; the strings around them survive.
    assert_eq!(
            recurrence_lines(&serde_json::json!({
                "recurrence": ["RRULE:FREQ=WEEKLY", 42, null, {"rule": "DAILY"}, "EXDATE:20261215T170000Z"]
            }))
            .unwrap(),
            vec![
                "RRULE:FREQ=WEEKLY".to_string(),
                "EXDATE:20261215T170000Z".to_string()
            ]
        );
    // Past either bound is an error, never a silent truncation.
    let too_many = serde_json::json!({
        "recurrence": (0..=MAX_RECURRENCE_LINES).map(|_| "RRULE:FREQ=DAILY").collect::<Vec<_>>()
    });
    assert!(recurrence_lines(&too_many).is_err());
    let at_the_count_bound = serde_json::json!({
        "recurrence": (0..MAX_RECURRENCE_LINES).map(|_| "RRULE:FREQ=DAILY").collect::<Vec<_>>()
    });
    assert_eq!(
        recurrence_lines(&at_the_count_bound).unwrap().len(),
        MAX_RECURRENCE_LINES
    );
    let too_long = serde_json::json!({
        "recurrence": ["x".repeat(MAX_RECURRENCE_LINE_BYTES + 1)]
    });
    assert!(recurrence_lines(&too_long).is_err());
    let at_the_length_bound = serde_json::json!({
        "recurrence": ["x".repeat(MAX_RECURRENCE_LINE_BYTES)]
    });
    assert_eq!(recurrence_lines(&at_the_length_bound).unwrap().len(), 1);
}

#[test]
fn scheduling_refuses_recurrence_masters_but_accepts_individual_instances() {
    assert!(validate_rescheduling_resource(
        &serde_json::json!({"recurrence":["RRULE:FREQ=WEEKLY"]})
    )
    .is_err());
    assert!(validate_rescheduling_resource(&serde_json::json!({"recurringEventId":"series", "originalStartTime":{"dateTime":"2099-09-21T13:00:00Z"}})).is_ok());
    assert!(validate_rescheduling_resource(&serde_json::json!({"id":"single-event"})).is_ok());
}

#[test]
fn following_delete_truncates_timed_series_in_utc_and_strips_count() {
    let mut master = denver_master();
    master["recurrence"] = serde_json::json!([
        "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=12;BYDAY=MO",
        "EXDATE;TZID=America/Denver:20260316T093000"
    ]);
    // 2026-07-06T09:30:00-06:00 is 2026-07-06T15:30:00Z; cutoff is one second earlier.
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap(),
        FollowingDeletePlan::TruncateMaster(vec![
            "RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;UNTIL=20260706T152959Z".into(),
            "EXDATE;TZID=America/Denver:20260316T093000".into(),
        ])
    );
}

#[test]
fn following_delete_truncates_all_day_series_to_the_previous_day() {
    let master = serde_json::json!({
        "id": "master-1",
        "start": {"date": "2026-01-05"},
        "end": {"date": "2026-01-06"},
        "recurrence": ["RRULE:FREQ=WEEKLY;COUNT=10"]
    });
    let instance = serde_json::json!({
        "id": "instance-1",
        "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-07-06"}
    });
    assert_eq!(
        following_delete_plan(&instance, &master).unwrap(),
        FollowingDeletePlan::TruncateMaster(vec!["RRULE:FREQ=WEEKLY;UNTIL=20260705".into()])
    );
}

#[test]
fn following_delete_keeps_an_earlier_until_and_replaces_a_later_one() {
    let mut master = denver_master();
    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY;UNTIL=20261231T235959Z"]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap(),
        FollowingDeletePlan::TruncateMaster(
            vec!["RRULE:FREQ=WEEKLY;UNTIL=20260706T152959Z".into()]
        )
    );

    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY;UNTIL=20260601T235959Z"]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap(),
        FollowingDeletePlan::TruncateMaster(
            vec!["RRULE:FREQ=WEEKLY;UNTIL=20260601T235959Z".into()]
        )
    );

    // Local UNTIL in master zone: 2026-07-06T08:00:00 in America/Denver is 14:00:00Z, earlier than 15:29:59Z.
    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY;UNTIL=20260706T080000"]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap(),
        FollowingDeletePlan::TruncateMaster(vec!["RRULE:FREQ=WEEKLY;UNTIL=20260706T080000".into()])
    );

    let all_day_master = serde_json::json!({
        "id": "master-1",
        "start": {"date": "2026-01-05"},
        "end": {"date": "2026-01-06"},
        "recurrence": ["RRULE:FREQ=WEEKLY;UNTIL=20260501"]
    });
    let all_day_instance = serde_json::json!({
        "id": "instance-1",
        "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-07-06"}
    });
    assert_eq!(
        following_delete_plan(&all_day_instance, &all_day_master).unwrap(),
        FollowingDeletePlan::TruncateMaster(vec!["RRULE:FREQ=WEEKLY;UNTIL=20260501".into()])
    );
}

#[test]
fn following_delete_removes_the_master_for_the_first_or_earlier_occurrence() {
    let mut master = denver_master();
    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY"]);

    let mut first = denver_instance();
    first["originalStartTime"] = serde_json::json!({"dateTime": "2026-01-05T09:30:00-07:00"});
    assert_eq!(
        following_delete_plan(&first, &master).unwrap(),
        FollowingDeletePlan::DeleteMaster
    );

    let mut earlier = denver_instance();
    earlier["originalStartTime"] = serde_json::json!({"dateTime": "2026-01-04T09:30:00-07:00"});
    assert_eq!(
        following_delete_plan(&earlier, &master).unwrap(),
        FollowingDeletePlan::DeleteMaster
    );

    let all_day_master = serde_json::json!({
        "id": "master-1",
        "start": {"date": "2026-01-05"},
        "end": {"date": "2026-01-06"},
        "recurrence": ["RRULE:FREQ=WEEKLY"]
    });
    let all_day_first = serde_json::json!({
        "id": "instance-1",
        "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-01-05"}
    });
    assert_eq!(
        following_delete_plan(&all_day_first, &all_day_master).unwrap(),
        FollowingDeletePlan::DeleteMaster
    );
}

#[test]
fn following_delete_prunes_future_rdates_and_refuses_unparseable_ones() {
    let mut master = denver_master();
    master["recurrence"] = serde_json::json!([
        "RRULE:FREQ=WEEKLY",
        "RDATE:20260301T163000Z,20260706T153000Z,20260801T153000Z",
        "RDATE;TZID=America/Denver:20260710T093000"
    ]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap(),
        FollowingDeletePlan::TruncateMaster(vec![
            "RRULE:FREQ=WEEKLY;UNTIL=20260706T152959Z".into(),
            "RDATE:20260301T163000Z".into(),
        ])
    );

    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY", "RDATE:not-a-date"]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap_err(),
        SERIES_RECURRENCE_UNSUPPORTED
    );

    master["recurrence"] = serde_json::json!([
        "RRULE:FREQ=WEEKLY",
        "RDATE;TZID=Mars/Olympus:20260301T093000"
    ]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap_err(),
        SERIES_RECURRENCE_UNSUPPORTED
    );
}

#[test]
fn following_delete_refuses_missing_recurrence_or_mismatched_start_shapes() {
    assert_eq!(
        following_delete_plan(&denver_instance(), &denver_master()).unwrap_err(),
        SERIES_RECURRENCE_MISSING
    );

    let mut master = denver_master();
    master["recurrence"] = serde_json::json!(["EXDATE:20260706T153000Z"]);
    assert_eq!(
        following_delete_plan(&denver_instance(), &master).unwrap_err(),
        SERIES_RECURRENCE_MISSING
    );

    let all_day_instance = serde_json::json!({
        "id": "instance-1",
        "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-07-06"}
    });
    master["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY"]);
    assert_eq!(
        following_delete_plan(&all_day_instance, &master).unwrap_err(),
        SERIES_DETAILS_MISSING
    );

    let mut no_start = master.clone();
    no_start.as_object_mut().unwrap().remove("start");
    assert_eq!(
        following_delete_plan(&denver_instance(), &no_start).unwrap_err(),
        SERIES_DETAILS_MISSING
    );

    let mut no_original = denver_instance();
    no_original
        .as_object_mut()
        .unwrap()
        .remove("originalStartTime");
    assert_eq!(
        following_delete_plan(&no_original, &master).unwrap_err(),
        DOES_NOT_REPEAT
    );
}

#[test]
fn following_instances_time_min_covers_moved_and_all_day_occurrences() {
    let mut moved = denver_instance();
    moved["start"] = serde_json::json!({"dateTime": "2026-07-04T09:30:00-06:00"});
    let cutoff = original_start(&moved).unwrap();
    assert_eq!(
        following_instances_time_min(&moved, &cutoff),
        "2026-07-04T15:30:00Z"
    );

    let all_day = serde_json::json!({
        "id": "instance-1",
        "recurringEventId": "master-1",
        "originalStartTime": {"date": "2026-07-06"},
        "start": {"date": "2026-07-06"}
    });
    let all_day_cutoff = original_start(&all_day).unwrap();
    assert_eq!(
        following_instances_time_min(&all_day, &all_day_cutoff),
        "2026-07-05T00:00:00Z"
    );
}

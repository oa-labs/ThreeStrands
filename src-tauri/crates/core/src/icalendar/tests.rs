use super::*;

#[test]
fn parses_event_card_fields() {
    let preview = parse(
        concat!(
            "BEGIN:VCALENDAR\r\n",
            "VERSION:2.0\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:planning@example.com\r\n",
            "SUMMARY:Quarterly planning\r\n",
            "DTSTART;TZID=America/New_York:20260918T093000\r\n",
            "DTEND;TZID=America/New_York:20260918T103000\r\n",
            "LOCATION:Room 4B\r\n",
            "DESCRIPTION:Review the roadmap\r\n",
            "ORGANIZER;CN=Jane Doe:mailto:jane@example.com\r\n",
            "ATTENDEE:mailto:alex@example.com\r\n",
            "RRULE:FREQ=MONTHLY\r\n",
            "STATUS:CONFIRMED\r\n",
            "END:VEVENT\r\n",
            "END:VCALENDAR\r\n"
        )
        .as_bytes(),
    )
    .unwrap();

    assert_eq!(preview.events.len(), 1);
    let event = &preview.events[0];
    assert_eq!(event.uid.as_deref(), Some("planning@example.com"));
    assert_eq!(event.title, "Quarterly planning");
    assert_eq!(event.start.as_deref(), Some("2026-09-18T09:30:00-04:00"));
    assert_eq!(event.end.as_deref(), Some("2026-09-18T10:30:00-04:00"));
    assert_eq!(event.time_zone, None);
    assert_eq!(event.location.as_deref(), Some("Room 4B"));
    assert_eq!(event.organizer.as_deref(), Some("Jane Doe"));
    assert_eq!(event.attendee_count, 1);
    assert!(event.recurring);
    assert_eq!(event.status.as_deref(), Some("CONFIRMED"));
}

fn times_of(ics: &str) -> (Option<String>, Option<String>, Option<String>) {
    let event = parse(ics.as_bytes()).unwrap().events.remove(0);
    (event.start, event.end, event.time_zone)
}

fn event_with(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:zone@example.com\r\nSUMMARY:Zone check\r\n{lines}END:VEVENT\r\nEND:VCALENDAR\r\n")
}

#[test]
fn converts_iana_and_windows_zone_names_to_exact_moments() {
    // Google and Apple send IANA names; Outlook and Exchange send Windows names.
    for zone in ["America/New_York", "Eastern Standard Time"] {
        assert_eq!(
            times_of(&event_with(&format!(
                "DTSTART;TZID={zone}:20260918T093000\r\nDTEND;TZID={zone}:20260918T103000\r\n"
            ))),
            (
                Some("2026-09-18T09:30:00-04:00".into()),
                Some("2026-09-18T10:30:00-04:00".into()),
                None
            ),
            "{zone}"
        );
    }
}

#[test]
fn applies_the_zone_offset_in_effect_on_the_event_date() {
    assert_eq!(
        times_of(&event_with(
            "DTSTART;TZID=America/New_York:20261210T093000\r\n"
        ))
        .0
        .as_deref(),
        Some("2026-12-10T09:30:00-05:00")
    );
}

#[test]
fn resolves_a_zone_defined_inside_the_file() {
    let ics = concat!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n",
            "BEGIN:VTIMEZONE\r\nTZID:Office Time\r\nX-LIC-LOCATION:Europe/Berlin\r\n",
            "BEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\n",
            "BEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nEND:DAYLIGHT\r\n",
            "END:VTIMEZONE\r\n",
            "BEGIN:VEVENT\r\nUID:berlin@example.com\r\nSUMMARY:Standup\r\n",
            "DTSTART;TZID=Office Time:20260918T093000\r\nDTEND;TZID=Office Time:20260918T094500\r\n",
            "END:VEVENT\r\nEND:VCALENDAR\r\n",
        );
    assert_eq!(
        times_of(ics),
        (
            Some("2026-09-18T09:30:00+02:00".into()),
            Some("2026-09-18T09:45:00+02:00".into()),
            None
        )
    );
}

#[test]
fn resolves_start_and_end_zones_independently() {
    assert_eq!(
            times_of(&event_with("DTSTART;TZID=America/New_York:20260918T090000\r\nDTEND;TZID=Europe/London:20260918T150000\r\n")),
            (Some("2026-09-18T09:00:00-04:00".into()), Some("2026-09-18T15:00:00+01:00".into()), None)
        );
}

#[test]
fn keeps_wall_clock_time_and_reports_a_zone_it_cannot_resolve() {
    assert_eq!(
            times_of(&event_with("DTSTART;TZID=Olympus Mons Time:20260918T093000\r\nDTEND;TZID=Olympus Mons Time:20260918T103000\r\n")),
            (Some("2026-09-18T09:30:00".into()), Some("2026-09-18T10:30:00".into()), Some("Olympus Mons Time".into()))
        );
}

#[test]
fn keeps_utc_floating_and_all_day_values_as_written() {
    assert_eq!(
        times_of(&event_with("DTSTART:20260918T133000Z\r\n"))
            .0
            .as_deref(),
        Some("2026-09-18T13:30:00Z")
    );
    assert_eq!(
        times_of(&event_with("DTSTART:20260918T093000\r\n")),
        (Some("2026-09-18T09:30:00".into()), None, None)
    );
    assert_eq!(
        times_of(&event_with(
            "DTSTART;VALUE=DATE;TZID=America/New_York:20260918\r\n"
        )),
        (Some("2026-09-18".into()), None, None)
    );
}

#[test]
fn rejects_calendars_without_events() {
    assert_eq!(
        parse(b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n"),
        Err("Calendar attachment does not contain an event".into())
    );
}

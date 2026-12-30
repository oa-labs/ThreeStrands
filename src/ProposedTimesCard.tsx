import { useContext, useEffect, useId, useMemo, useRef, useState } from "react";
import { IN_PERSON_MEETING_TYPES, type AvailabilityCandidate, type AvailabilityPreferences, type CheckedProposedTime, type MeetingType, type ProposedDay, type ProposedTime, type ScheduleEvent } from "./domain";
import { mailClient } from "./data/client";
import { CALENDAR_AVAILABILITY_CHANGED } from "./calendarAvailability";
import { friendlyZoneName, timeZoneChoices } from "./calendarTime";
import { formatLength, MEETING_LENGTHS } from "./MeetingScheduler";
import { AvailabilityProfileChoiceContext, AvailabilityProfileSelect } from "./AvailabilityProfileChoice";
import { useStableValue } from "./useStableValue";
import { breakWarning, cachedEventsInRange, eventsInRange } from "./SlotDayPreview";
import { SlotDayToggle } from "./SlotDayToggle";
import { errorMessage } from "./errors";

export function ProposedTimesCard({ times: offered, preferences: givenPreferences, meetingType = null, sender = null, intoDraft, onReplyWithTimes, onAcceptTime, onFindOtherTimes, calendarConnected, onOpenCalendarSettings }: {
  times: ProposedTime[];
  preferences: AvailabilityPreferences;
  /** The meal or coffee the offered times are for, when the email states it. */
  meetingType?: MeetingType | null;
  /**
   * Who sent the times. A zone chosen here is remembered for them, and the
   * zone remembered earlier is the one assumed until the user picks another.
   */
  sender?: { email: string; name: string | null } | null;
  intoDraft?: boolean;
  calendarConnected: boolean;
  onReplyWithTimes(times: AvailabilityCandidate[]): void;
  /**
   * Takes one of the sender's times: the event dialog opens for it, and the
   * confirmation reply follows once the event is saved. Not offered while
   * writing a draft, where the times go into the draft instead.
   */
  onAcceptTime?(slot: { start: string; end: string }): void;
  onFindOtherTimes(): void;
  onOpenCalendarSettings(): void;
}) {
  const generation = useRef(0);
  const ids = useId();
  // A meal or coffee invitation uses its associated profile's hours and
  // default length, as MeetingScheduler does; exact times keep the account's
  // preferences when no meeting type is known.
  const profileChoice = useContext(AvailabilityProfileChoiceContext);
  const meetingHours = profileChoice?.forMeetingType?.(meetingType);
  const preferences = useStableValue(meetingHours?.preferences ?? givenPreferences);
  const hasDateRow = offered.some((time) => !time.localStart && Boolean(time.localDate));
  const needsHoursChoice = Boolean(meetingType && meetingHours && meetingHours.selectedId === null && hasDateRow);
  const inPerson = meetingType ? IN_PERSON_MEETING_TYPES[meetingType] : false;
  const [zoneOverride, setZone] = useState<string | null>(null);
  // What was remembered for this sender; undefined until it has been read, so the first check uses it.
  const senderEmail = sender?.email ?? null;
  const [remembered, setRemembered] = useState<{ email: string | null; zone: string | null } | null>(senderEmail ? null : { email: null, zone: null });
  const rememberedZone = remembered?.email === senderEmail ? remembered.zone : null;
  const zoneKnown = remembered?.email === senderEmail;
  useEffect(() => {
    if (!senderEmail) return;
    let current = true;
    mailClient.getContactTimeZone(senderEmail)
      .then((zone) => { if (current) setRemembered({ email: senderEmail, zone }); })
      .catch(() => { if (current) setRemembered({ email: senderEmail, zone: null }); });
    return () => { current = false; };
  }, [senderEmail]);
  const zone = zoneOverride ?? rememberedZone ?? preferences.timeZone;
  const [picking, setPicking] = useState(false);
  const pickerRef = useRef<HTMLSelectElement>(null);
  const changeRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  const [rememberFailed, setRememberFailed] = useState(false);
  // The full list is long; build it only once the picker is opened.
  const zones = useMemo(() => picking ? timeZoneChoices(zone) : null, [picking, zone]);
  useEffect(() => { if (picking) pickerRef.current?.focus(); }, [picking]);
  useEffect(() => {
    if (!picking && returnFocus.current) { returnFocus.current = false; changeRef.current?.focus(); }
  }, [picking]);
  const chooseZone = (value: string) => {
    setZone(value);
    returnFocus.current = true;
    setPicking(false);
    if (!senderEmail) return;
    // Choosing the reader's own zone is the default again, so nothing needs remembering.
    setRememberFailed(false);
    mailClient.setContactTimeZone(senderEmail, sender?.name ?? null, value === preferences.timeZone ? null : value)
      .catch(() => setRememberFailed(true));
  };
  // Most emails never say how long; assume the usual length visibly instead of refusing the time.
  const [lengthOverride, setLength] = useState<number | null>(null);
  const length = lengthOverride ?? preferences.defaultDurationMinutes;
  const lengthUnstated = offered.some((time) => !time.durationMinutes);
  const times = useMemo(
    () => lengthUnstated ? offered.map((time) => time.durationMinutes ? time : { ...time, durationMinutes: length }) : offered,
    [offered, lengthUnstated, length],
  );
  const [rows, setRows] = useState<CheckedProposedTime[] | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [previewing, setPreviewing] = useState<number | null>(null);
  const previewInitialized = useRef(false);
  const [attempt, setAttempt] = useState(0);
  const [error, setError] = useState("");
  const [checking, setChecking] = useState(false);
  const [checkingAction, setCheckingAction] = useState<"reply" | "accept" | "choose" | null>(null);
  const [spanEvents, setSpanEvents] = useState<ScheduleEvent[] | null>(null);
  useEffect(() => {
    const refresh = () => { setRows(null); setSelected(new Set()); setAttempt((value) => value + 1); };
    window.addEventListener(CALENDAR_AVAILABILITY_CHANGED, refresh);
    return () => window.removeEventListener(CALENDAR_AVAILABILITY_CHANGED, refresh);
  }, []);
  useEffect(() => {
    const version = ++generation.current;
    const current = () => generation.current === version;
    setRows(null);
    setSelected(new Set());
    setError("");
    if (calendarConnected && zoneKnown && !needsHoursChoice) {
      void mailClient.checkProposedTimes({ times, assumedTimeZone: zone, preferences, ...(inPerson ? { inPerson: true } : {}) }).then((result) => {
        if (current()) setRows(result);
      }).catch((reason) => { if (current()) setError(errorMessage(reason)); });
    }
    return () => { generation.current = version + 1; };
  }, [times, zone, zoneKnown, preferences, attempt, calendarConnected, needsHoursChoice, inPerson]);

  // One resolvable time opens its day; several stay collapsed until chosen.
  useEffect(() => {
    if (!rows) {
      previewInitialized.current = false;
      setPreviewing(null);
      return;
    }
    const resolvable = rows.flatMap((row, index) => row.day || (row.start && row.end) ? [index] : []);
    if (!previewInitialized.current) {
      previewInitialized.current = true;
      setPreviewing(resolvable.length === 1 ? resolvable[0] ?? null : null);
      return;
    }
    setPreviewing((current) => current !== null && resolvable.includes(current) ? current : null);
  }, [rows]);

  // Meetings across every resolvable time, so each row can flag a tight break while collapsed.
  const spanKey = rows
    ?.flatMap((row) => row.start && row.end ? [`${row.start}|${row.end}`] : [])
    .join(",") ?? "";
  useEffect(() => {
    if (!spanKey || !calendarConnected) {
      setSpanEvents(null);
      return;
    }
    const bounds = spanKey.split(",").flatMap((part) => {
      const [start, end] = part.split("|");
      return start !== undefined && end !== undefined ? [{ start, end }] : [];
    });
    const start = bounds.map((bound) => bound.start).sort()[0];
    const end = bounds.map((bound) => bound.end).sort().at(-1);
    if (start === undefined || end === undefined) {
      setSpanEvents(null);
      return;
    }
    setSpanEvents(cachedEventsInRange(start, end));
    let current = true;
    eventsInRange(start, end)
      .then((events) => { if (current) setSpanEvents(events); })
      .catch(() => undefined);
    return () => { current = false; };
  }, [spanKey, calendarConnected]);

  const selectable = (row: CheckedProposedTime): boolean => {
    if (row.issue || row.check?.status !== "free") return false;
    if (row.day) return row.day.openings.some((opening) => Date.parse(opening.end) > Date.now());
    return Boolean(row.start && row.end && Date.parse(row.start) > Date.now());
  };
  // Recheck immediately before claiming any time works; keep other rows visible.
  const recheck = async (proceed: (fresh: CheckedProposedTime[], chosen: number[]) => void, action: "reply" | "accept" | "choose") => {
    const version = generation.current;
    setChecking(true);
    setCheckingAction(action);
    setError("");
    try {
      const fresh = await mailClient.checkProposedTimes({ times, assumedTimeZone: zone, preferences, ...(inPerson ? { inPerson: true } : {}) });
      if (version !== generation.current) return;
      setRows(fresh);
      const dayChanged = (index: number) => {
        const before = rows?.[index]?.day;
        const after = fresh[index]?.day;
        if (!before && !after) return false;
        if (!before || !after) return true;
        return before.hoursStart !== after.hoursStart || before.hoursEnd !== after.hoursEnd
          || JSON.stringify(before.openings) !== JSON.stringify(after.openings);
      };
      const usable = (index: number) => Boolean(fresh[index] && selectable(fresh[index]) && !dayChanged(index));
      if ([...selected].some((index) => !usable(index))) {
        setSelected(new Set([...selected].filter(usable)));
        setError("Availability changed. Review the updated times before drafting your reply.");
        return;
      }
      proceed(fresh, [...selected].sort((a, b) => a - b));
    } catch (reason) { if (version === generation.current) setError(errorMessage(reason)); }
    finally { setChecking(false); setCheckingAction(null); }
  };
  // A day is whole when its openings cover the day's hours with no gap.
  const dayIsWhole = (day: ProposedDay): boolean => {
    if (!day.openings.length) return false;
    const sorted = [...day.openings].sort((left, right) => Date.parse(left.start) - Date.parse(right.start));
    const first = sorted[0];
    const last = sorted.at(-1);
    if (!first || !last) return false;
    if (Date.parse(first.start) !== Date.parse(day.hoursStart) || Date.parse(last.end) !== Date.parse(day.hoursEnd)) return false;
    return sorted.every((opening, index) => {
      const previous = sorted[index - 1];
      return index === 0 || (previous !== undefined && Date.parse(previous.end) === Date.parse(opening.start));
    });
  };
  const reply = () => recheck((fresh, chosen) => onReplyWithTimes(chosen.flatMap((index) => {
    const checked = fresh[index];
    if (!checked) return [];
    if (checked.day) {
      const day = checked.day;
      return day.openings.map((opening) => ({
        start: opening.start, end: opening.end, status: "verified" as const,
        day: { date: day.date, whole: dayIsWhole(day), meetingType },
      }));
    }
    if (checked.start === null || checked.end === null) return [];
    return [{ start: checked.start, end: checked.end, status: "verified" as const }];
  })), "reply");
  const accept = () => recheck((fresh, [index]) => {
    const checked = index === undefined ? undefined : fresh[index];
    if (!checked?.start || !checked.end) return;
    onAcceptTime?.({ start: checked.start, end: checked.end });
  }, "accept");
  // One ticked day can be taken at its first opening; the reply stays primary.
  const chooseTime = () => recheck((fresh, [index]) => {
    if (index === undefined) return;
    const first = fresh[index]?.day?.openings[0];
    if (!first) return;
    const minutes = times[index]?.durationMinutes ?? length;
    onAcceptTime?.({ start: first.start, end: new Date(Date.parse(first.start) + minutes * 60_000).toISOString() });
  }, "choose");
  const singleSelected = selected.size === 1 ? [...selected][0] : undefined;
  const acceptable = Boolean(onAcceptTime) && !intoDraft && singleSelected !== undefined
    && !rows?.[singleSelected]?.day;
  const chooseable = Boolean(onAcceptTime) && !intoDraft && singleSelected !== undefined
    && Boolean(rows?.[singleSelected]?.day);
  const dateInputCount = offered.filter((time) => !time.localStart && time.localDate).length;
  const exactInputCount = offered.filter((time) => Boolean(time.localStart)).length;
  // Names what is ticked, or what the email offers until something is.
  const replyWithDates = selected.size > 0
    ? [...selected].every((index) => Boolean(rows?.[index]?.day))
    : dateInputCount > 0 && exactInputCount === 0;
  const replyLabel = intoDraft
    ? (replyWithDates ? "Insert Selected Dates" : "Insert Selected Times")
    : (replyWithDates ? "Draft Reply With Selected Dates" : "Draft Reply With Selected Times");
  const durations = [...new Set(offered.map((time) => time.durationMinutes))];
  const lengths = [...new Set([...MEETING_LENGTHS, length])].sort((a, b) => a - b);
  const anySelectable = Boolean(rows?.some(selectable));
  const hasExactTime = offered.some((time) => Boolean(time.localStart));
  // Mention the reader's own zone only when it differs from the zone the email's times are in.
  const converted = offered.some((time) => Boolean(time.localStart) && (time.timeZone ?? zone) !== preferences.timeZone);
  const summaryKind = dateInputCount && exactInputCount ? "dates and times"
    : dateInputCount ? (offered.length === 1 ? "date" : "dates")
    : offered.length === 1 ? "time" : "times";
  const format = (row: CheckedProposedTime) => {
    if (!row.start || !row.end) return null;
    const day = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone: preferences.timeZone }).format(new Date(row.start));
    const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone: preferences.timeZone });
    return `${day} · ${clock.formatRange(new Date(row.start), new Date(row.end))}`;
  };
  const formatDayTitle = (iso: string, timeZone: string = preferences.timeZone) =>
    new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone }).format(new Date(iso));
  const formatLocalDate = (date: string) => {
    const parsed = Date.parse(`${date}T12:00:00Z`);
    return Number.isNaN(parsed) ? date : formatDayTitle(new Date(parsed).toISOString(), "UTC");
  };
  const formatClockRange = (start: string, end: string) =>
    new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone: preferences.timeZone }).formatRange(new Date(start), new Date(end));
  const dayDetail = (row: CheckedProposedTime, minutes: number) => {
    const day = row.day!;
    const openings = day.openings.map((opening) => formatClockRange(opening.start, opening.end)).join(", ");
    if (row.check?.status === "free") return `Free ${openings}`;
    if (row.check?.status === "conflicting") return `No ${formatLength(minutes)} opening`;
    // Part of the day may be busy, so name what is open instead of claiming no conflict.
    if (row.check?.status === "partiallyChecked") return `Partially checked — ${openings} is open on checked calendars`;
    if (row.check?.status === "unverified") return "Unable to check — no calendar could be checked";
    return "Not checked";
  };
  const issueCounts = new Map<string, number>();
  rows?.forEach((row) => { if (row.issue) issueCounts.set(row.issue, (issueCounts.get(row.issue) ?? 0) + 1); });
  const sharedIssues = [...issueCounts.entries()].filter(([, count]) => count >= 2).map(([issue]) => issue);
  const currentYear = Number(new Intl.DateTimeFormat("en-US", { year: "numeric", timeZone: preferences.timeZone }).format(new Date()));
  type DayGroup = { key: string; heading: string; headingId: string; indices: number[] };
  let dayGroups: DayGroup[] | null = null;
  if (rows?.length && rows.every((row) => row.day)) {
    const byKey = new Map<string, DayGroup>();
    rows.forEach((row, index) => {
      const key = row.day!.date.slice(0, 7);
      let group = byKey.get(key);
      if (!group) {
        const [yearText, monthText] = key.split("-");
        const year = Number(yearText); const month = Number(monthText);
        const monthName = new Intl.DateTimeFormat(undefined, { month: "long", timeZone: "UTC" }).format(new Date(Date.UTC(year, month - 1, 15)));
        group = { key, heading: year === currentYear ? monthName : `${monthName} ${year}`, headingId: `${ids}-month-${key}`, indices: [] };
        byKey.set(key, group);
      }
      group.indices.push(index);
    });
    if (byKey.size > 1 || rows.some((row) => Number(row.day!.date.slice(0, 4)) !== currentYear)) dayGroups = [...byKey.values()];
  }
  const renderRow = (index: number) => {
    const time = offered[index];
    if (!time) return null;
    const row = rows?.[index];
    const day = row?.day ?? null;
    // Keep one sender option number. Dates such as "10.31" are not list markers.
    const marker = /^\s*(?:\((\d+)\)|(\d+)[.)])\s+/.exec(time.sourceText);
    const senderNumber = marker?.[1] ?? marker?.[2] ?? null;
    const stripped = time.sourceText.slice(marker?.[0].length ?? 0);
    let title: string;
    if (day) title = `${senderNumber ? `${senderNumber}. ` : ""}${formatDayTitle(day.hoursStart)}`;
    else if (!time.localStart && time.localDate) title = `${senderNumber ? `${senderNumber}. ` : ""}${formatLocalDate(time.localDate)}`;
    else if (row?.issue) title = senderNumber ? `${senderNumber}. ${stripped || time.sourceText}` : stripped || time.sourceText;
    else {
      const number = senderNumber ?? String(index + 1);
      const formatted = row ? format(row) : null;
      title = `${number}. ${formatted || stripped}`;
    }
    const sharedAt = row?.issue ? sharedIssues.indexOf(row.issue) : -1;
    const sharedId = sharedAt >= 0 ? `${ids}-shared-issue-${sharedAt}` : null;
    const statusText = row?.issue
      ?? (day && row ? dayDetail(row, times[index]?.durationMinutes ?? length)
        : row?.check?.status === "free" ? "Free"
          : row?.check?.status === "conflicting" ? "Conflict"
            : row?.check?.status === "partiallyChecked" ? "Partially checked — no conflict found on checked calendars"
              : row?.check?.status === "unverified" ? "Unable to check — no calendar could be checked" : "Not checked");
    const suffixParts = [
      row?.outsideWorkingHours ? "Outside your usual hours" : null,
      !day && row?.start && !time.durationMinutes ? `Assumes ${formatLength(length)}` : null,
    ].filter(Boolean);
    const detail = sharedId ? suffixParts.join(" · ") : [statusText, ...suffixParts].join(" · ");
    const checked = selected.has(index);
    const detailId = `${ids}-${index}`;
    const slot = row?.start && row?.end ? { start: row.start, end: row.end } : null;
    const previewSlot = day ? (day.openings[0] ?? { start: day.hoursStart, end: day.hoursEnd }) : slot;
    const open = previewing === index;
    const context = { conflicts: row?.check?.conflicts ?? [] };
    const warning = day ? null : slot && spanEvents ? breakWarning(spanEvents, slot, context) : null;
    return <li key={index} className="proposed-time">
      <SlotDayToggle
        id={`${ids}-day-${index}`}
        label={<span className="proposed-time-title">{title}</span>}
        slot={previewSlot}
        timeZone={preferences.timeZone}
        warning={warning}
        open={open}
        onToggle={() => setPreviewing(open ? null : index)}
        checked={checked}
        context={context}
        leading={<label className="meeting-slot-check">
          <input type="checkbox" checked={checked} disabled={checking || !row || !selectable(row)} aria-label={`Include ${title}`} aria-describedby={sharedId ? (detail ? `${sharedId} ${detailId}` : sharedId) : detailId}
            onChange={() => setSelected((previous) => {
              const next = new Set(previous); if (next.has(index)) next.delete(index); else next.add(index); return next;
            })} />
        </label>}
      >
        <span className="proposed-time-detail" id={detailId}>{detail}</span>
      </SlotDayToggle>
    </li>;
  };
  return <section aria-label="Proposed times" className="proposed-times">
    <p className="context-section-note proposed-times-summary">{offered.length} proposed {summaryKind}{durations.length === 1 && durations[0] ? ` · ${formatLength(durations[0])} each` : ""}</p>
    {hasExactTime && offered.some((time) => !time.timeZone) ? picking && zones ? <label className="proposed-times-zone">Sender’s timezone
      <select ref={pickerRef} value={zone} disabled={checking} title="The email didn’t say which timezone its times are in." onChange={(event) => chooseZone(event.target.value)}>
        <optgroup label="Common">
          {zones.common.map((choice) => <option key={choice.value} value={choice.value}>{choice.label}</option>)}
        </optgroup>
        <optgroup label="All timezones">
          {zones.all.map((choice) => <option key={choice.value} value={choice.value}>{choice.label}</option>)}
        </optgroup>
      </select>
    </label> : <p className="context-section-note proposed-times-zone-line">Times in {friendlyZoneName(zone)} · <button type="button" ref={changeRef} className="btn-link" disabled={checking} aria-label="Change sender’s timezone" onClick={() => setPicking(true)}>Change</button></p> : null}
    {rememberFailed ? <p className="context-status" role="status">Couldn’t remember this timezone for the sender.</p> : null}
    {lengthUnstated ? <label className="proposed-times-zone">Meeting length
      <select value={length} disabled={checking} title="The email didn’t say how long the meeting is." onChange={(event) => setLength(Number(event.target.value))}>
        {lengths.map((minutes) => <option key={minutes} value={minutes}>{formatLength(minutes)}</option>)}
      </select>
    </label> : null}
    {/* Exact times are checked without a meal's own hours, so name the hours in use rather than asking for some. */}
    <AvailabilityProfileSelect disabled={checking} meetingType={meetingHours?.selectedId === null && !hasDateRow ? null : meetingType} />
    {converted ? <p className="context-status">Shown in your timezone, {friendlyZoneName(preferences.timeZone)}.</p> : null}
    {needsHoursChoice ? <>
      <p className="context-status" role="status">Choose hours for this {meetingType} invitation, or associate a profile in Settings → Availability.</p>
      {profileChoice?.onOpenAvailabilitySettings ? <button type="button" className="btn btn-sm" onClick={profileChoice.onOpenAvailabilitySettings}>Availability Settings</button> : null}
    </> : !calendarConnected ? <button type="button" className="btn btn-sm" onClick={onOpenCalendarSettings}>Connect Calendar</button> : !rows && !error ? <p className="context-status" role="status">Checking proposed times…</p> : anySelectable ? <p className="context-status">Check the {dateInputCount ? (exactInputCount ? "dates and times" : "dates") : "times"} you want to offer.</p> : null}
    {sharedIssues.map((issue, at) => <p key={issue} id={`${ids}-shared-issue-${at}`} className="context-status">{issue}</p>)}
    {dayGroups ? <div className="proposed-times-groups">
      {dayGroups.map((group) => <div key={group.key} className="proposed-times-group" role="group" aria-labelledby={group.headingId}>
        <h3 id={group.headingId} className="proposed-times-month">{group.heading}</h3>
        <ol className="proposed-times-list">{group.indices.map(renderRow)}</ol>
      </div>)}
    </div> : <ol className="proposed-times-list">{offered.map((_, index) => renderRow(index))}</ol>}
    {rows && [...new Set(rows.flatMap((row) => row.check?.uncheckedCalendars ?? []))].length ? <p role="status">Couldn’t check: {[...new Set(rows.flatMap((row) => row.check?.uncheckedCalendars ?? []))].join(", ")}. These times may conflict with those calendars.</p> : null}
    {rows && rows.some((row) => row.check?.errors.length) ? <details><summary>Calendar check details</summary>{[...new Set(rows.flatMap((row) => row.check?.errors ?? []))].map((message) => <p key={message}>{message}</p>)}</details> : null}
    {error ? <p role="alert">{error}</p> : null}
    <div className="meeting-scheduler-actions proposed-times-actions">
      {/* With one of the sender's own times chosen, taking it is the likelier answer than offering it back. */}
      {acceptable ? <button type="button" className="btn btn-sm btn-primary" disabled={checking} title="Add this time to your calendar, then draft a reply confirming it" onClick={() => void accept()}>{checkingAction === "accept" ? "Checking…" : "Accept & Add to Calendar"}</button> : null}
      {chooseable ? <button type="button" className="btn btn-sm" disabled={checking} title="Choose a time on this day, add it to your calendar, then draft a reply confirming it" onClick={() => void chooseTime()}>{checkingAction === "choose" ? "Checking…" : "Choose a Time & Add to Calendar"}</button> : null}
      <button type="button" className={`btn btn-sm${acceptable ? "" : " btn-primary"}`} disabled={!selected.size || checking} onClick={() => void reply()}>{checkingAction === "reply" ? "Checking…" : replyLabel}</button>
      <button type="button" className="btn btn-sm" disabled={checking || !calendarConnected} onClick={() => setAttempt((value) => value + 1)}>Check Again</button>
      <button type="button" className="btn btn-sm" disabled={checking} onClick={onFindOtherTimes}>Find Other Times</button>
    </div>
  </section>;
}

import { earliestMeetingSuggestion } from "../scheduling";
import { isHolidayCalendar } from "../calendarAvailability";
import { nonConsumerEmailDomain } from "../eventMatching";
import { previewScheduleChoices } from "../scheduleTimes";
import type {
  Account,
  AvailabilityResult,
  CalendarAccount,
  CalendarOption,
  ContactProfile,
  CreatedScheduleEvent,
  FindAvailabilityRequest,
  GoogleOAuthClientSummary,
  Message,
  MicrosoftOAuthClientSummary,
  ProposedTimeCheck,
  ScheduleEvent,
} from "../domain";
import { demoActiveHolds, demoReleaseHolds } from "./demoCorrespondence";
import { DEMO_ACCOUNT_ID } from "./demoDataset";
import type { MailClient } from "./clientTypes";

type Sources = {
  accounts(): Account[];
  calendarAccounts(): CalendarAccount[];
  setCalendarAccounts(accounts: CalendarAccount[]): void;
  calendarOptions(): CalendarOption[];
  setCalendarOptions(options: CalendarOption[]): void;
  scheduleEvents(): ScheduleEvent[];
  googleOAuthClients(): GoogleOAuthClientSummary[];
  microsoftOAuthClients(): MicrosoftOAuthClientSummary[];
  connectedEvents(): ScheduleEvent[];
  findMessage(messageId: string): Message | undefined;
  listContactProfiles(): Promise<ContactProfile[]>;
};

/** Calendars, events and scheduling for the browser demo. */
export function createDemoCalendar(sources: Sources): Pick<MailClient,
  | "listCalendarAccounts" | "addCalendarAccount" | "reconnectCalendarAccount"
  | "removeCalendarAccount" | "reorderCalendarAccounts" | "listCalendarOptions"
  | "setAvailabilityCalendarSelection" | "setCalendarSelection" | "listScheduleEvents"
  | "listEventsCreatedBetween" | "updateCalendarResponse" | "findCalendarInvitation"
  | "calendarSeriesRecurrence" | "searchEventLocations" | "createCalendarEvent" | "updateCalendarEvent"
  | "deleteCalendarEvent" | "listOfferedHolds" | "releaseOfferedHolds" | "findAvailability"
  | "meetingAvailability" | "checkProposedTimes" | "checkProposedTime"> {
  /** All-day events carry bare `YYYY-MM-DD` dates (end exclusive), as Google Calendar returns them. */
  function eventRange(event: ScheduleEvent): [number, number] {
    if (!event.allDay) return [Date.parse(event.start), Date.parse(event.end)];
    const localMidnight = (value: string) => {
      const [year = 0, month = 1, day = 1] = value.split("-").map(Number);
      return new Date(year, month - 1, day).getTime();
    };
    return [localMidnight(event.start), localMidnight(event.end)];
  }

  /** Timed events on connected calendars, as busy intervals; all-day events do not block time. */
  function demoBusyIntervals(driveTimeBufferMinutes = 0): [number, number][] {
    const connected = new Set(sources.calendarAccounts().filter((account) => account.status === "connected").map((account) => account.email));
    return sources.scheduleEvents()
      .filter((event) => connected.has(event.accountId) && sources.calendarOptions().some((option) =>
        option.accountId === event.accountId && (event.calendarId ? option.id === event.calendarId : option.primary)
        && (isHolidayCalendar(option.id) || (!event.allDay && (option.availabilitySelected ?? option.primary)))))
      .map((event) => {
        const [start, end] = eventRange(event);
        const buffer = !event.allDay && event.location?.trim() ? driveTimeBufferMinutes * 60_000 : 0;
        return [start - buffer, end + buffer];
      });
  }

  return {
    async listCalendarAccounts() {
      return structuredClone(sources.calendarAccounts());
    },
    async addCalendarAccount(oauthClientId, provider = "google") {
      if (provider === "microsoft") {
        const googleEmails = new Set(
          sources.calendarAccounts()
            .filter((account) => (account.provider ?? "google") === "google")
            .map((account) => account.email),
        );
        const microsoftMail = sources.accounts()
          .find((account) => account.imapAuthMethod === "microsoft_oauth" && !googleEmails.has(account.email));
        let email = microsoftMail?.email;
        if (!email) {
          email = "demo-outlook@outlook.com";
          for (let n = 2; googleEmails.has(email); n += 1) {
            email = `demo-outlook-${n}@outlook.com`;
          }
        }
        const client = oauthClientId
          ? sources.microsoftOAuthClients().find((item) => item.clientId === oauthClientId)
          : undefined;
        const account: CalendarAccount = {
          email,
          connectedAt: new Date().toISOString(),
          status: "connected",
          provider: "microsoft",
          oauthClientId: oauthClientId ?? null,
          oauthClientName: client?.displayName ?? null,
          oauthClientMissing: false,
        };
        sources.setCalendarAccounts([
          ...sources.calendarAccounts().filter((candidate) => candidate.email !== email),
          account,
        ]);
        sources.setCalendarOptions([
          ...sources.calendarOptions().filter((option) => option.accountId !== email),
          {
            id: `ms-cal-${email}`,
            accountId: email,
            name: "Calendar",
            primary: true,
            selected: true,
            writable: true,
          },
        ]);
        return structuredClone(account);
      }
      const email = sources.accounts()[0]?.email ?? DEMO_ACCOUNT_ID;
      const client = oauthClientId
        ? sources.googleOAuthClients().find((item) => item.clientId === oauthClientId)
        : undefined;
      const account: CalendarAccount = {
        email,
        connectedAt: new Date().toISOString(),
        status: "connected",
        provider: "google",
        oauthClientId: oauthClientId ?? null,
        oauthClientName: client?.displayName ?? null,
        oauthClientMissing: false,
      };
      sources.setCalendarAccounts([
        ...sources.calendarAccounts().filter((candidate) => candidate.email !== email),
        account,
      ]);
      sources.setCalendarOptions([
        ...sources.calendarOptions().filter((option) => option.accountId !== email),
        {
          id: email,
          accountId: email,
          name: "My calendar",
          primary: true,
          selected: true,
          writable: true,
        },
      ]);
      return structuredClone(account);
    },
    async reconnectCalendarAccount(email, options) {
      const account = sources.calendarAccounts().find((candidate) => candidate.email === email);
      if (!account) throw new Error("Calendar account not found");
      account.status = "connected";
      if (options?.useDefaultClient) {
        account.oauthClientId = null;
        account.oauthClientName = null;
        account.oauthClientMissing = false;
      } else if (options?.oauthClientId !== undefined) {
        account.oauthClientId = options.oauthClientId;
        account.oauthClientName =
          (account.provider === "microsoft"
            ? sources.microsoftOAuthClients().find((item) => item.clientId === options.oauthClientId)?.displayName
            : sources.googleOAuthClients().find((item) => item.clientId === options.oauthClientId)?.displayName) ?? null;
        account.oauthClientMissing = false;
      }
      return structuredClone(account);
    },
    async removeCalendarAccount(email) {
      sources.setCalendarAccounts(sources.calendarAccounts().filter((account) => account.email !== email));
      sources.setCalendarOptions(sources.calendarOptions().filter((calendar) => calendar.accountId !== email));
    },
    async reorderCalendarAccounts(emails) {
      sources.setCalendarAccounts(emails
        .map((email) => sources.calendarAccounts().find((candidate) => candidate.email === email))
        .filter((account): account is CalendarAccount => account !== undefined));
    },
    async listCalendarOptions() {
      return { calendars: structuredClone(sources.calendarOptions()), failures: [] };
    },
    async setAvailabilityCalendarSelection(accountId, calendarIds) {
      sources.setCalendarOptions(sources.calendarOptions().map((calendar) => calendar.accountId === accountId
        ? { ...calendar, availabilitySelected: isHolidayCalendar(calendar.id) || calendarIds.includes(calendar.id) } : calendar));
      return structuredClone(sources.calendarOptions().filter((calendar) => calendar.accountId === accountId));
    },
    async setCalendarSelection(accountId, calendarIds) {
      const selected = new Set(calendarIds);
      sources.setCalendarOptions(sources.calendarOptions().map((calendar) =>
        calendar.accountId === accountId
          ? { ...calendar, selected: selected.has(calendar.id) }
          : calendar
      ));
      return structuredClone(sources.calendarOptions().filter((calendar) => calendar.accountId === accountId));
    },
    async listScheduleEvents(timeMin, timeMax) {
      const connected = new Set(
        sources.calendarAccounts().filter((account) => account.status === "connected").map((account) => account.email),
      );
      return {
        events: structuredClone(sources.scheduleEvents()
          .filter((event) => connected.has(event.accountId))
          .filter((event) => {
            const [start, end] = eventRange(event);
            return end > Date.parse(timeMin) && start < Date.parse(timeMax);
          })
          .sort((a, b) => eventRange(a)[0] - eventRange(b)[0])),
        errors: [],
      };
    },
    async listEventsCreatedBetween(createdMin, createdMax) {
      // Demo events carry no creation time; pretend each meeting was set up two days before it starts. An event with guests and no RSVP is one the user organizes.
      const min = Date.parse(createdMin);
      const max = Date.parse(createdMax);
      const events: CreatedScheduleEvent[] = sources.connectedEvents()
        .filter((event) => !event.canRespond && (event.attendees?.length ?? 0) > 0 && !event.sourceTaskId && !event.sourcePlanKey && !event.eventType)
        .map((event) => ({ ...structuredClone(event), created: new Date(eventRange(event)[0] - 2 * 86_400_000).toISOString() }))
        .filter((event) => Date.parse(event.created) >= min && Date.parse(event.created) < max)
        .sort((a, b) => b.created.localeCompare(a.created));
      const known = new Map((await sources.listContactProfiles()).flatMap((profile) => profile.displayName ? profile.addresses.map((address) => [address.toLowerCase(), profile.displayName!] as const) : []));
      for (const event of events) {
        const names = Object.fromEntries((event.attendees ?? []).flatMap((address) => known.has(address) ? [[address, known.get(address)!]] : []));
        if (Object.keys(names).length) event.attendeeNames = names;
      }
      return { events, errors: [] };
    },
    async updateCalendarResponse(event, responseStatus) {
      const current = sources.scheduleEvents().find((item) => item.id === event.id && item.accountId === event.accountId);
      if (!current || !current.canRespond) throw new Error("This event has no RSVP for your calendar");
      current.responseStatus = responseStatus;
      return structuredClone(current);
    },
    async findCalendarInvitation(_uid) {
      return null;
    },
    async calendarSeriesRecurrence(accountId, calendarId, seriesId) {
      const known = sources.scheduleEvents().some((event) => event.accountId === accountId && event.calendarId === calendarId && event.seriesId === seriesId);
      return known ? ["RRULE:FREQ=MONTHLY;BYDAY=3MO"] : [];
    },
    async searchEventLocations(query) {
      // Mirrors the native ranking: letters and digits decide a match, most used first.
      const key = (text: string) => text.toLocaleLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
      const needle = key(query);
      if ([...query.trim()].length < 3 || !needle) return [];
      const places = new Map<string, { text: string; count: number }>();
      for (const event of sources.scheduleEvents()) {
        const location = event.location?.trim().replace(/\s+/g, " ");
        if (!location || !key(location).includes(needle)) continue;
        const place = places.get(key(location)) ?? { text: location, count: 0 };
        place.count += 1;
        places.set(key(location), place);
      }
      return [...places.values()].sort((left, right) => right.count - left.count || left.text.localeCompare(right.text))
        .slice(0, 8).map((place) => place.text);
    },
    async createCalendarEvent(request) {
      const calendar = sources.calendarOptions().find((option) => option.id === request.calendarId && option.accountId === request.accountId && option.writable);
      if (!calendar) throw new Error("Choose a calendar where you can create events");
      if (!sources.calendarAccounts().some((account) => account.email === request.accountId && account.status === "connected")) {
        throw new Error("Connect this calendar account in Settings first");
      }
      if (!request.title.trim() || Date.parse(request.end) <= Date.parse(request.start)) throw new Error("Enter a valid event title and time");
      const sourceSender = request.sourceSender?.trim().toLowerCase() || null;
      const created: ScheduleEvent = {
        id: `${calendar.id}:demo-${crypto.randomUUID()}`,
        accountId: request.accountId,
        calendarId: calendar.id,
        title: request.title.trim(),
        start: request.start,
        end: request.end,
        allDay: request.allDay ?? false,
        location: request.location?.trim() || null,
        description: request.description.trim() || null,
        attendees: request.attendees.map((email) => email.toLowerCase()),
        canEdit: true,
        sourceMessageId: request.sourceMessageId ?? null,
        sourceTaskId: request.sourceTaskId ?? null,
        sourcePlanKey: request.sourcePlanKey ?? null,
        sourceSender,
        sourceDomain: sourceSender ? nonConsumerEmailDomain(sourceSender) : null,
      };
      sources.scheduleEvents().push(created);
      // An event from a conversation books it, releasing its offered times.
      const message = request.sourceMessageId ? sources.findMessage(request.sourceMessageId) : null;
      if (message) {
        demoReleaseHolds({
          threadId: message.threadId,
          reason: "booked",
          event: created.allDay ? null : { title: created.title, start: created.start, end: created.end },
        });
      }
      return structuredClone(created);
    },
    async updateCalendarEvent(request) {
      const current = sources.scheduleEvents().find((item) => item.id === request.eventId && item.accountId === request.accountId);
      if (!current || !current.canEdit) throw new Error("Only events you organize can be changed");
      if (!request.title.trim() || request.end <= request.start) throw new Error("Enter a valid event title and time");
      const title = request.title.trim();
      const location = request.location.trim() || null;
      const description = request.description.trim() || null;
      const attendees = request.attendees.map((email) => email.toLowerCase());
      if (request.scope === "series" && current.seriesId) {
        // Every occurrence keeps its place: the same time shift, the edited fields.
        const startDelta = Date.parse(request.start) - Date.parse(current.start);
        const endDelta = Date.parse(request.end) - Date.parse(current.end);
        const shifted = (value: string, delta: number) => {
          const instant = new Date(Date.parse(value) + delta).toISOString();
          return /^\d{4}-\d{2}-\d{2}$/.test(value) ? instant.slice(0, 10) : instant;
        };
        for (const sibling of sources.scheduleEvents()) {
          if (sibling.seriesId !== current.seriesId || sibling.accountId !== current.accountId) continue;
          Object.assign(sibling, {
            title,
            start: shifted(sibling.start, startDelta),
            end: shifted(sibling.end, endDelta),
            location,
            description,
            attendees: [...attendees],
          });
        }
        return structuredClone(current);
      }
      Object.assign(current, {
        title,
        start: request.start,
        end: request.end,
        allDay: request.allDay,
        location,
        description,
        attendees,
      });
      return structuredClone(current);
    },
    async deleteCalendarEvent(event, scope = "instance") {
      const index = sources.scheduleEvents().findIndex((item) => item.id === event.id && item.accountId === event.accountId);
      const target = index === -1 ? undefined : sources.scheduleEvents()[index];
      if (!target?.canEdit) throw new Error("Only events you organize can be changed");
      const startsAtOrAfter = (candidate: ScheduleEvent, anchor: ScheduleEvent) => {
        if (candidate.allDay && anchor.allDay) return candidate.start >= anchor.start;
        const candidateTime = Date.parse(candidate.start);
        const anchorTime = Date.parse(anchor.start);
        if (Number.isFinite(candidateTime) && Number.isFinite(anchorTime)) return candidateTime >= anchorTime;
        return candidate.start >= anchor.start;
      };
      if (scope === "series" && event.seriesId) {
        for (let cursor = sources.scheduleEvents().length - 1; cursor >= 0; cursor -= 1) {
          const sibling = sources.scheduleEvents()[cursor];
          if (!sibling) continue;
          if (sibling.seriesId === event.seriesId && sibling.accountId === event.accountId) sources.scheduleEvents().splice(cursor, 1);
        }
        return;
      }
      if (scope === "following" && event.seriesId) {
        for (let cursor = sources.scheduleEvents().length - 1; cursor >= 0; cursor -= 1) {
          const sibling = sources.scheduleEvents()[cursor];
          if (!sibling) continue;
          if (
            sibling.seriesId === event.seriesId
            && sibling.accountId === event.accountId
            && (sibling.id === event.id || startsAtOrAfter(sibling, event))
          ) {
            sources.scheduleEvents().splice(cursor, 1);
          }
        }
        return;
      }
      sources.scheduleEvents().splice(index, 1);
    },
    async listOfferedHolds(threadId) {
      return demoActiveHolds().filter((hold) => hold.threadId === threadId);
    },
    async releaseOfferedHolds(request) {
      return demoReleaseHolds(request);
    },
    async findAvailability(request: FindAvailabilityRequest): Promise<AvailabilityResult> {
      const start = new Date(request.rangeStart);
      const end = new Date(request.rangeEnd);
      const total = sources.calendarOptions().filter((option) => !isHolidayCalendar(option.id) && (option.availabilitySelected ?? option.primary)).length;
      const candidates: AvailabilityResult["candidates"] = [];
      const perDay = new Map<string, number>();
      const busy = demoBusyIntervals(request.preferences.driveTimeBufferMinutes);
      // A day holding the daily meeting limit offers no times, as native does.
      const dayKeyFormat = new Intl.DateTimeFormat("sv-SE", { timeZone: request.preferences.timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
      const fullDays = new Set<string>();
      if (request.preferences.maxMeetingsPerDay > 0) {
        const connected = new Set(sources.calendarAccounts().filter((account) => account.status === "connected").map((account) => account.email));
        const counts = new Map<string, number>();
        for (const event of sources.scheduleEvents()) {
          if (event.allDay || !connected.has(event.accountId)) continue;
          const option = sources.calendarOptions().find((candidate) => candidate.accountId === event.accountId
            && (event.calendarId ? candidate.id === event.calendarId : candidate.primary));
          if (!option || isHolidayCalendar(option.id) || !(option.availabilitySelected ?? option.primary)) continue;
          const at = Date.parse(event.start);
          if (Number.isNaN(at)) continue;
          const key = dayKeyFormat.format(at);
          counts.set(key, (counts.get(key) ?? 0) + 1);
        }
        for (const [key, count] of counts) {
          if (count >= request.preferences.maxMeetingsPerDay) fullDays.add(key);
        }
      }
      const now = Date.now();
      const earliest = earliestMeetingSuggestion(request.preferences.minimumNoticeMinutes, now);
      // Times offered in other conversations stay candidates, marked as held.
      const holds = demoActiveHolds().filter((hold) => hold.threadId !== request.threadId);
      const status = total > 0 ? (request.coworkers?.emails.length ? "partiallyChecked" : "verified") : "unverified";
      const coverage = { checkedCalendarCount: total, totalCalendarCount: total + (request.coworkers?.emails.length ?? 0), uncheckedCalendars: request.coworkers?.emails ?? [], errors: [] };
      // Named days limit the search; excluded times block without padding.
      const onlyDays = request.dates?.length ? new Set(request.dates) : null;
      const excluded = (request.excludedTimes ?? []).map((time): [number, number] => [Date.parse(time.start), Date.parse(time.end)]);
      if (request.flexibleWindows) {
        const { timeZone, workingWindows, defaultDurationMinutes, driveTimeBufferMinutes } = request.preferences;
        const dayFormat = new Intl.DateTimeFormat("sv-SE", { timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
        const padding = Math.max(request.preferences.meetingBreakMinutes, request.inPerson ? driveTimeBufferMinutes : 0) * 60_000;
        const blocked: [number, number][] = [
          ...busy.map(([start, end]): [number, number] => [start - padding, end + padding]),
          ...holds.map((hold): [number, number] => [Date.parse(hold.start), Date.parse(hold.end)]),
          ...excluded,
        ].sort(([left], [right]) => left - right);
        const instant = (day: string, time: string) => {
          try { return previewScheduleChoices(`${day}T${time}`, timeZone)[0]?.scheduledAt; }
          catch { return undefined; } // A clock change can skip a boundary.
        };
        const byDay: (typeof candidates)[] = [];
        const first = Date.parse(`${dayFormat.format(start)}T00:00:00Z`);
        const last = Date.parse(`${dayFormat.format(end)}T00:00:00Z`);
        for (let day = first; day <= last; day += 86_400_000) {
          const date = new Date(day);
          const dayKey = date.toISOString().slice(0, 10);
          if ((onlyDays && !onlyDays.has(dayKey)) || fullDays.has(dayKey)) {
            byDay.push([]);
            continue;
          }
          const hours = workingWindows.filter((window) => window.weekday === date.getUTCDay())
            .sort((left, right) => left.start.localeCompare(right.start));
          const merged: { start: string; end: string }[] = [];
          for (const window of hours) {
            const previous = merged.at(-1);
            if (!previous || window.start > previous.end) merged.push({ ...window });
            else if (window.end > previous.end) previous.end = window.end;
          }
          const openings: typeof candidates = [];
          const add = (start: number, end: number) => {
            // Windows start on the quarter hour, as the native search does.
            const from = Math.ceil(start / 900_000) * 900_000;
            const to = Math.floor(end / 60_000) * 60_000;
            if (to - from >= defaultDurationMinutes * 60_000) openings.push({ start: new Date(from).toISOString(), end: new Date(to).toISOString(), status });
          };
          for (const window of merged) {
            const lower = instant(dayKey, window.start);
            const upper = instant(dayKey, window.end);
            if (lower === undefined || upper === undefined) continue;
            let cursor = Math.max(lower, start.getTime(), earliest);
            const limit = Math.min(upper, end.getTime());
            for (const [blockedStart, blockedEnd] of blocked) {
              if (blockedEnd <= cursor) continue;
              if (blockedStart >= limit) break;
              add(cursor, blockedStart);
              cursor = blockedEnd;
            }
            add(cursor, limit);
          }
          byDay.push(openings.slice(0, request.maxPerDay ?? 20));
        }
        for (let rank = 0; rank < Math.max(0, ...byDay.map((day) => day.length)); rank++) {
          candidates.push(...byDay.flatMap((day) => {
            const slot = day[rank];
            return slot ? [slot] : [];
          }));
        }
        return { ...coverage, candidates: candidates.slice(0, 20).sort((left, right) => left.start.localeCompare(right.start)) };
      }
      const dayInZone = new Intl.DateTimeFormat("sv-SE", { timeZone: request.preferences.timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
      for (let cursor = new Date(start); cursor < end && candidates.length < 20; cursor.setMinutes(cursor.getMinutes() + request.preferences.slotIncrementMinutes)) {
        if (onlyDays && !onlyDays.has(dayInZone.format(cursor))) continue;
        const weekday = cursor.getDay();
        const minutes = cursor.getHours() * 60 + cursor.getMinutes();
        const clock = (value: string) => {
          const [hour = 0, minute = 0] = value.split(":").map(Number);
          return hour * 60 + minute;
        };
        const fits = request.preferences.workingWindows.some((window) => window.weekday === weekday
          && minutes >= clock(window.start) && minutes + request.preferences.defaultDurationMinutes <= clock(window.end));
        if (!fits || cursor.getTime() <= now || cursor.getTime() < earliest) continue;
        const slotEnd = new Date(cursor.getTime() + request.preferences.defaultDurationMinutes * 60_000);
        if (fullDays.has(dayKeyFormat.format(cursor))) continue;
        const pad = Math.max(request.preferences.meetingBreakMinutes, request.inPerson ? request.preferences.driveTimeBufferMinutes : 0) * 60_000;
        if (busy.some(([busyStart, busyEnd]) => busyStart < slotEnd.getTime() + pad && busyEnd > cursor.getTime() - pad)) continue;
        if (excluded.some(([excludedStart, excludedEnd]) => excludedStart < slotEnd.getTime() && excludedEnd > cursor.getTime())) continue;
        const day = cursor.toDateString();
        if ((perDay.get(day) ?? 0) >= (request.maxPerDay ?? 20)) continue;
        // A per-day search never offers two times that overlap, as the native search does.
        if (request.maxPerDay && candidates.some((kept) => Date.parse(kept.start) < slotEnd.getTime() && Date.parse(kept.end) > cursor.getTime())) continue;
        perDay.set(day, (perDay.get(day) ?? 0) + 1);
        const heldBy = holds
          .filter((hold) => Date.parse(hold.start) < slotEnd.getTime() && Date.parse(hold.end) > cursor.getTime())
          .map((hold) => ({ threadId: hold.threadId ?? null, recipients: hold.recipients }));
        candidates.push({
          start: cursor.toISOString(),
          end: slotEnd.toISOString(),
          status,
          ...(heldBy.length ? { heldBy } : {}),
        });
      }
      return { ...coverage, candidates };
    },
    async meetingAvailability(request) {
      // Demo has no access to other people's calendars: don't invent coverage.
      const ownBusy = demoBusyIntervals(request.preferences.driveTimeBufferMinutes).map(([start, end]) => ({ start: new Date(start).toISOString(), end: new Date(end).toISOString() }));
      const result = await this.findAvailability({ ...request, maxPerDay: 3 });
      const guests = [...new Set(request.attendees.map((email) => email.toLowerCase()))]
        .filter((email) => email !== request.accountId.toLowerCase())
        .map((email) => ({ email, busy: [], checked: false }));
      return { own: { email: request.accountId, busy: ownBusy, checked: result.totalCalendarCount > 0 }, guests,
        candidates: result.candidates.map((candidate) => ({ ...candidate, status: guests.length ? "partiallyChecked" as const : candidate.status })) };
    },
    async checkProposedTimes(request) {
      return Promise.all(request.times.map(async (time) => {
        try {
          if (!time.localStart && time.localDate) {
            const preferences = request.preferences;
            const zone = preferences.timeZone;
            const parts = /^(\d{4})-(\d{2})-(\d{2})$/.exec(time.localDate);
            const weekday = parts ? new Date(Date.UTC(Number(parts[1]), Number(parts[2]) - 1, Number(parts[3]))).getUTCDay() : -1;
            if (!parts || new Date(Date.UTC(Number(parts[1]), Number(parts[2]) - 1, Number(parts[3]))).toISOString().slice(0, 10) !== time.localDate) {
              throw new Error("Date unclear; ask which day they mean");
            }
            const configured = [...new Set(preferences.workingWindows.map((window) => window.weekday))];
            if (!configured.length) throw new Error("Choose hours to check this date");
            const closest = configured
              .map((candidate) => [Math.min(Math.abs(weekday - candidate), 7 - Math.abs(weekday - candidate)), candidate] as const)
              .sort((left, right) => left[0] - right[0] || left[1] - right[1])[0];
            const chosen = configured.includes(weekday) ? weekday : closest?.[1] ?? weekday;
            const windows = preferences.workingWindows
              .filter((window) => window.weekday === chosen)
              .map((window) => [window.start, window.end] as const)
              .sort()
              .reduce<[string, string][]>((merged, window) => {
                const last = merged[merged.length - 1];
                if (last && window[0] <= last[1]) last[1] = window[1] > last[1] ? window[1] : last[1];
                else merged.push([...window]);
                return merged;
              }, []);
            const instant = (clock: string) => previewScheduleChoices(`${time.localDate}T${clock}`, zone)[0]?.scheduledAt;
            const spans = windows.flatMap(([start, end]) => {
              const spanStart = instant(start);
              const spanEnd = instant(end);
              return spanStart !== undefined && spanEnd !== undefined && spanEnd > spanStart ? [[spanStart, spanEnd]] as [number, number][] : [];
            });
            const firstSpan = spans[0];
            const lastSpan = spans.at(-1);
            if (!firstSpan || !lastSpan) throw new Error("Choose hours to check this date");
            const hoursStart = firstSpan[0];
            const hoursEnd = lastSpan[1];
            if (hoursEnd <= Date.now()) throw new Error("This date has passed");
            const duration = (time.durationMinutes ?? preferences.defaultDurationMinutes) * 60_000;
            const pad = request.inPerson ? preferences.driveTimeBufferMinutes * 60_000 : 0;
            const busy = demoBusyIntervals(preferences.driveTimeBufferMinutes);
            const blocked = busy.map(([start, end]) => [start - pad, end + pad] as [number, number]).sort((left, right) => left[0] - right[0]);
            const shareable = (start: number, end: number): [number, number] | null => {
              const step = 15 * 60_000;
              const floor = Math.floor(start / step) * step;
              const rounded = floor < start ? floor + step : floor;
              const trimmed = Math.floor(end / 60_000) * 60_000;
              return trimmed - rounded >= duration ? [rounded, trimmed] : null;
            };
            const openings: [number, number][] = [];
            for (const [windowStart, windowEnd] of spans) {
              let cursor = Math.max(windowStart, Date.now());
              for (const [blockedStart, blockedEnd] of blocked) {
                if (blockedEnd <= cursor) continue;
                if (blockedStart >= windowEnd) break;
                const opening = shareable(cursor, blockedStart);
                if (opening) openings.push(opening);
                cursor = blockedEnd;
              }
              const opening = shareable(cursor, windowEnd);
              if (opening) openings.push(opening);
            }
            const total = sources.calendarOptions().filter((option) => !isHolidayCalendar(option.id) && (option.availabilitySelected ?? option.primary)).length;
            const conflicts = busy
              .filter(([start, end]) => start < hoursEnd && end > hoursStart)
              .map(([start, end]) => ({ start: new Date(start).toISOString(), end: new Date(end).toISOString() }));
            return {
              start: null, end: null, issue: null, outsideWorkingHours: chosen !== weekday,
              day: {
                date: time.localDate, hoursStart: new Date(hoursStart).toISOString(), hoursEnd: new Date(hoursEnd).toISOString(),
                openings: openings.map(([start, end]) => ({ start: new Date(start).toISOString(), end: new Date(end).toISOString() })),
              },
              check: {
                status: openings.length ? (total > 0 ? "free" : "unverified") : "conflicting",
                conflicts, checkedCalendarCount: total, totalCalendarCount: total, uncheckedCalendars: [], errors: [],
              },
            };
          }
          if (!time.localStart) throw new Error(time.unclear === "date" ? "Date unclear; ask which day they mean" : time.unclear === "time" ? "Time unclear; ask what time they mean" : "Couldn’t tell the date or time; ask the sender in your reply");
          if (!time.durationMinutes) throw new Error("Meeting length needs clarification");
          const choices = previewScheduleChoices(time.localStart, time.timeZone ?? request.assumedTimeZone);
          if (choices.length !== 1) throw new Error("This clock time needs clarification because the clocks change");
          const choice = choices[0];
          if (!choice) throw new Error("This clock time needs clarification because the clocks change");
          const at = choice.scheduledAt;
          if (at <= Date.now()) throw new Error("This proposed time has passed");
          const start = new Date(at).toISOString();
          const end = new Date(at + time.durationMinutes * 60_000).toISOString();
          const clock = new Intl.DateTimeFormat("en-GB", { timeZone: request.preferences.timeZone, hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
          const weekday = (instant: number) => ["Sun","Mon","Tue","Wed","Thu","Fri","Sat"].indexOf(new Intl.DateTimeFormat("en-US", { timeZone: request.preferences.timeZone, weekday: "short" }).format(instant));
          let outsideWorkingHours = false;
          for (let instant = at; instant < Date.parse(end); instant += 60_000) {
            const minute = clock.format(instant);
            if (!request.preferences.workingWindows.some((window) => window.weekday === weekday(instant) && window.start <= minute && minute < window.end)) { outsideWorkingHours = true; break; }
          }
          return { start, end, outsideWorkingHours, issue: null, day: null, check: await this.checkProposedTime({ start, end, timeZone: request.preferences.timeZone, driveTimeBufferMinutes: request.preferences.driveTimeBufferMinutes }) };
        } catch (reason) {
          return { start: null, end: null, outsideWorkingHours: false, check: null, day: null, issue: reason instanceof Error ? reason.message : String(reason) };
        }
      }));
    },
    async checkProposedTime(request: { start: string; end: string; timeZone: string; driveTimeBufferMinutes?: number }): Promise<ProposedTimeCheck> {
      const total = sources.calendarOptions().filter((option) => !isHolidayCalendar(option.id) && (option.availabilitySelected ?? option.primary)).length;
      const start = Date.parse(request.start);
      const end = Date.parse(request.end);
      const conflicts = demoBusyIntervals(request.driveTimeBufferMinutes)
        .filter(([busyStart, busyEnd]) => busyStart < end && busyEnd > start)
        .map(([busyStart, busyEnd]) => ({ start: new Date(busyStart).toISOString(), end: new Date(busyEnd).toISOString() }));
      return {
        status: conflicts.length > 0 ? "conflicting" : total > 0 ? "free" : "unverified",
        conflicts,
        checkedCalendarCount: total,
        totalCalendarCount: total,
        uncheckedCalendars: [],
        errors: [],
      };
    },
  };
}

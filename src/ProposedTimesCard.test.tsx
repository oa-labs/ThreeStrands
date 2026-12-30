import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FindTimesCard } from "./FindTimesCard";
import { ProposedTimesCard } from "./ProposedTimesCard";
import { AvailabilitySection } from "./RecipientSections";
import { CALENDAR_AVAILABILITY_CHANGED } from "./calendarAvailability";
import { AvailabilityProfileChoiceContext } from "./AvailabilityProfileChoice";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { AvailabilityPreferences, AvailabilityProfiles, CheckedProposedTime, ProposedTime } from "./domain";
import { availabilityWithProfile, meetingAvailabilityProfileId } from "./settings";

const preferences: AvailabilityPreferences = { timeZone: "America/New_York", workingWindows: [1,2,3,4,5].map((weekday) => ({weekday, start:"09:00",end:"17:00"})), defaultDurationMinutes:30, slotIncrementMinutes:30, driveTimeBufferMinutes:15, minimumNoticeMinutes: 60, meetingBreakMinutes: 0, maxMeetingsPerDay: 0 };
const locals = ["2026-10-31T14:00","2026-10-31T19:00","2026-11-01T16:00","2026-11-01T19:00","2026-11-02T19:00","2026-11-03T19:00","2026-11-04T19:00"];
const times: ProposedTime[] = locals.map((localStart,index) => ({ sourceText: `${index+1}) ${localStart}`, localStart, durationMinutes:60, timeZone:null }));
function at<T>(items: readonly T[], index: number): T {
  const item = items[index];
  if (item === undefined) throw new Error(`expected item at index ${index}`);
  return item;
}
const row = (index: number, status = "free"): CheckedProposedTime => {
  const local = at(locals, index);
  return {
    start: `${local}:00${index < 2 ? "-04:00" : "-05:00"}`,
    end: `${local.slice(0,11)}${String(Number(local.slice(11,13))+1).padStart(2,"0")}:00:00${index < 2 ? "-04:00" : "-05:00"}`,
    issue:null, outsideWorkingHours:true,
    check:{status:status as "free", conflicts:[], checkedCalendarCount:status === "unverified" ? 0 : 1, totalCalendarCount:2, uncheckedCalendars:status === "partiallyChecked" ? ["Personal"] : [], errors:[]},
  };
};
const props = () => ({ times, preferences, calendarConnected:true, onReplyWithTimes:vi.fn(), onFindOtherTimes:vi.fn(), onOpenCalendarSettings:vi.fn() });
const dinnerDates = ["2027-01-09","2027-01-15","2027-01-16","2027-02-04","2027-02-05","2027-02-06","2027-02-18","2027-02-19","2027-02-20"];
const dinnerTimes: ProposedTime[] = ["Jan. 9","15","16","Feb. 4","5","6","18","19","20"].map((sourceText, index) => ({ sourceText, localStart:null, localDate:dinnerDates[index], durationMinutes:null, timeZone:null }));
const dayRow = (date: string, patch: Partial<CheckedProposedTime> = {}, openings?: { start: string; end: string }[]): CheckedProposedTime => ({
  start:null, end:null, issue:null, outsideWorkingHours:false,
  check:{status:"free", conflicts:[], checkedCalendarCount:1, totalCalendarCount:1, uncheckedCalendars:[], errors:[]},
  day:{ date, hoursStart:`${date}T17:00:00-05:00`, hoursEnd:`${date}T21:00:00-05:00`, openings: openings ?? [{ start:`${date}T17:00:00-05:00`, end:`${date}T21:00:00-05:00` }] },
  ...patch,
});
const dinnerDayRows = () => dinnerDates.map((date, index) => index === 1
  ? dayRow(date, {}, [{ start:`${date}T17:00:00-05:00`, end:`${date}T19:00:00-05:00` }, { start:`${date}T19:00:00-05:00`, end:`${date}T21:00:00-05:00` }])
  : dayRow(date));
function MealProvider({ associated = true, children }: { associated?: boolean; children: ReactNode }) {
  const [chosenId, setChosenId] = useState<string>();
  const profiles: AvailabilityProfiles = {
    defaultProfile: { id: "work", name: "Work" },
    otherProfiles: [{ id: "dinner", name: "Dinner", workingWindows: [{ weekday: 6, start: "17:00", end: "21:00" }], defaultDurationMinutes: 120 }],
    accountDefaults: {},
    meetingTypeProfiles: associated ? { dinner: "dinner" } : {},
  };
  return <AvailabilityProfileChoiceContext.Provider value={{
    profiles: [profiles.defaultProfile, ...profiles.otherProfiles],
    selectedId: chosenId ?? "work", scope: "conversation", onSelect: setChosenId,
    manual: Boolean(chosenId), onReset: () => setChosenId(undefined),
    forMeetingType: (type) => {
      const id = meetingAvailabilityProfileId(profiles, null, chosenId, type);
      return { selectedId: id, preferences: availabilityWithProfile(preferences, profiles, id ?? "work") };
    },
  }}>{children}</AvailabilityProfileChoiceContext.Provider>;
}
beforeEach(() => {
  clearScheduleCache();
  vi.useFakeTimers({toFake:["Date"]});
  vi.setSystemTime(new Date("2026-10-28T12:00:00Z"));
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe("proposed times", () => {
  it("renders one number per pending option as a checkbox that waits for the calendar check", () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockReturnValue(new Promise(() => {}));
    const sourceTexts = ["1) Saturday, Oct. 31st. - 2 PM", "(2) Saturday, Oct. 31st. - 7 PM", "3. Sunday, Nov. 1st - 4 PM", "Sunday, Nov. 1st - 7 PM", "10.31 at 7 PM"];
    const {container} = render(<ProposedTimesCard {...props()} times={sourceTexts.map((sourceText) => ({sourceText,localStart:null,durationMinutes:60,timeZone:null}))} />);
    const titles = [...container.querySelectorAll(".proposed-time-title")].map((title) => title.textContent);
    expect(titles).toEqual(["1. Saturday, Oct. 31st. - 2 PM", "2. Saturday, Oct. 31st. - 7 PM", "3. Sunday, Nov. 1st - 4 PM", "4. Sunday, Nov. 1st - 7 PM", "5. 10.31 at 7 PM"]);
    expect(screen.getByRole("status")).toHaveClass("context-status");
    const candidates = screen.getAllByRole("checkbox", {name:/^Include \d+\./});
    expect(candidates).toHaveLength(5);
    for (const candidate of candidates) {
      expect(candidate).toBeDisabled();
      expect(candidate).not.toBeChecked();
      expect(candidate).toHaveAccessibleDescription("Not checked");
    }
  });

  it("checks the offered times again against another profile's usual hours", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const onSelect = vi.fn();
    const choice = (selectedId: string) => ({ profiles:[{id:"work",name:"Work"},{id:"church",name:"Church"}], selectedId, scope:"conversation" as const, onSelect });
    const evenings = { ...preferences, workingWindows:[{weekday:6,start:"18:00",end:"22:00"}] };
    const view = render(<AvailabilityProfileChoiceContext.Provider value={choice("work")}><ProposedTimesCard {...props()} /></AvailabilityProfileChoiceContext.Provider>);
    await waitFor(() => expect(check).toHaveBeenCalledOnce());
    const profile = await screen.findByRole("combobox",{name:"Hours"});
    expect(profile).toHaveAccessibleDescription();
    fireEvent.change(profile,{target:{value:"church"}});
    expect(onSelect).toHaveBeenCalledWith("church");

    view.rerender(<AvailabilityProfileChoiceContext.Provider value={choice("church")}><ProposedTimesCard {...props()} preferences={evenings} /></AvailabilityProfileChoiceContext.Provider>);
    await waitFor(() => expect(check).toHaveBeenLastCalledWith(expect.objectContaining({ preferences: evenings })));
    expect(screen.getByRole("combobox",{name:"Hours"})).toHaveValue("church");
  });

  it("keeps an actionable warning for invalid offered-time metadata and reads the enabled Brief again", async () => {
    const retry = vi.fn().mockResolvedValue(undefined);
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const search = vi.spyOn(mailClient,"findAvailability");
    const current = { compact:true, offered:false, preferences, ai:false, draft:{sourceId:"m1",subject:"CRT",body:""},onInsertTimes:vi.fn(),onOpenCalendarSettings:vi.fn() };
    const view = render(<AvailabilitySection {...current} offeredTimesError="Proposed times could not be verified." onRetryOfferedTimes={retry} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Proposed times could not be verified.");
    fireEvent.click(screen.getByRole("button",{name:"Find Times"}));
    await waitFor(() => expect(retry).toHaveBeenCalledOnce());
    expect(check).not.toHaveBeenCalled();
    expect(search).not.toHaveBeenCalled();
    view.rerender(<AvailabilitySection {...current} offeredTimes={{sourceMessageId:"m1",times}} />);
    await screen.findAllByText("Free · Outside your usual hours");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    // A subsequent Brief can invalidate its optional offer; never leave its old card active.
    view.rerender(<AvailabilitySection {...current} offeredTimesError="Proposed times could not be verified." onRetryOfferedTimes={retry} />);
    await waitFor(() => expect(screen.queryByRole("region",{name:"Proposed times"})).not.toBeInTheDocument());
    expect(screen.getByRole("alert")).toBeInTheDocument();
    view.rerender(<AvailabilitySection {...current} offeredTimesError="Proposed times could not be verified." />);
    expect(screen.getByRole("button",{name:"Find Times"})).toBeDisabled();
    expect(search).not.toHaveBeenCalled();
  });

  it("keeps retry failures visible without replacing an unreadable offered list with general free times", async () => {
    const { saveAiProvider } = await import("./aiSettings"); saveAiProvider("openai");
    const search = vi.spyOn(mailClient,"findAvailability");
    vi.spyOn(mailClient,"findTimes").mockRejectedValue(new Error("Unverifiable offered times"));
    render(<AvailabilitySection compact offered={false} preferences={preferences} ai draft={{sourceId:"m1",subject:"CRT",body:""}} offeredTimesError="Could not verify proposed times." onInsertTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
    fireEvent.click(screen.getByRole("button",{name:"Find Times"}));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("No proposed times were checked."));
    expect(search).not.toHaveBeenCalled();
    expect(screen.getByRole("button",{name:"Find Times"})).toBeEnabled();
    saveAiProvider("none");
  });

  it("keeps unresolved sender text inert and visible", async () => {
    const sourceText = '<img src="https://sender.example/track" onerror="alert(1)"> Saturday, time unclear';
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue([{start:null,end:null,issue:"Couldn’t tell the date or time; ask the sender in your reply",check:null,outsideWorkingHours:false}]);
    const {container} = render(<ProposedTimesCard {...props()} times={[{sourceText,localStart:null,durationMinutes:60,timeZone:null}]} />);
    await screen.findByText("Couldn’t tell the date or time; ask the sender in your reply");
    // h67.2: unresolved rows show the email's words without an invented number.
    expect(screen.getByText(sourceText)).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
  });

  it("checks all seven exact hours, keeps conflicts and unusual hours visible, and drafts only selected free times", async () => {
    const rows = times.map((_,index) => row(index,index === 0 ? "conflicting" : "free"));
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(rows);
    const current = props();
    render(<ProposedTimesCard {...current} />);
    await screen.findAllByText("Free · Outside your usual hours");
    expect(check).toHaveBeenCalledWith({times, assumedTimeZone:"America/New_York", preferences});
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})).toHaveLength(7);
    expect(screen.getByText("Conflict · Outside your usual hours")).toBeInTheDocument();
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})[0]).toBeDisabled();
    for (const input of screen.getAllByRole("checkbox", {name:/^Include \d+\./})) expect(input).not.toBeChecked();
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 2));
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 6));
    fireEvent.click(screen.getByRole("button",{name:"Draft Reply With Selected Times"}));
    await waitFor(() => expect(current.onReplyWithTimes).toHaveBeenCalledWith([2,6].map((index) => { const item = at(rows, index); return {start:item.start,end:item.end,status:"verified"}; })));
    expect(check).toHaveBeenCalledTimes(2);
  });

  it("preserves uncertainty and partial coverage instead of calling those times free", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue([
      row(0,"partiallyChecked"), row(1,"unverified"),
      {...row(2),start:null,end:null,check:null,outsideWorkingHours:false,issue:"This proposed time has passed"},
    ]);
    render(<ProposedTimesCard {...props()} times={times.slice(0,3)} />);
    await screen.findByText(/Partially checked/);
    expect(screen.getByText(/Unable to check/)).toBeInTheDocument();
    expect(screen.getByText("This proposed time has passed")).toBeInTheDocument();
    expect(screen.getByText(/Couldn’t check: Personal/)).toBeInTheDocument();
    for (const input of screen.getAllByRole("checkbox", {name:/^Include \d+\./})) expect(input).toBeDisabled();
  });

  it("assumes the usual meeting length when the email doesn't say, and rechecks when it changes", async () => {
    const unstated = [{sourceText:"Monday at 2:00 or 3:00 pm",localStart:"2026-11-02T14:00",durationMinutes:null,timeZone:null},{sourceText:"Monday at 2:00 or 3:00 pm",localStart:"2026-11-02T15:00",durationMinutes:null,timeZone:null}];
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue([row(4),row(5)]);
    render(<ProposedTimesCard {...props()} times={unstated} />);
    await waitFor(() => expect(check).toHaveBeenCalledOnce());
    expect(check.mock.lastCall?.[0].times.map((time) => time.durationMinutes)).toEqual([30,30]);
    const length = screen.getByRole("combobox",{name:"Meeting length"});
    expect(length).toHaveValue("30");
    expect(length).toHaveAccessibleDescription();
    expect(await screen.findAllByText("Free · Outside your usual hours · Assumes 30 min")).toHaveLength(2);
    // The assumption makes the times selectable instead of blocking them.
    for (const option of screen.getAllByRole("checkbox", {name:/^Include \d+\./})) expect(option).toBeEnabled();
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 0));
    fireEvent.change(length,{target:{value:"60"}});
    await waitFor(() => expect(check).toHaveBeenCalledTimes(2));
    expect(check.mock.lastCall?.[0].times.map((time) => time.durationMinutes)).toEqual([60,60]);
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})[0]).not.toBeChecked();
  });

  it("keeps a stated meeting length and offers no length choice", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    render(<ProposedTimesCard {...props()} />);
    await screen.findAllByText("Free · Outside your usual hours");
    expect(screen.queryByRole("combobox",{name:"Meeting length"})).not.toBeInTheDocument();
    expect(screen.getByText("7 proposed times · 1 hr each")).toBeInTheDocument();
  });

  it("names timezones the way people say them and mentions the reader's zone only when it differs", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    render(<ProposedTimesCard {...props()} />);
    await screen.findAllByText("Free · Outside your usual hours");
    expect(screen.getByText(/^Times in Eastern Time/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Change sender’s timezone"}));
    const zone = screen.getByRole("combobox",{name:"Sender’s timezone"});
    expect(zone).toHaveValue("America/New_York");
    expect(within(zone).getByRole("option",{selected:true})).toHaveTextContent("Eastern Time (ET)");
    expect(within(zone).getByRole("group",{name:"Common"})).toBeInTheDocument();
    expect(within(zone).getByRole("option",{name:"Pacific Time (PT)"})).toHaveValue("America/Los_Angeles");
    expect(screen.queryByText(/Shown in your timezone/)).not.toBeInTheDocument();
    expect(screen.getByText("Check the times you want to offer.")).toBeInTheDocument();
    fireEvent.change(zone,{target:{value:"America/Los_Angeles"}});
    await waitFor(() => expect(check).toHaveBeenCalledTimes(2));
    expect(check.mock.lastCall?.[0].assumedTimeZone).toBe("America/Los_Angeles");
    expect(screen.getByText("Shown in your timezone, Eastern Time (ET).")).toBeInTheDocument();
  });

  it("asks for a choice only when one of the times can be offered", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue([row(0,"conflicting")]);
    render(<ProposedTimesCard {...props()} times={times.slice(0,1)} />);
    await screen.findByText("Conflict · Outside your usual hours");
    expect(screen.queryByText("Check the times you want to offer.")).not.toBeInTheDocument();
    expect(screen.getByRole("button",{name:"Draft Reply With Selected Times"})).toBeDisabled();
    // A single resolvable time opens its day, including when it conflicts.
    expect(await screen.findByText("This time")).toBeInTheDocument();
  });

  it("opens the day for one proposed time, keeps several collapsed, and flags a tight break", async () => {
    const first = row(0);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [{
        id: "standup", accountId: "you@example.com", title: "Standup", allDay: false,
        start: new Date(Date.parse(first.start!) - 30 * 60_000).toISOString(),
        end: first.start!,
      }],
      errors: [],
    });
    vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([first, row(1)]);
    render(<ProposedTimesCard {...props()} times={times.slice(0, 2)} />);
    await screen.findAllByText(/Outside your usual hours/);
    expect(screen.queryByText("This time")).not.toBeInTheDocument();
    expect(await screen.findByText("Tight")).toBeInTheDocument();
    const toggles = screen.getAllByRole("button", { name: /^\d+\./ });
    expect(toggles).toHaveLength(2);
    expect(toggles[0]).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(at(toggles, 0));
    expect(await screen.findByText("This time")).toBeInTheDocument();
    expect(screen.getByText("Standup")).toBeInTheDocument();
    expect(toggles[0]).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(at(toggles, 1));
    expect(toggles[0]).toHaveAttribute("aria-expanded", "false");
    expect(toggles[1]).toHaveAttribute("aria-expanded", "true");
  });

  it("calls the meeting a proposed time runs into a conflict in its day", async () => {
    const first = { ...row(0, "conflicting") };
    first.check = { ...first.check!, conflicts: [{ start: first.start!, end: first.end! }] };
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [{ id: "crit", accountId: "you@example.com", title: "Design crit", allDay: false, start: first.start!, end: first.end! }],
      errors: [],
    });
    vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([first]);
    render(<ProposedTimesCard {...props()} times={times.slice(0, 1)} />);
    expect(await screen.findByText("Conflicts with this time")).toBeInTheDocument();
    expect(screen.queryByText("Overlaps, but doesn’t block this time")).not.toBeInTheDocument();
  });

  it("does not offer a day preview for a time that could not be resolved", async () => {
    vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([{
      start: null, end: null, issue: "Couldn’t tell the date or time; ask the sender in your reply", check: null, outsideWorkingHours: false,
    }]);
    render(<ProposedTimesCard {...props()} times={[{ sourceText: "sometime soon", localStart: null, durationMinutes: 60, timeZone: null }]} />);
    await screen.findByText("Couldn’t tell the date or time; ask the sender in your reply");
    expect(screen.queryByRole("button", { name: /sometime soon/ })).not.toBeInTheDocument();
    expect(screen.queryByText("This time")).not.toBeInTheDocument();
  });

  it("rechecks on timezone, calendar preference, and calendar availability changes", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const current = props(); const view = render(<ProposedTimesCard {...current} />);
    await screen.findAllByText("Free · Outside your usual hours");
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 1));
    fireEvent.click(screen.getByRole("button",{name:"Change sender’s timezone"}));
    fireEvent.change(screen.getByRole("combobox",{name:"Sender’s timezone"}),{target:{value:"Europe/London"}});
    await waitFor(() => expect(check).toHaveBeenCalledTimes(2));
    expect(check.mock.lastCall?.[0].assumedTimeZone).toBe("Europe/London");
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})[1]).not.toBeChecked();
    view.rerender(<ProposedTimesCard {...current} preferences={{...preferences, driveTimeBufferMinutes:30}} />);
    await waitFor(() => expect(check).toHaveBeenCalledTimes(3));
    act(() => { window.dispatchEvent(new Event(CALENDAR_AVAILABILITY_CHANGED)); });
    await waitFor(() => expect(check).toHaveBeenCalledTimes(4));
  });

  it("offers Accept & Add to Calendar for exactly one chosen time, rechecking it first", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const onAcceptTime = vi.fn();
    const current = props();
    render(<ProposedTimesCard {...current} onAcceptTime={onAcceptTime} />);
    await screen.findAllByText("Free · Outside your usual hours");
    expect(screen.queryByRole("button",{name:"Accept & Add to Calendar"})).not.toBeInTheDocument();
    const options = screen.getAllByRole("checkbox", {name:/^Include \d+\./});
    fireEvent.click(at(options, 2));
    const accept = screen.getByRole("button",{name:"Accept & Add to Calendar"});
    expect(accept).toHaveClass("btn-primary");
    expect(screen.getByRole("button",{name:"Draft Reply With Selected Times"})).not.toHaveClass("btn-primary");
    // Two times are an offer back, not an acceptance.
    fireEvent.click(at(options, 4));
    expect(screen.queryByRole("button",{name:"Accept & Add to Calendar"})).not.toBeInTheDocument();
    fireEvent.click(at(options, 4));
    fireEvent.click(screen.getByRole("button",{name:"Accept & Add to Calendar"}));
    await waitFor(() => expect(onAcceptTime).toHaveBeenCalledWith({start:row(2).start,end:row(2).end}));
    expect(check).toHaveBeenCalledTimes(2);
    expect(current.onReplyWithTimes).not.toHaveBeenCalled();
  });

  it("does not accept a time that stopped being free, and never offers Accept while writing a draft", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const onAcceptTime = vi.fn();
    const view = render(<ProposedTimesCard {...props()} onAcceptTime={onAcceptTime} />);
    await screen.findAllByText("Free · Outside your usual hours");
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 1));
    check.mockResolvedValue(times.map((_,index) => row(index,index === 1 ? "conflicting" : "free")));
    fireEvent.click(screen.getByRole("button",{name:"Accept & Add to Calendar"}));
    await screen.findByRole("alert");
    expect(onAcceptTime).not.toHaveBeenCalled();
    view.rerender(<ProposedTimesCard {...props()} intoDraft onAcceptTime={onAcceptTime} />);
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 2));
    expect(screen.queryByRole("button",{name:"Accept & Add to Calendar"})).not.toBeInTheDocument();
    expect(screen.getByRole("button",{name:"Insert Selected Times"})).toHaveClass("btn-primary");
  });

  it("blocks a stale claim when a selected time gains a conflict or coverage is lost", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const current = props(); render(<ProposedTimesCard {...current} />);
    await screen.findAllByText("Free · Outside your usual hours");
    fireEvent.click(at(screen.getAllByRole("checkbox", {name:/^Include \d+\./}), 1));
    check.mockResolvedValue(times.map((_,index) => row(index,index === 1 ? "partiallyChecked" : "free")));
    fireEvent.click(screen.getByRole("button",{name:"Draft Reply With Selected Times"}));
    await screen.findByRole("alert");
    expect(current.onReplyWithTimes).not.toHaveBeenCalled();
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})[1]).not.toBeChecked();
  });

  it("shows retryable calendar failures without discarding the sender's list", async () => {
    const check = vi.spyOn(mailClient,"checkProposedTimes").mockRejectedValueOnce(new Error("Calendar offline")).mockResolvedValue(times.map((_,index) => row(index)));
    render(<ProposedTimesCard {...props()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Calendar offline");
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})).toHaveLength(7);
    fireEvent.click(screen.getByRole("button",{name:"Check Again"}));
    await screen.findAllByText("Free · Outside your usual hours");
    expect(check).toHaveBeenCalledTimes(2);
  });

  it("uses offered alternatives instead of range suggestions until Find Other Times is pressed", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const search = vi.spyOn(mailClient,"findAvailability").mockResolvedValue({candidates:[],checkedCalendarCount:1,totalCalendarCount:1,uncheckedCalendars:[],errors:[]});
    render(<FindTimesCard plan={{query:null,proposedTimes:times,durationMinutes:60,timeZoneAssumed:false,bounds:{weekdays:[0,6],dayStart:"19:00",dayEnd:"20:00"}}} preferences={preferences} calendarConnected ai={null} onAddToCalendar={vi.fn()} onConfirmTime={vi.fn()} onReplyWithTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
    await screen.findAllByText("Free · Outside your usual hours");
    expect(search).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button",{name:"Find Other Times"}));
    await waitFor(() => expect(search).toHaveBeenCalledOnce());
    expect(search).toHaveBeenCalledWith(expect.objectContaining({preferences:expect.objectContaining({workingWindows:preferences.workingWindows,defaultDurationMinutes:60})}));
    expect(screen.queryByRole("region",{name:"Proposed times"})).not.toBeInTheDocument();
  });

  it("opens offered times supplied by a Brief without another AI request, even without a meeting proposal", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const find = vi.spyOn(mailClient,"findTimes");
    const other = vi.spyOn(mailClient,"findAvailability").mockResolvedValue({candidates:[],checkedCalendarCount:1,totalCalendarCount:1,uncheckedCalendars:[],errors:[]});
    render(<AvailabilitySection compact offered={false} preferences={preferences} ai draft={{sourceId:"m1",subject:"CRT",body:""}} offeredTimes={{sourceMessageId:"m1",times}} onInsertTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
    expect(await screen.findByRole("region",{name:"Proposed times"})).toBeInTheDocument();
    expect(find).not.toHaveBeenCalled();
    expect(within(screen.getByRole("region",{name:"Proposed times"})).getAllByRole("checkbox", {name:/^Include \d+\./})).toHaveLength(7);
    fireEvent.click(screen.getByRole("button",{name:"Find Other Times"}));
    await waitFor(() => expect(other).toHaveBeenCalledWith(expect.objectContaining({preferences:expect.objectContaining({defaultDurationMinutes:60})})));
  });

  it("reads the remembered zone for whoever sent the offered times, but never for the user's own address", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const get = vi.spyOn(mailClient,"getContactTimeZone").mockResolvedValue("Europe/London");
    const view = render(<AvailabilitySection compact offered={false} preferences={preferences} ai draft={{sourceId:"m1",subject:"CRT",body:""}} offeredTimes={{sourceMessageId:"m1",times}} offeredSender={{email:"ana@example.com",name:"Ana"}} ownEmails={["me@example.com"]} onInsertTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
    await screen.findByRole("region",{name:"Proposed times"});
    await waitFor(() => expect(get).toHaveBeenCalledWith("ana@example.com"));
    view.unmount(); get.mockClear();
    render(<AvailabilitySection compact offered={false} preferences={preferences} ai draft={{sourceId:"m1",subject:"CRT",body:""}} offeredTimes={{sourceMessageId:"m1",times}} offeredSender={{email:"Me@example.com",name:null}} ownEmails={["me@example.com"]} onInsertTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
    await screen.findByRole("region",{name:"Proposed times"});
    expect(get).not.toHaveBeenCalled();
  });

  it("lets Find Times extract alternatives without reusing a broader meeting search", async () => {
    vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    vi.spyOn(mailClient,"findTimes").mockResolvedValue({rangeStart:"2026-10-31T00:00:00-04:00",rangeEnd:"2026-11-05T00:00:00-05:00",durationMinutes:60,weekdays:[],dayStart:null,dayEnd:null,reason:"Offered options",proposedTimes:times});
    // AI request configuration is independently tested in ComposeContext.
    const { saveAiProvider } = await import("./aiSettings"); saveAiProvider("openai");
    render(<AvailabilitySection compact preferences={preferences} ai draft={{sourceId:"m1",subject:"CRT",body:""}} onInsertTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
    fireEvent.click(screen.getByRole("button",{name:"Find Times"}));
    await screen.findByRole("region",{name:"Proposed times"});
    expect(screen.getAllByRole("checkbox", {name:/^Include \d+\./})).toHaveLength(7);
    saveAiProvider("none");
  });

  describe("offered dates", () => {
    it("shows nine Dinner dates grouped by month, ticks free days, and drafts every opening", async () => {
      const rows = dinnerDayRows();
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue(rows);
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
        events: [{ id: "standup", accountId: "you@example.com", title: "Standup", allDay: false, start: "2027-01-09T21:30:00-05:00", end: "2027-01-09T22:00:00-05:00" }],
        errors: [],
      });
      const onReplyWithTimes = vi.fn();
      const onAcceptTime = vi.fn();
      const { container } = render(<MealProvider>
        <FindTimesCard plan={{ query: null, proposedTimes: dinnerTimes, meetingType: "dinner", durationMinutes: 120, durationIsDefault: true, timeZoneAssumed: false }}
          preferences={preferences} calendarConnected ai={null} onAddToCalendar={vi.fn()} onConfirmTime={vi.fn()}
          onReplyWithTimes={onReplyWithTimes} onAcceptTime={onAcceptTime} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findAllByText(/Free 5:00/);
      expect(screen.getByText("9 proposed dates")).toBeInTheDocument();
      expect(screen.getByText("Check the dates you want to offer.")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Dates" })).toBeDisabled();
      // An action like Check Again, so it looks like one.
      expect(screen.getByRole("button", { name: "Find Other Times" })).toHaveClass("btn");
      // The email is open beside the card, so rows don't repeat it.
      expect(screen.queryByText("From the email")).not.toBeInTheDocument();
      expect(screen.queryByText(/Times in /)).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Change sender’s timezone" })).not.toBeInTheDocument();
      // FindTimesCard passes plan.meetingType: the dinner profile supplies hours and the 120-minute length, in person.
      expect(check).toHaveBeenCalledWith(expect.objectContaining({
        inPerson: true,
        preferences: expect.objectContaining({ defaultDurationMinutes: 120, workingWindows: [{ weekday: 6, start: "17:00", end: "21:00" }] }),
      }));
      expect(check.mock.lastCall?.[0].times.map((time) => time.durationMinutes)).toEqual(Array(9).fill(120));
      expect(screen.getByRole("combobox", { name: "Hours" })).toHaveValue("dinner");
      expect(screen.getByRole("combobox", { name: "Meeting length" })).toHaveValue("120");
      expect([...container.querySelectorAll(".proposed-time-title")].map((title) => title.textContent)).toEqual([
        "Sat, Jan 9", "Fri, Jan 15", "Sat, Jan 16", "Thu, Feb 4", "Fri, Feb 5", "Sat, Feb 6", "Thu, Feb 18", "Fri, Feb 19", "Sat, Feb 20",
      ]);
      const january = screen.getByRole("group", { name: "January 2027" });
      const february = screen.getByRole("group", { name: "February 2027" });
      expect(screen.getByRole("heading", { name: "January 2027" })).toBeInTheDocument();
      expect(within(january as HTMLElement).getAllByRole("listitem")).toHaveLength(3);
      expect(within(february as HTMLElement).getAllByRole("listitem")).toHaveLength(6);
      expect(screen.getByText(/Free 5:00\s*–\s*7:00 PM, 7:00\s*–\s*9:00 PM/)).toBeInTheDocument();
      expect(screen.queryByText("Tight")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      // A day row never offers Accept & Add to Calendar; one ticked day offers choosing a time instead.
      expect(screen.queryByRole("button", { name: "Accept & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Choose a Time & Add to Calendar" })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Fri, Jan 15" }));
      expect(screen.queryByRole("button", { name: "Choose a Time & Add to Calendar" })).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Draft Reply With Selected Dates" }));
      await waitFor(() => expect(onReplyWithTimes).toHaveBeenCalledWith([
        { start: "2027-01-09T17:00:00-05:00", end: "2027-01-09T21:00:00-05:00", status: "verified", day: { date: "2027-01-09", whole: true, meetingType: "dinner" } },
        { start: "2027-01-15T17:00:00-05:00", end: "2027-01-15T19:00:00-05:00", status: "verified", day: { date: "2027-01-15", whole: true, meetingType: "dinner" } },
        { start: "2027-01-15T19:00:00-05:00", end: "2027-01-15T21:00:00-05:00", status: "verified", day: { date: "2027-01-15", whole: true, meetingType: "dinner" } },
      ]));
      expect(onAcceptTime).not.toHaveBeenCalled();
      // The day preview opens on the day's first opening.
      fireEvent.click(screen.getByRole("button", { name: "Sat, Jan 9" }));
      expect(await screen.findByText("This time")).toBeInTheDocument();
    });

    it("asks for hours instead of checking dates when no dinner profile is associated, until one is chosen", async () => {
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue(dinnerDayRows());
      render(<MealProvider associated={false}>
        <ProposedTimesCard times={dinnerTimes} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      expect(await screen.findByRole("status")).toHaveTextContent("Choose hours for this dinner invitation, or associate a profile in Settings → Availability.");
      expect(check).not.toHaveBeenCalled();
      expect(screen.getByText("9 proposed dates")).toBeInTheDocument();
      expect(screen.getByText("Sat, Jan 9")).toBeInTheDocument();
      expect(screen.getByRole("combobox", { name: "Hours" })).toHaveValue("");
      expect(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" })).toBeDisabled();
      fireEvent.change(screen.getByRole("combobox", { name: "Hours" }), { target: { value: "dinner" } });
      await screen.findAllByText(/Free 5:00/);
      expect(check).toHaveBeenCalledWith(expect.objectContaining({ inPerson: true, preferences: expect.objectContaining({ defaultDurationMinutes: 120 }) }));
      expect(screen.queryByText(/Choose hours for this dinner invitation/)).not.toBeInTheDocument();
    });

    it("keeps checking exact times with the account's preferences when no dinner profile is associated", async () => {
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([row(4), row(5)]);
      render(<MealProvider associated={false}>
        <ProposedTimesCard times={times.slice(4, 6)} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findAllByText("Free · Outside your usual hours");
      expect(check).toHaveBeenCalledWith({ times: times.slice(4, 6), assumedTimeZone: "America/New_York", preferences, inPerson: true });
      // The hours in use are named, not an empty "Choose hours".
      expect(screen.getByRole("combobox", { name: "Hours" })).not.toHaveValue("");
      expect(screen.queryByText(/Choose hours for this dinner invitation/)).not.toBeInTheDocument();
    });

    it("follows a profile change's length until the user picks one on the card", async () => {
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([dayRow("2027-01-09")]);
      render(<MealProvider>
        <ProposedTimesCard times={dinnerTimes.slice(0, 1)} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findByText(/Free 5:00\s*–\s*9:00 PM/);
      expect(screen.getByRole("combobox", { name: "Meeting length" })).toHaveValue("120");
      fireEvent.change(screen.getByRole("combobox", { name: "Hours" }), { target: { value: "work" } });
      await waitFor(() => expect(check.mock.lastCall?.[0]?.times[0]?.durationMinutes).toBe(30));
      expect(screen.getByRole("combobox", { name: "Meeting length" })).toHaveValue("30");
      fireEvent.change(screen.getByRole("combobox", { name: "Meeting length" }), { target: { value: "60" } });
      await waitFor(() => expect(check.mock.lastCall?.[0]?.times[0]?.durationMinutes).toBe(60));
      fireEvent.change(screen.getByRole("combobox", { name: "Hours" }), { target: { value: "dinner" } });
      await waitFor(() => expect(check.mock.calls.length).toBeGreaterThan(3));
      expect(check.mock.lastCall?.[0]?.times[0]?.durationMinutes).toBe(60);
      expect(screen.getByRole("combobox", { name: "Meeting length" })).toHaveValue("60");
    });

    it("never calls a partially checked or unchecked day free, and names a conflicting day's missing opening", async () => {
      const dates = ["2027-01-09", "2027-01-15", "2027-01-16", "2027-02-04"];
      const offered: ProposedTime[] = dates.map((localDate, index) => ({
        sourceText: index === 0 ? "1) Jan. 9" : localDate, localStart: null, localDate, durationMinutes: 120, timeZone: null,
      }));
      const rows: CheckedProposedTime[] = [
        dayRow(at(dates, 0)),
        dayRow(at(dates, 1), { check: { status: "conflicting", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] } }, []),
        dayRow(at(dates, 2), { check: { status: "partiallyChecked", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 2, uncheckedCalendars: ["Personal"], errors: [] } }),
        dayRow(at(dates, 3), { check: { status: "unverified", conflicts: [], checkedCalendarCount: 0, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] } }),
      ];
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue(rows);
      const { container } = render(<ProposedTimesCard times={offered} preferences={preferences} calendarConnected
        onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
      await screen.findByText("No 2 hr opening");
      const titles = [...container.querySelectorAll(".proposed-time-title")].map((title) => title.textContent);
      expect(titles[0]).toBe("1. Sat, Jan 9");
      // Part of the day may be busy, so the open hours are named rather than a claim of no conflict.
      const partial = screen.getByText(/^Partially checked — 5:00\s*–\s*9:00\sPM is open on checked calendars$/);
      expect(partial).not.toHaveTextContent(/Free/);
      expect(screen.getByText("Unable to check — no calendar could be checked")).not.toHaveTextContent(/Free/);
      for (const title of ["Fri, Jan 15", "Sat, Jan 16", "Thu, Feb 4"]) {
        expect(screen.getByRole("checkbox", { name: `Include ${title}` })).toBeDisabled();
      }
      expect(screen.getByRole("checkbox", { name: "Include 1. Sat, Jan 9" })).toBeEnabled();
    });

    it("opens the hours in the day preview when a single offered day has no opening", async () => {
      const offered: ProposedTime[] = [{ sourceText: "Jan. 9", localStart: null, localDate: "2027-01-09", durationMinutes: 120, timeZone: null }];
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([
        dayRow("2027-01-09", { check: { status: "conflicting", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] } }, []),
      ]);
      render(<ProposedTimesCard times={offered} preferences={preferences} calendarConnected
        onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
      expect(await screen.findByText("No 2 hr opening")).toBeInTheDocument();
      expect(await screen.findByText("This time")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Sat, Jan 9" })).toHaveAttribute("aria-expanded", "true");
    });

    it("does not group days in one month of the current year, and summarizes mixed dates and times", async () => {
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([dayRow("2026-11-02"), dayRow("2026-11-03")]);
      const november: ProposedTime[] = ["2026-11-02", "2026-11-03"].map((localDate) => ({ sourceText: localDate, localStart: null, localDate, durationMinutes: 120, timeZone: null }));
      const view = render(<ProposedTimesCard times={november} preferences={preferences} calendarConnected
        onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
      await screen.findAllByText(/Free 5:00/);
      expect(screen.getByText(/2 proposed dates/)).toBeInTheDocument();
      expect(screen.queryByRole("heading", { name: "November" })).not.toBeInTheDocument();
      expect(screen.getAllByRole("list")).toHaveLength(1);
      view.unmount();

      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([{ ...row(0), start: row(0).start, end: row(0).end }, dayRow("2027-01-09")]);
      render(<ProposedTimesCard times={[at(times, 0), at(dinnerTimes, 0)]} preferences={preferences} calendarConnected
        onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
      await screen.findByText(/Free 5:00\s*–\s*9:00 PM/);
      expect(screen.getByText("2 proposed dates and times")).toBeInTheDocument();
      expect(screen.getByText(/^Times in Eastern Time/)).toBeInTheDocument();
    });

    it("shows a repeated issue once and points those rows at it, without inventing numbers for bare fragments", async () => {
      const issue = "Date unclear; ask which day they mean";
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([
        { start: null, end: null, issue, check: null, outsideWorkingHours: false, day: null },
        { start: null, end: null, issue, check: null, outsideWorkingHours: false, day: null },
      ]);
      const { container } = render(<ProposedTimesCard times={[
        { sourceText: "5", localStart: null, localDate: null, unclear: "date", durationMinutes: null, timeZone: null },
        { sourceText: "6", localStart: null, localDate: null, unclear: "date", durationMinutes: null, timeZone: null },
      ]} preferences={preferences} calendarConnected onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
      await screen.findAllByText(issue);
      expect(screen.getAllByText(issue)).toHaveLength(1);
      expect([...container.querySelectorAll(".proposed-time-title")].map((title) => title.textContent)).toEqual(["5", "6"]);
      for (const name of ["Include 5", "Include 6"]) {
        expect(screen.getByRole("checkbox", { name })).toHaveAccessibleDescription(issue);
      }
    });

    it("treats changed openings on recheck as an availability change instead of drafting", async () => {
      const opened = dayRow("2027-01-09", {}, [
        { start: "2027-01-09T17:00:00-05:00", end: "2027-01-09T19:00:00-05:00" },
        { start: "2027-01-09T19:00:00-05:00", end: "2027-01-09T21:00:00-05:00" },
      ]);
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([opened]);
      const onReplyWithTimes = vi.fn();
      render(<ProposedTimesCard times={[{ sourceText: "Jan. 9", localStart: null, localDate: "2027-01-09", durationMinutes: 120, timeZone: null }]}
        preferences={preferences} calendarConnected onReplyWithTimes={onReplyWithTimes} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />);
      await screen.findByText(/Free 5:00\s*–\s*7:00 PM, 7:00\s*–\s*9:00 PM/);
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      check.mockResolvedValue([dayRow("2027-01-09")]);
      fireEvent.click(screen.getByRole("button", { name: "Draft Reply With Selected Dates" }));
      await screen.findByRole("alert");
      expect(screen.getByRole("alert")).toHaveTextContent("Availability changed");
      expect(onReplyWithTimes).not.toHaveBeenCalled();
      expect(await screen.findByText(/Free 5:00\s*–\s*9:00 PM/)).toBeInTheDocument();
    });

    it("labels the reply for dates and offers Choose a Time for exactly one ticked day", async () => {
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([
        dayRow("2027-01-09"), dayRow("2027-01-15"), dayRow("2027-01-16"),
      ]);
      render(<MealProvider>
        <ProposedTimesCard times={dinnerTimes.slice(0, 3)} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onAcceptTime={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findAllByText(/Free 5:00/);
      // Nothing ticked: the reply names the dates the email offers, and no choice is offered.
      expect(screen.queryByRole("button", { name: "Choose a Time & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Dates" })).toBeDisabled();
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      const choose = screen.getByRole("button", { name: "Choose a Time & Add to Calendar" });
      expect(choose).toHaveClass("btn-sm");
      expect(choose).not.toHaveClass("btn-primary");
      expect(screen.queryByRole("button", { name: "Accept & Add to Calendar" })).not.toBeInTheDocument();
      const reply = screen.getByRole("button", { name: "Draft Reply With Selected Dates" });
      expect(reply).toHaveClass("btn-primary");
      // Two ticked days are a reply, not a choice.
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Fri, Jan 15" }));
      expect(screen.queryByRole("button", { name: "Choose a Time & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Dates" })).toBeEnabled();
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Fri, Jan 15" }));
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Dates" })).toBeDisabled();
    });

    it("keeps the Times labels when a day is ticked together with an exact time", async () => {
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([row(0), dayRow("2027-01-09")]);
      render(<MealProvider>
        <ProposedTimesCard times={[at(times, 0), at(dinnerTimes, 0)]} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onAcceptTime={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findByText(/Free 5:00\s*–\s*9:00 PM/);
      const boxes = screen.getAllByRole("checkbox", { name: /^Include / });
      fireEvent.click(at(boxes, 0));
      expect(screen.getByRole("button", { name: "Accept & Add to Calendar" })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Times" })).toBeEnabled();
      fireEvent.click(at(boxes, 1));
      expect(screen.queryByRole("button", { name: "Accept & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Choose a Time & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Times" })).toBeEnabled();
    });

    it("hides Choose a Time while writing a draft or without an accept handler", async () => {
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([dayRow("2027-01-09")]);
      const view = render(<MealProvider>
        <ProposedTimesCard times={dinnerTimes.slice(0, 1)} preferences={preferences} meetingType="dinner" calendarConnected intoDraft
          onReplyWithTimes={vi.fn()} onAcceptTime={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findByText(/Free 5:00\s*–\s*9:00 PM/);
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      expect(screen.queryByRole("button", { name: "Choose a Time & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Insert Selected Dates" })).toBeEnabled();
      view.unmount();

      render(<MealProvider>
        <ProposedTimesCard times={dinnerTimes.slice(0, 1)} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findByText(/Free 5:00\s*–\s*9:00 PM/);
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      expect(screen.queryByRole("button", { name: "Choose a Time & Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With Selected Dates" })).toBeEnabled();
    });

    it("chooses a time from the first opening plus the meeting length, rechecking first", async () => {
      const opened = dayRow("2027-01-09", {}, [
        { start: "2027-01-09T17:00:00-05:00", end: "2027-01-09T19:00:00-05:00" },
        { start: "2027-01-09T19:00:00-05:00", end: "2027-01-09T21:00:00-05:00" },
      ]);
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([opened]);
      const onAcceptTime = vi.fn();
      const onReplyWithTimes = vi.fn();
      render(<MealProvider>
        <ProposedTimesCard times={dinnerTimes.slice(0, 1)} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={onReplyWithTimes} onAcceptTime={onAcceptTime} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findByText(/Free 5:00\s*–\s*7:00 PM, 7:00\s*–\s*9:00 PM/);
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      fireEvent.click(screen.getByRole("button", { name: "Choose a Time & Add to Calendar" }));
      await waitFor(() => expect(onAcceptTime).toHaveBeenCalledWith({
        start: "2027-01-09T17:00:00-05:00", end: "2027-01-10T00:00:00.000Z",
      }));
      expect(check).toHaveBeenCalledTimes(2);
      expect(onReplyWithTimes).not.toHaveBeenCalled();
    });

    it("does not choose a time when the day's openings change on recheck", async () => {
      const opened = dayRow("2027-01-09", {}, [
        { start: "2027-01-09T17:00:00-05:00", end: "2027-01-09T19:00:00-05:00" },
        { start: "2027-01-09T19:00:00-05:00", end: "2027-01-09T21:00:00-05:00" },
      ]);
      const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([opened]);
      const onAcceptTime = vi.fn();
      render(<MealProvider>
        <ProposedTimesCard times={dinnerTimes.slice(0, 1)} preferences={preferences} meetingType="dinner" calendarConnected
          onReplyWithTimes={vi.fn()} onAcceptTime={onAcceptTime} onFindOtherTimes={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </MealProvider>);
      await screen.findByText(/Free 5:00\s*–\s*7:00 PM, 7:00\s*–\s*9:00 PM/);
      fireEvent.click(screen.getByRole("checkbox", { name: "Include Sat, Jan 9" }));
      check.mockResolvedValue([dayRow("2027-01-09")]);
      fireEvent.click(screen.getByRole("button", { name: "Choose a Time & Add to Calendar" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("Availability changed");
      expect(onAcceptTime).not.toHaveBeenCalled();
    });
  });

  describe("the sender's timezone", () => {
    const sender = { email: "ana@example.com", name: "Ana" };
    const mockCheck = () => vi.spyOn(mailClient,"checkProposedTimes").mockResolvedValue(times.map((_,index) => row(index)));
    const mockContact = (zone: string | null) => {
      const get = vi.spyOn(mailClient,"getContactTimeZone").mockResolvedValue(zone);
      const set = vi.spyOn(mailClient,"setContactTimeZone").mockResolvedValue(undefined);
      return { get, set };
    };

    it("shows one line with the zone until Change reveals the picker and focuses it", async () => {
      mockCheck();
      render(<ProposedTimesCard {...props()} />);
      expect(screen.getByText(/^Times in Eastern Time/)).toBeInTheDocument();
      expect(screen.queryByRole("combobox",{name:"Sender’s timezone"})).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:"Change sender’s timezone"}));
      const picker = screen.getByRole("combobox",{name:"Sender’s timezone"});
      expect(picker).toHaveFocus();
      expect(picker).toHaveAccessibleDescription();
      expect(within(picker).getByRole("option",{name:"Pacific Time (PT)"})).toBeInTheDocument();
      await screen.findAllByText("Free · Outside your usual hours");
    });

    it("builds the zone list only once the picker opens", async () => {
      const calendarTime = await import("./calendarTime");
      const choices = vi.spyOn(calendarTime,"timeZoneChoices");
      mockCheck();
      render(<ProposedTimesCard {...props()} />);
      expect(choices).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole("button",{name:"Change sender’s timezone"}));
      expect(choices).toHaveBeenCalled();
    });

    it("collapses back to the line with the new zone after a choice, returning focus to Change", async () => {
      mockCheck();
      render(<ProposedTimesCard {...props()} />);
      fireEvent.click(screen.getByRole("button",{name:"Change sender’s timezone"}));
      fireEvent.change(screen.getByRole("combobox",{name:"Sender’s timezone"}),{target:{value:"America/Los_Angeles"}});
      expect(screen.queryByRole("combobox",{name:"Sender’s timezone"})).not.toBeInTheDocument();
      expect(screen.getByText(/^Times in Pacific Time/)).toBeInTheDocument();
      expect(screen.getByRole("button",{name:"Change sender’s timezone"})).toHaveFocus();
    });

    it("keeps the line out of the card when the email states every zone", async () => {
      mockCheck();
      render(<ProposedTimesCard {...props()} times={times.map((time) => ({...time,timeZone:"America/Chicago"}))} />);
      expect(screen.queryByRole("button",{name:"Change sender’s timezone"})).not.toBeInTheDocument();
    });

    it("remembers a chosen zone for the sender", async () => {
      mockCheck();
      const { set } = mockContact(null);
      render(<ProposedTimesCard {...props()} sender={sender} />);
      fireEvent.click(await screen.findByRole("button",{name:"Change sender’s timezone"}));
      fireEvent.change(screen.getByRole("combobox",{name:"Sender’s timezone"}),{target:{value:"Europe/London"}});
      expect(set).toHaveBeenCalledWith("ana@example.com","Ana","Europe/London");
    });

    it("assumes the zone remembered for the sender, checking times with it from the start", async () => {
      const check = mockCheck();
      mockContact("Europe/London");
      render(<ProposedTimesCard {...props()} sender={sender} />);
      await screen.findByText(/^Times in British Time|^Times in United Kingdom Time|^Times in Greenwich Mean Time/);
      await waitFor(() => expect(check).toHaveBeenCalled());
      expect(check.mock.calls.every(([request]) => request.assumedTimeZone === "Europe/London")).toBe(true);
      expect(screen.getByText("Shown in your timezone, Eastern Time (ET).")).toBeInTheDocument();
    });

    it("lets an explicit zone from the email win over the remembered one", async () => {
      const check = mockCheck();
      mockContact("Europe/London");
      const stated = times.map((time) => ({...time,timeZone:"America/Chicago"}));
      render(<ProposedTimesCard {...props()} times={stated} sender={sender} />);
      await waitFor(() => expect(check).toHaveBeenCalled());
      expect(screen.queryByRole("button",{name:"Change sender’s timezone"})).not.toBeInTheDocument();
      // The remembered zone only fills in for times that state none.
      expect(check.mock.lastCall?.[0].times).toEqual(stated);
    });

    it("forgets the remembered zone when the user's own zone is chosen again", async () => {
      mockCheck();
      const { set } = mockContact("Europe/London");
      render(<ProposedTimesCard {...props()} sender={sender} />);
      fireEvent.click(await screen.findByRole("button",{name:"Change sender’s timezone"}));
      fireEvent.change(screen.getByRole("combobox",{name:"Sender’s timezone"}),{target:{value:"America/New_York"}});
      expect(set).toHaveBeenCalledWith("ana@example.com","Ana",null);
      expect(screen.getByText(/^Times in Eastern Time/)).toBeInTheDocument();
    });

    it("keeps the chosen zone for this card and says so when remembering it fails", async () => {
      const check = mockCheck();
      mockContact(null);
      vi.spyOn(mailClient,"setContactTimeZone").mockRejectedValue(new Error("disk"));
      render(<ProposedTimesCard {...props()} sender={sender} />);
      fireEvent.click(await screen.findByRole("button",{name:"Change sender’s timezone"}));
      fireEvent.change(screen.getByRole("combobox",{name:"Sender’s timezone"}),{target:{value:"Europe/London"}});
      expect(await screen.findByText("Couldn’t remember this timezone for the sender.")).toBeInTheDocument();
      await waitFor(() => expect(check.mock.lastCall?.[0].assumedTimeZone).toBe("Europe/London"));
    });
  });
});

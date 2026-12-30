import { act, cleanup, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PlanningInbox, uniqueInboxEntries, interleaveInboxCategories, INBOX_FILTER_KEY, INBOX_PAGE_SIZE, type InboxEntry } from "./PlanningInbox";
import { ICON_SIZE } from "./iconSizes";
import { commandContext } from "./test/commandContext";
import { useShortcutHandler } from "./useShortcutHandler";

const bindTodayShortcuts = () => {
  const context = commandContext({ focusedPane: "today" });
  return renderHook(() => useShortcutHandler(context, (command) => { void command.run(context); }));
};

const entry = (id: string, category: InboxEntry["category"] = "tasks", identities = [id]): InboxEntry => ({ id, identities, category, title: id, source: null, row: { onActivate: vi.fn() }, schedule: vi.fn(), actions: [{ label: "Add to Today's Plan", onSelect: vi.fn() }] });
const defaults = { scope: undefined, status: () => null, loading: () => false, hasMore: () => false, onLoadMore: vi.fn(), drag: { startDrag: vi.fn(), clickSuppressed: () => false, draggingId: null as string | null, enabled: true } };
afterEach(() => { cleanup(); localStorage.clear(); vi.clearAllMocks(); });

describe("PlanningInbox", () => {
  it("uses the keep-in-touch empty state only after Contacts finishes loading successfully", () => {
    const view = render(<PlanningInbox {...defaults} entries={[]} loading={() => true} />);
    fireEvent.click(screen.getByRole("tab", { name: "Contacts" }));
    expect(screen.queryByText("You're up to date with all keep in touch contact goals")).not.toBeInTheDocument();
    view.rerender(<PlanningInbox {...defaults} entries={[]} />);
    const panel = within(screen.getByRole("tabpanel", { name: "Contacts" }));
    const title = panel.getByText("You're up to date with all keep in touch contact goals", { selector: "strong" });
    expect(title.closest(".today-inbox-card")).toHaveClass("today-inbox-card-caught-up");
    expect(panel.queryByRole("checkbox")).not.toBeInTheDocument();
    expect(panel.queryByRole("button")).not.toBeInTheDocument();
    expect(screen.queryByText("Nothing to schedule here.")).not.toBeInTheDocument();
    view.rerender(<PlanningInbox {...defaults} entries={[]} unavailable={() => true} />);
    expect(screen.queryByText("You're up to date with all keep in touch contact goals")).not.toBeInTheDocument();
  });

  it("holds only unscheduled work: finished items live in the Done card, not under the inbox", () => {
    render(<PlanningInbox {...defaults} entries={[entry("Active")]} />);
    expect(screen.getByLabelText("1 unscheduled item")).toHaveTextContent("1");
    const icon = screen.getByRole("heading", { name: /Planning Inbox/ }).querySelector("svg");
    expect(icon).toHaveClass("lucide-inbox");
    expect(icon).toHaveAttribute("aria-hidden", "true");
    expect(icon).toHaveAttribute("width", String(ICON_SIZE.md));
    for (const filter of ["All", "Tasks", "Emails", "Contacts"]) {
      fireEvent.click(screen.getByRole("tab", { name: filter }));
      expect(screen.queryByRole("region", { name: "Completed" })).not.toBeInTheDocument();
    }
  });

  it("moves focus to the selected filter when completing a task removes the last inbox row", () => {
    const active = entry("Task"); active.row.control = <input aria-label="Complete Task" type="checkbox" checked={false} onChange={vi.fn()} />;
    const view = render(<PlanningInbox {...defaults} entries={[active]} />);
    fireEvent.click(screen.getByRole("tab", { name: "Tasks" }));
    const complete = screen.getByRole("checkbox", { name: "Complete Task" }); complete.focus(); fireEvent.click(complete);
    view.rerender(<PlanningInbox {...defaults} entries={[]} />);
    expect(screen.getByRole("tab", { name: "Tasks" })).toHaveFocus();
  });

  it("keeps checkbox focus on the next row when completing a task leaves others behind", () => {
    const first = entry("First"); first.row.control = <input aria-label="Complete First" type="checkbox" checked={false} onChange={vi.fn()} />;
    const second = entry("Second"); second.row.control = <input aria-label="Complete Second" type="checkbox" checked={false} onChange={vi.fn()} />;
    const view = render(<PlanningInbox {...defaults} entries={[first, second]} />);
    const complete = screen.getByRole("checkbox", { name: "Complete First" }); complete.focus(); fireEvent.click(complete);
    view.rerender(<PlanningInbox {...defaults} entries={[second]} />);
    expect(document.activeElement).not.toBe(document.body);
  });

  it("shows All as the union of the three categories, with a count for the selected filter", () => {
    render(<PlanningInbox {...defaults} entries={[entry("Task"), entry("Email", "emails"), entry("Contact", "contacts")]} />);
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["All", "Tasks", "Emails", "From Meetings", "Contacts", "Commitments"]);
    expect(screen.getAllByRole("article")).toHaveLength(3);
    expect(screen.getByLabelText("3 unscheduled items")).toHaveTextContent("3");
    for (const [filter, title] of [["Tasks", "Task"], ["Emails", "Email"], ["Contacts", "Contact"]] as const) {
      fireEvent.click(screen.getByRole("tab", { name: filter }));
      expect(screen.getAllByRole("article")).toHaveLength(1);
      expect(screen.getByRole("tabpanel")).toHaveAccessibleName(filter);
      expect(within(screen.getByRole("tabpanel")).getByText(title)).toBeInTheDocument();
      expect(screen.getByLabelText("1 unscheduled item")).toHaveTextContent("1");
    }
    expect(screen.queryByText(/^Meanwhile/)).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });

  it("shows AI-origin note tasks only under From Meetings, after Tasks", () => {
    const onFilterChange = vi.fn();
    const meeting = { ...entry("Send the deck"), origin: "ai" };
    // An entry with no origin is how a planned item arrives; it stays on All and Tasks.
    render(<PlanningInbox {...defaults} entries={[entry("My note task"), meeting, entry("Planned meeting task")]} onFilterChange={onFilterChange} />);
    const panel = () => within(screen.getByRole("tabpanel"));
    expect(panel().getByText("My note task")).toBeInTheDocument();
    expect(panel().getByText("Planned meeting task")).toBeInTheDocument();
    expect(panel().queryByText("Send the deck")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "Tasks" }));
    expect(panel().getByText("My note task")).toBeInTheDocument();
    expect(panel().queryByText("Send the deck")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "From Meetings" }));
    expect(onFilterChange).toHaveBeenCalledWith("meetings");
    expect(panel().getByText("Send the deck")).toBeInTheDocument();
    expect(panel().queryByText("My note task")).not.toBeInTheDocument();
    expect(panel().queryByText("Planned meeting task")).not.toBeInTheDocument();
    expect(screen.getByLabelText("1 unscheduled item")).toHaveTextContent("1");
  });

  it("reads a stored From Meetings filter and keeps old stored values working", () => {
    localStorage.setItem(INBOX_FILTER_KEY, "meetings");
    const view = render(<PlanningInbox {...defaults} entries={[{ ...entry("Send the deck"), origin: "ai" }]} />);
    expect(screen.getByRole("tab", { name: "From Meetings" })).toHaveAttribute("aria-selected", "true");
    expect(within(screen.getByRole("tabpanel")).getByText("Send the deck")).toBeInTheDocument();
    view.unmount();
    localStorage.setItem(INBOX_FILTER_KEY, "tasks");
    render(<PlanningInbox {...defaults} entries={[]} />);
    expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true");
  });

  it("views commitments in the existing inbox and keeps speculative replies out of All", () => {
    const onFilterChange = vi.fn();
    render(<PlanningInbox {...defaults} entries={[entry("Track order")]} commitments={[entry("Reply about the order", "emails")]} onFilterChange={onFilterChange} />);
    expect(screen.queryByText("Reply about the order")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "Commitments" }));
    expect(within(screen.getByRole("tabpanel", { name: "Commitments" })).getByText("Reply about the order")).toBeInTheDocument();
    expect(screen.getByLabelText("1 commitment")).toBeInTheDocument();
    expect(onFilterChange).toHaveBeenCalledWith("commitments");
  });

  it("deduplicates planned tasks, starred task sources, and contacts by durable identity", () => {
    const planned = entry("Planned", "tasks", ["plan:task-a", "task:a"]);
    expect(uniqueInboxEntries([planned, entry("Task source", "tasks", ["task:a"]), entry("Starred source", "tasks", ["email:t", "task:a"]), entry("Same email", "emails", ["email:t"]), entry("Contact", "contacts", ["contact:pat"]), entry("Contact source", "contacts", ["contact:pat"])])).toEqual([planned, expect.objectContaining({ title: "Contact" })]);
  });

  it("mixes the categories without changing task priority order", () => {
    const entries = [entry("First task"), entry("Second task"), entry("Third task"), entry("Email", "emails"), entry("Contact", "contacts")];
    expect(interleaveInboxCategories(entries).map((entry) => entry.title)).toEqual(["First task", "Email", "Contact", "Second task", "Third task"]);
    expect(interleaveInboxCategories([])).toEqual([]);
  });

  it("keeps scheduling and secondary actions accessible with native button activation", async () => {
    const item = entry("Review contract"); render(<PlanningInbox {...defaults} entries={[item]} />);
    const schedule = screen.getByRole("button", { name: "Schedule: Review contract" });
    expect(fireEvent.keyDown(schedule, { key: "Enter" })).toBe(true);
    expect(fireEvent.keyDown(schedule, { key: " " })).toBe(true);
    await act(async () => fireEvent.click(schedule)); expect(item.schedule).toHaveBeenCalledOnce();
    const menu = screen.getByRole("button", { name: "Actions for Review contract" });
    menu.focus(); fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(screen.getByRole("menuitem", { name: "Add to Today's Plan" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(menu).toHaveFocus();
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("prevents duplicate scheduling and moves focus to the next card when the booked card leaves", async () => {
    let finish!: () => void;
    const first = entry("First"); first.schedule = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
    const second = entry("Second");
    const view = render(<PlanningInbox {...defaults} entries={[first, second]} />);
    const button = screen.getByRole("button", { name: "Schedule: First" }); button.focus();
    fireEvent.click(button); fireEvent.click(button);
    expect(first.schedule).toHaveBeenCalledOnce(); expect(button).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Actions for First" }));
    expect(screen.getByRole("menuitem", { name: "Add to Today's Plan" })).toBeDisabled();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    button.focus();
    await act(async () => finish());
    view.rerender(<PlanningInbox {...defaults} entries={[second]} />);
    expect(screen.getByRole("button", { name: "Second" })).toHaveFocus();
  });

  it("shows a failed scheduling action without removing the card or keeping its button disabled", async () => {
    const item = entry("Keep"); item.schedule = vi.fn(async () => { throw new Error("Booking failed"); });
    render(<PlanningInbox {...defaults} entries={[item]} />);
    fireEvent.click(screen.getByRole("button", { name: "Schedule: Keep" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Booking failed");
    expect(screen.getByRole("button", { name: "Schedule: Keep" })).toBeEnabled();
    expect(screen.getByRole("article")).toBeInTheDocument();
  });

  it("supports arrows, Home, End, wrapping, and a remembered choice without focusing a control on mount", () => {
    const before = document.createElement("button"); document.body.append(before); before.focus();
    render(<PlanningInbox {...defaults} entries={[]} />);
    expect(before).toHaveFocus();
    const all = screen.getByRole("tab", { name: "All" }); all.focus();
    fireEvent.keyDown(all, { key: "ArrowLeft" }); expect(screen.getByRole("tab", { name: "Commitments" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "Home" }); expect(all).toHaveFocus();
    fireEvent.keyDown(all, { key: "ArrowRight" }); expect(screen.getByRole("tab", { name: "Tasks" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "End" }); expect(screen.getByRole("tab", { name: "Commitments" })).toHaveFocus();
    expect(localStorage.getItem(INBOX_FILTER_KEY)).toBe("commitments");
    before.remove();
  });

  it("migrates prior Notes and Goals filters to Tasks without writing application data", () => {
    for (const previous of ["notes", "goals"]) {
      localStorage.clear(); localStorage.setItem("threestrands.today.planSource", previous);
      render(<PlanningInbox {...defaults} entries={[]} />);
      expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true"); cleanup();
    }
  });

  it("pages one list without hiding a single remaining item or falsely claiming an exact count", () => {
    const entries = Array.from({ length: INBOX_PAGE_SIZE + 2 }, (_, i) => entry(`Task ${i}`));
    const view = render(<PlanningInbox {...defaults} entries={entries} />);
    expect(screen.getAllByRole("article")).toHaveLength(INBOX_PAGE_SIZE);
    fireEvent.click(screen.getByRole("button", { name: "Show More" }));
    expect(screen.getAllByRole("article")).toHaveLength(entries.length);
    expect(screen.queryByRole("button", { name: "Show More" })).not.toBeInTheDocument();
    view.rerender(<PlanningInbox {...defaults} entries={entries} hasMore={() => true} />);
    expect(screen.getByLabelText(`${entries.length} or more unscheduled items`)).toHaveTextContent(`${entries.length}+`);
    fireEvent.click(screen.getByRole("button", { name: "Show More" })); expect(defaults.onLoadMore).toHaveBeenCalledWith("all");
  });

  it("does not claim there is nothing to schedule when a page of settled suggestions has more pages", () => {
    render(<PlanningInbox {...defaults} entries={[]} hasMore={() => true} />);
    expect(screen.queryByText("Nothing to schedule here.")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Show More" })).toBeEnabled();
    expect(screen.getByLabelText("0 or more unscheduled items")).toHaveTextContent("0+");
  });

  it("preserves the filter and expanded list when fresh entries arrive", () => {
    const entries = Array.from({ length: INBOX_PAGE_SIZE + 2 }, (_, i) => entry(`Task ${i}`));
    const view = render(<PlanningInbox {...defaults} entries={entries} />);
    fireEvent.click(screen.getByRole("tab", { name: "Tasks" })); fireEvent.click(screen.getByRole("button", { name: "Show More" }));
    act(() => view.rerender(<PlanningInbox {...defaults} entries={[...entries, entry("Fresh")]} />));
    expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("Fresh")).toBeInTheDocument();
  });

  describe("adding a task inline", () => {
    const field = () => screen.getByRole("textbox", { name: "Add a task" });
    const type = (value: string) => fireEvent.change(field(), { target: { value } });

    it("is the last row, on All and Tasks only, and only when tasks can be created", () => {
      const view = render(<PlanningInbox {...defaults} entries={[entry("Task")]} onAddTask={vi.fn()} />);
      const after = (a: Node, b: Node) => Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
      expect(after(screen.getByText("Task"), field())).toBe(true);
      expect(screen.queryByRole("button", { name: "New Task" })).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("tab", { name: "Tasks" }));
      expect(field()).toBeInTheDocument();
      for (const filter of ["Emails", "Contacts"]) {
        fireEvent.click(screen.getByRole("tab", { name: filter }));
        expect(screen.queryByRole("textbox", { name: "Add a task" })).not.toBeInTheDocument();
      }
      view.rerender(<PlanningInbox {...defaults} entries={[]} />);
      fireEvent.click(screen.getByRole("tab", { name: "All" }));
      expect(screen.queryByRole("textbox", { name: "Add a task" })).not.toBeInTheDocument();
    });

    it("adds a trimmed title on Enter, clears the field, and keeps focus for the next task", async () => {
      const onAddTask = vi.fn().mockResolvedValue(undefined);
      render(<PlanningInbox {...defaults} entries={[]} onAddTask={onAddTask} />);
      field().focus();
      type("   ");
      fireEvent.keyDown(field(), { key: "Enter" });
      expect(onAddTask).not.toHaveBeenCalled();
      type("  Call Sam ");
      await act(async () => { fireEvent.keyDown(field(), { key: "Enter" }); });
      expect(onAddTask).toHaveBeenCalledExactlyOnceWith("Call Sam");
      expect(field()).toHaveValue("");
      expect(field()).toHaveFocus();
    });

    it("clears on Escape, and keeps the title with an alert when adding fails", async () => {
      const onAddTask = vi.fn().mockRejectedValue(new Error("Disk full"));
      render(<PlanningInbox {...defaults} entries={[]} onAddTask={onAddTask} />);
      type("Draft");
      await act(async () => { fireEvent.keyDown(field(), { key: "Enter" }); });
      expect(screen.getByRole("alert")).toHaveTextContent("Disk full");
      expect(field()).toHaveValue("Draft");
      fireEvent.keyDown(field(), { key: "Escape" });
      expect(field()).toHaveValue("");
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      expect(field()).not.toHaveFocus();
    });

    it.each(["", "Draft"])("releases focus on Escape with title %j without passing Escape to navigation", (title) => {
      const onAddTask = vi.fn();
      const navigate = vi.fn();
      render(<div onKeyDown={navigate}><PlanningInbox {...defaults} entries={[]} onAddTask={onAddTask} /></div>);
      type(title);
      field().focus();
      expect(field()).toHaveFocus();
      fireEvent.keyDown(field(), { key: "Escape" });
      expect(document.body).toHaveFocus();
      expect(field()).toHaveValue("");
      expect(onAddTask).not.toHaveBeenCalled();
      expect(navigate).not.toHaveBeenCalled();
    });
  });

  describe("keyboard navigation and actions", () => {
    it("cycles filter tabs with ArrowLeft/ArrowRight and [ / ] from read mode without stealing focus", () => {
      render(<PlanningInbox {...defaults} entries={[entry("Task"), entry("Email", "emails"), entry("Contact", "contacts")]} />);
      bindTodayShortcuts();
      expect(document.body).toHaveFocus();
      fireEvent.keyDown(document.body, { key: "ArrowRight" });
      expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true");
      expect(document.body).toHaveFocus();
      fireEvent.keyDown(document.body, { key: "]" });
      expect(screen.getByRole("tab", { name: "Emails" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(document.body, { key: "]" });
      expect(screen.getByRole("tab", { name: "From Meetings" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(document.body, { key: "[" });
      expect(screen.getByRole("tab", { name: "Emails" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(document.body, { key: "[" });
      expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(document.body, { key: "ArrowLeft" });
      expect(screen.getByRole("tab", { name: "All" })).toHaveAttribute("aria-selected", "true");
      // When focus is on a tab, bracket keys keep tab focus on the newly selected tab.
      const all = screen.getByRole("tab", { name: "All" });
      all.focus();
      fireEvent.keyDown(all, { key: "]" });
      expect(screen.getByRole("tab", { name: "Tasks" })).toHaveFocus();
    });

    it("navigates items with j/k and Up/Down, expands past the first page, clears on Escape, and advances when an item leaves", () => {
      const entries = Array.from({ length: INBOX_PAGE_SIZE + 2 }, (_, i) => entry(`Item ${i}`));
      const onSelectionChange = vi.fn();
      const view = render(<PlanningInbox {...defaults} entries={entries} onSelectionChange={onSelectionChange} />);
      bindTodayShortcuts();
      expect(screen.queryByRole("article", { current: true })).not.toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "j" });
      let articles = screen.getAllByRole("article");
      expect(articles[0]).toHaveAttribute("aria-current", "true");
      expect(articles[0]).toHaveFocus();
      expect(articles[0]).toHaveAttribute("data-mailbox-tab-shortcut");
      expect(onSelectionChange).toHaveBeenLastCalledWith(true);

      fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
      expect(screen.getAllByRole("article")[1]).toHaveAttribute("aria-current", "true");
      fireEvent.keyDown(document.activeElement!, { key: "k" });
      expect(screen.getAllByRole("article")[0]).toHaveAttribute("aria-current", "true");

      // Stepping past the initial page automatically reveals more loaded items.
      for (let step = 0; step < INBOX_PAGE_SIZE; step++) fireEvent.keyDown(document.activeElement!, { key: "j" });
      articles = screen.getAllByRole("article");
      expect(articles).toHaveLength(entries.length);
      expect(articles[INBOX_PAGE_SIZE]).toHaveAttribute("aria-current", "true");

      // Removing the selected item advances selection cleanly.
      view.rerender(<PlanningInbox {...defaults} entries={entries.filter((_, i) => i !== INBOX_PAGE_SIZE)} onSelectionChange={onSelectionChange} />);
      expect(screen.getAllByRole("article")[INBOX_PAGE_SIZE]).toHaveAttribute("aria-current", "true");

      // Escape clears selection and returns focus off the card.
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(screen.queryByRole("article", { current: true })).not.toBeInTheDocument();
      expect(onSelectionChange).toHaveBeenLastCalledWith(false);
    });

    it("runs Enter, o, e, s, a, and # on the selected item and preserves native button activation", async () => {
      const onComplete = vi.fn();
      const onOpenSource = vi.fn();
      const onAddToPlan = vi.fn();
      const onRemoveOrDismiss = vi.fn();
      const item: InboxEntry = {
        ...entry("Follow up"),
        openSource: onOpenSource,
        addToPlan: onAddToPlan,
        removeOrDismiss: onRemoveOrDismiss,
        row: {
          onActivate: vi.fn(),
          control: <input type="checkbox" aria-label="Mark Follow up Done" checked={false} onChange={onComplete} />,
        },
      };
      render(<PlanningInbox {...defaults} entries={[item]} />);
      bindTodayShortcuts();
      fireEvent.keyDown(document.body, { key: "j" });
      const card = screen.getByRole("article", { current: true });
      fireEvent.keyDown(card, { key: "Enter" });
      expect(item.row.onActivate).toHaveBeenCalledOnce();
      fireEvent.keyDown(card, { key: "o" });
      expect(onOpenSource).toHaveBeenCalledOnce();
      fireEvent.keyDown(card, { key: "e" });
      expect(onComplete).toHaveBeenCalledOnce();
      await act(async () => { fireEvent.keyDown(card, { key: "s" }); });
      expect(item.schedule).toHaveBeenCalledOnce();
      await act(async () => { fireEvent.keyDown(card, { key: "a" }); });
      expect(onAddToPlan).toHaveBeenCalledOnce();
      await act(async () => { fireEvent.keyDown(card, { key: "#" }); });
      expect(onRemoveOrDismiss).toHaveBeenCalledOnce();

      // Focusing the Schedule button keeps native Enter activation without firing row openSelected.
      const scheduleButton = screen.getByRole("button", { name: "Schedule: Follow up" });
      expect(scheduleButton).toHaveAttribute("aria-keyshortcuts", "s");
      scheduleButton.focus();
      expect(fireEvent.keyDown(scheduleButton, { key: "Enter" })).toBe(true);
      expect(item.row.onActivate).toHaveBeenCalledOnce();
    });

    it("focuses the inline quick-add input on d from any tab and marks it as an explicit modal shortcut scope", () => {
      render(<PlanningInbox {...defaults} entries={[entry("Task"), entry("Email", "emails")]} onAddTask={vi.fn()} />);
      bindTodayShortcuts();
      fireEvent.click(screen.getByRole("tab", { name: "Emails" }));
      expect(screen.queryByRole("textbox", { name: "Add a task" })).not.toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "d" });
      expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true");
      const input = screen.getByRole("textbox", { name: "Add a task" });
      expect(input).toHaveFocus();
      expect(input).toHaveAttribute("aria-keyshortcuts", "d");
      expect(input.closest("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
      // Letter and arrow shortcuts stay suspended while typing in the quick-add input.
      for (const key of ["j", "k", "e", "s", "ArrowRight", "]"]) expect(fireEvent.keyDown(input, { key })).toBe(true);
      expect(screen.getByRole("tab", { name: "Tasks" })).toHaveAttribute("aria-selected", "true");
    });
  });
});

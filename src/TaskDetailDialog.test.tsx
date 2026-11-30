import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { ThreadTask } from "./domain";
import { TaskDetailDialog, taskDetailChanges, taskDetailDrafts } from "./TaskDetailDialog";

const task: ThreadTask = {
  id: "plan", accountId: "you@example.com", threadId: null, sourceMessageId: null, subjectSnapshot: null,
  title: "Plan launch", notes: null, kind: "follow_up", dueKind: "none", dueValue: null, timeZone: null,
  repeatIntervalDays: null, status: "open", completionSource: null, evidenceText: null, waitAfter: null,
  createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
};

describe("taskDetailChanges", () => {
  it("sends nothing when the drafts match the task", () => {
    expect(taskDetailChanges(task, taskDetailDrafts(task))).toEqual({ request: {}, errors: [] });
    const dated = { ...task, dueKind: "datetime" as const, dueValue: "2030-10-02T05:30:00.000Z", timeZone: "Asia/Tokyo" };
    expect(taskDetailChanges(dated, taskDetailDrafts(dated))).toEqual({ request: {}, errors: [] });
  });

  it("accepts repeat intervals from 1 through 365 days, the task store's limit, and rejects values outside them", () => {
    const repeat = (value: string) => taskDetailChanges(task, { ...taskDetailDrafts(task), repeatIntervalDays: value });
    expect(repeat("0").errors).toEqual(["Repeat every 1 to 365 days."]);
    expect(repeat("1").request).toEqual({ repeatIntervalDays: 1 });
    expect(repeat("365").request).toEqual({ repeatIntervalDays: 365 });
    expect(repeat("366").errors).toEqual(["Repeat every 1 to 365 days."]);
    expect(repeat("2.5").request).toEqual({});
    expect(repeat("").request).toEqual({});
  });

  it("still saves valid fields when another field is invalid or incomplete", () => {
    const drafts = { ...taskDetailDrafts(task), notes: "  Outline  ", dueKind: "datetime" as const, dueValue: "2030-10-02T14:30", timeZone: "Mars/Olympus" };
    expect(taskDetailChanges(task, drafts)).toEqual({
      request: { notes: "Outline" },
      errors: ["Choose a valid timezone, such as America/New_York."],
    });
    // A due type picked without a date waits for the date instead of saving half a schedule.
    expect(taskDetailChanges(task, { ...taskDetailDrafts(task), dueKind: "date", dueValue: "" })).toEqual({ request: {}, errors: [] });
  });

  it("ignores the repeat interval for task types that cannot repeat", () => {
    const action = { ...task, kind: "action" as const };
    expect(taskDetailChanges(action, { ...taskDetailDrafts(action), repeatIntervalDays: "0" })).toEqual({ request: {}, errors: [] });
  });
});

describe("TaskDetailDialog Done by email", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });
  const finished: ThreadTask = { ...task, status: "completed", completionSource: "user", completedAt: "2026-09-20T10:00:00Z", completedByEmail: { accountId: "you@example.com", subject: "Launch plan", sentAt: 1, messageId: "m-1" } };
  const dialog = (value: ThreadTask, onOpenThread = vi.fn()) => render(<TaskDetailDialog embedded task={value} onUpdate={vi.fn()} onSetStatus={vi.fn()} onNavigate={vi.fn()} onOpenThread={onOpenThread} onClose={vi.fn()} />);

  it("names the email that finished the task and opens its conversation", async () => {
    vi.spyOn(mailClient, "findCompletedMessage").mockResolvedValue({ threadId: "thread-1", messageId: "m-1" });
    const onOpenThread = vi.fn();
    dialog(finished, onOpenThread);
    expect(screen.getByText("Done by email")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Launch plan" }));
    await waitFor(() => expect(onOpenThread).toHaveBeenCalledWith("thread-1"));
  });

  it("says when the message is not on this device yet, and shows nothing for an open task", async () => {
    vi.spyOn(mailClient, "findCompletedMessage").mockResolvedValue(null);
    dialog(finished);
    fireEvent.click(screen.getByRole("button", { name: "Launch plan" }));
    expect(await screen.findByRole("status")).toHaveTextContent("isn't on this device yet");
    cleanup();
    dialog({ ...finished, status: "open" });
    expect(screen.queryByText("Done by email")).not.toBeInTheDocument();
  });
});

describe("TaskDetailDialog repeat choice", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });
  const open = (value: ThreadTask, onUpdate = vi.fn(async () => {})) => {
    render(<TaskDetailDialog embedded task={value} onUpdate={onUpdate} onSetStatus={vi.fn()} onNavigate={vi.fn()} onOpenThread={vi.fn()} onClose={vi.fn()} />);
    return onUpdate;
  };

  it("offers Never and the presets, and saves a preset as days", async () => {
    const onUpdate = open(task);
    const repeat = screen.getByRole("combobox", { name: "Repeat" });
    expect(Array.from((repeat as HTMLSelectElement).options).map((option) => option.textContent)).toEqual(["Never", "Daily (1)", "Weekly (7)", "Every 2 weeks (14)", "Every 4 weeks (28)", "Custom…"]);
    expect(repeat).toHaveValue("");
    fireEvent.change(repeat, { target: { value: "14" } });
    await waitFor(() => expect(onUpdate).toHaveBeenCalledWith({ repeatIntervalDays: 14 }));
    expect(screen.queryByRole("spinbutton", { name: "Every N days" })).not.toBeInTheDocument();
  });

  it("reveals a number field for Custom and saves that value", async () => {
    const onUpdate = open(task);
    fireEvent.change(screen.getByRole("combobox", { name: "Repeat" }), { target: { value: "custom" } });
    const days = screen.getByRole("spinbutton", { name: "Every N days" });
    expect(days).toHaveAttribute("min", "1");
    fireEvent.change(days, { target: { value: "10" } });
    fireEvent.blur(days);
    await waitFor(() => expect(onUpdate).toHaveBeenCalledWith({ repeatIntervalDays: 10 }));
    expect(screen.getByRole("combobox", { name: "Repeat" })).toHaveValue("custom");
  });

  it("shows a stored non-preset interval as Custom and clears it with Never", async () => {
    const onUpdate = open({ ...task, repeatIntervalDays: 10 });
    expect(screen.getByRole("combobox", { name: "Repeat" })).toHaveValue("custom");
    expect(screen.getByRole("spinbutton", { name: "Every N days" })).toHaveValue(10);
    fireEvent.change(screen.getByRole("combobox", { name: "Repeat" }), { target: { value: "" } });
    await waitFor(() => expect(onUpdate).toHaveBeenCalledWith({ repeatIntervalDays: null }));
  });

  it("shows a stored preset interval by name", () => {
    open({ ...task, repeatIntervalDays: 7 });
    expect(screen.getByRole("combobox", { name: "Repeat" })).toHaveValue("7");
  });

  it("saves a changed title when the field loses focus", async () => {
    const onUpdate = open(task);
    const title = screen.getByRole("textbox", { name: "Title" });
    fireEvent.change(title, { target: { value: "Plan the launch" } });
    expect(onUpdate).not.toHaveBeenCalled();
    fireEvent.blur(title);
    await waitFor(() => expect(onUpdate).toHaveBeenCalledWith({ title: "Plan the launch" }));
  });

  it("saves a due date typed into the form when Escape leaves it", async () => {
    const onUpdate = open(task);
    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    fireEvent.change(screen.getByLabelText("Due Date"), { target: { value: "2026-09-30" } });
    fireEvent.keyDown(screen.getByLabelText("Due Date"), { key: "Escape" });
    await waitFor(() => expect(onUpdate).toHaveBeenCalledWith(expect.objectContaining({ dueKind: "date", dueValue: "2026-09-30" })));
  });

  it("has no keyboard hint row or source section of its own, and describes autosave on the title", () => {
    open({ ...task, threadId: "t1", subjectSnapshot: "Launch" });
    expect(document.querySelector(".task-detail-hints")).toBeNull();
    expect(screen.queryByRole("region", { name: "Source conversation" })).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveAccessibleDescription("Changes save automatically");
  });
});

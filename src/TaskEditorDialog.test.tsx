import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { Goal, TaskAttachment } from "./domain";
import { TaskEditorDialog } from "./TaskEditorDialog";
import { MAX_TASK_ATTACHMENT_BYTES, TASK_ATTACHMENTS_CHANGED, type TaskMailCandidate } from "./taskAttachments";
import { expectPrimaryActionLast } from "./test/sharedButtons";

describe("TaskEditorDialog", () => {
  afterEach(cleanup);

  it("pairs Due with Due Date and Type with Goal when goals are available", () => {
    const goal: Goal = {
      id: "g1", accountId: "you@example.com", title: "Ship IMAP", notes: null, horizon: "quarter", period: "2026-Q4",
      status: "active", parentGoalId: null, createdAt: "2026-10-01T00:00:00Z", updatedAt: "2026-10-01T00:00:00Z", closedAt: null,
    };
    render(
      <TaskEditorDialog
        initial={{ title: "", kind: "action", dueKind: "date", dueValue: "2026-09-25" }}
        goals={[goal]}
        accountId="you@example.com"
        onClose={vi.fn()}
        onSubmit={vi.fn()}
      />,
    );
    const typeRow = screen.getByRole("combobox", { name: "Type" }).closest(".modal-form-row");
    expect(typeRow).not.toBeNull();
    expect(typeRow).toContainElement(screen.getByRole("combobox", { name: "Goal" }));

    const dueRow = screen.getByRole("combobox", { name: "Due" }).closest(".modal-form-row");
    expect(dueRow).not.toBeNull();
    expect(dueRow).toContainElement(screen.getByLabelText("Due Date"));
  });

  it("labels the free-text field Description with three rows and enforces backend length limits", () => {
    render(<TaskEditorDialog initial={{ title: "A", kind: "action", dueKind: "none", notes: "Detail" }} onClose={vi.fn()} onSubmit={vi.fn()} />);
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveAttribute("maxlength", "240");
    const description = screen.getByRole("textbox", { name: "Description" });
    expect(description).toHaveValue("Detail");
    expect(description).toHaveAttribute("rows", "3");
    expect(description).toHaveAttribute("maxlength", "8000");
    expect(screen.queryByRole("textbox", { name: "Notes" })).not.toBeInTheDocument();
  });

  it("groups the email subject, sender, and quote without From: or Evidence labels", () => {
    render(
      <TaskEditorDialog
        initial={{ title: "Review minutes", kind: "action", dueKind: "none" }}
        sourceSubject="Draft Board Minutes"
        sourceSender="Ronnie"
        evidence="Please send corrections before January 21."
        onClose={vi.fn()}
        onSubmit={vi.fn()}
      />,
    );
    expect(screen.getByText("Draft Board Minutes")).toBeInTheDocument();
    expect(screen.getByText(/Ronnie/)).toBeInTheDocument();
    expect(screen.getByText("From the email")).toBeInTheDocument();
    expect(screen.getByText("Please send corrections before January 21.")).toBeInTheDocument();
    expect(screen.queryByText(/^From:/)).not.toBeInTheDocument();
    expect(screen.queryByText("Evidence")).not.toBeInTheDocument();
  });

  it("offers Add Note only when asked, closing without saving when nothing changed", async () => {
    const { unmount } = render(<TaskEditorDialog initial={{ title: "A", kind: "action", dueKind: "none" }} onClose={vi.fn()} onSubmit={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Add Note" })).not.toBeInTheDocument();
    unmount();
    const onClose = vi.fn(), onSubmit = vi.fn().mockResolvedValue(undefined), onAddNote = vi.fn();
    render(<TaskEditorDialog initial={{ title: "Plan launch", kind: "action", dueKind: "none" }} submitLabel="Save Task" onClose={onClose} onSubmit={onSubmit} onAddNote={onAddNote} />);
    fireEvent.click(screen.getByRole("button", { name: "Add Note" }));
    await waitFor(() => expect(onAddNote).toHaveBeenCalledWith("Plan launch"));
    expect(onClose).toHaveBeenCalled();
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("saves unsaved edits before Add Note so none are discarded", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined), onAddNote = vi.fn();
    render(<TaskEditorDialog initial={{ title: "Plan launch", kind: "action", dueKind: "none" }} submitLabel="Save Task" onClose={vi.fn()} onSubmit={onSubmit} onAddNote={onAddNote} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "Plan the launch" } });
    fireEvent.click(screen.getByRole("button", { name: "Add Note" }));
    await waitFor(() => expect(onAddNote).toHaveBeenCalledWith("Plan the launch"));
    expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ title: "Plan the launch" }));
  });

  it("owns text entry and submits reviewed task values", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskEditorDialog
        initial={{ title: "Website setup", kind: "action", dueKind: "none" }}
        sourceSubject="Website setup"
        evidence="Please set up the website by Friday."
        onClose={vi.fn()}
        onSubmit={onSubmit}
      />,
    );

    const title = screen.getByRole("textbox", { name: "Title" });
    await waitFor(() => expect(title).toHaveFocus());
    fireEvent.change(title, { target: { value: "Set up the client website" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    fireEvent.change(screen.getByLabelText("Due Date"), { target: { value: "2026-09-25" } });
    expectPrimaryActionLast(screen.getByRole("button", { name: "Add Task" }).parentElement!);
    fireEvent.click(screen.getByRole("button", { name: "Add Task" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      title: "Set up the client website",
      dueKind: "date",
      dueValue: "2026-09-25",
      timeZone: null,
    })));
  });

  it("requires an account from the combined view's choices and submits the chosen one", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskEditorDialog
        initial={{ title: "", kind: "action", dueKind: "none" }}
        accountOptions={["demo@example.com", "work@example.com"]}
        onClose={vi.fn()}
        onSubmit={onSubmit}
      />,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "Review plan" } });
    const add = screen.getByRole("button", { name: "Add Task" });
    expect(add).toBeDisabled();
    expect(screen.getByRole("combobox", { name: "Account" })).toBeRequired();
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual(
      expect.arrayContaining(["Choose an account", "demo@example.com", "work@example.com"]),
    );

    fireEvent.change(screen.getByRole("combobox", { name: "Account" }), { target: { value: "work@example.com" } });
    expect(add).toBeEnabled();
    fireEvent.click(add);

    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ title: "Review plan" }), "work@example.com"));
  });

  it("hides timezone controls for date-only tasks, shows a weekday hint, and submits a null timezone", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskEditorDialog
        initial={{ title: "Plan launch", kind: "action", dueKind: "none", timeZone: "America/New_York" }}
        onClose={vi.fn()}
        onSubmit={onSubmit}
      />,
    );

    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    fireEvent.change(screen.getByLabelText("Due Date"), { target: { value: "2026-09-25" } });
    expect(screen.queryByRole("combobox", { name: "Timezone" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Time Zone:/ })).not.toBeInTheDocument();
    expect(screen.getByText(/Fri.*Sep.*25.*2026/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      dueKind: "date",
      dueValue: "2026-09-25",
      timeZone: null,
    })));
  });

  it("offers a collapsed friendly timezone selector for date-and-time tasks and submits the chosen zone", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskEditorDialog
        initial={{ title: "Plan launch", kind: "action", dueKind: "none", timeZone: "America/New_York" }}
        onClose={vi.fn()}
        onSubmit={onSubmit}
      />,
    );

    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "datetime" } });
    fireEvent.change(screen.getByLabelText("Due Date and Time"), { target: { value: "2026-09-25T09:00" } });
    const toggle = screen.getByRole("button", { name: /Time Zone:/ });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("combobox", { name: "Timezone" })).not.toBeInTheDocument();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const select = screen.getByRole("combobox", { name: "Timezone" });
    fireEvent.change(select, { target: { value: "America/Chicago" } });
    fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      dueKind: "datetime",
      timeZone: "America/Chicago",
    })));
  });

  it("preserves the entered date when switching between due date and due date-and-time", async () => {
    render(
      <TaskEditorDialog
        initial={{ title: "Plan launch", kind: "action", dueKind: "none" }}
        onClose={vi.fn()}
        onSubmit={vi.fn()}
      />,
    );

    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    fireEvent.change(screen.getByLabelText("Due Date"), { target: { value: "2026-09-25" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "datetime" } });
    expect(screen.getByLabelText("Due Date and Time")).toHaveValue("2026-09-25T09:00");

    fireEvent.change(screen.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    expect(screen.getByLabelText("Due Date")).toHaveValue("2026-09-25");
  });

  it("preserves entered values when submission fails", async () => {
    render(
      <TaskEditorDialog
        initial={{ title: "Original", kind: "action", dueKind: "none" }}
        sourceSubject="Website setup"
        onClose={vi.fn()}
        onSubmit={vi.fn().mockRejectedValue(new Error("Could not save task"))}
      />,
    );
    const title = screen.getByRole("textbox", { name: "Title" });
    fireEvent.change(title, { target: { value: "Keep this value" } });
    fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save task");
    expect(title).toHaveValue("Keep this value");
  });
  describe("goals", () => {
    const goal = (id: string, overrides: Partial<Goal> = {}): Goal => ({
      id, accountId: "you@example.com", title: id, notes: null, horizon: "quarter", period: "2026-Q4", status: "active",
      parentGoalId: null, createdAt: "2026-10-01T00:00:00Z", updatedAt: "2026-10-01T00:00:00Z", closedAt: null, ...overrides,
    });
    const goals = [goal("Ship IMAP"), goal("Grow", { horizon: "year", period: "2026" }), goal("Closed", { status: "dropped" }), goal("Theirs", { accountId: "other@example.com" })];

    it("pre-fills a suggested goal, marks it for confirmation, and submits the chosen goal", async () => {
      const onSubmit = vi.fn().mockResolvedValue(undefined);
      render(<TaskEditorDialog initial={{ title: "Send proposal", goalId: "Ship IMAP" }} goals={goals} accountId="you@example.com" goalSuggested onClose={vi.fn()} onSubmit={onSubmit} />);

      const select = screen.getByRole("combobox", { name: /Goal/ });
      expect(select).toHaveValue("Ship IMAP");
      expect(screen.getByText("· Suggested")).toBeInTheDocument();
      expect([...select.querySelectorAll("option")].map((option) => option.value)).toEqual(["", "Ship IMAP", "Grow"]);
      fireEvent.change(select, { target: { value: "Grow" } });
      expect(screen.queryByText("· Suggested")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
      await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ goalId: "Grow" })));
    });

    it("drops a suggested goal that is closed or unknown and submits no goal", async () => {
      const onSubmit = vi.fn().mockResolvedValue(undefined);
      render(<TaskEditorDialog initial={{ title: "Send proposal", goalId: "invented" }} goals={goals} accountId="you@example.com" goalSuggested onClose={vi.fn()} onSubmit={onSubmit} />);
      expect(screen.getByRole("combobox", { name: /Goal/ })).toHaveValue("");
      expect(screen.queryByText("· Suggested")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
      await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ goalId: null })));
    });

    it("leaves goals out of the values until the account's goals are loaded", async () => {
      const onSubmit = vi.fn().mockResolvedValue(undefined);
      render(<TaskEditorDialog initial={{ title: "Send proposal", goalId: "Ship IMAP" }} goals={null} accountId="you@example.com" onClose={vi.fn()} onSubmit={onSubmit} />);
      expect(screen.queryByRole("combobox", { name: /Goal/ })).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
      await waitFor(() => expect(onSubmit).toHaveBeenCalled());
      const firstCall = onSubmit.mock.calls[0];
      if (!firstCall) throw new Error("expected onSubmit to be called");
      expect(firstCall[0]).not.toHaveProperty("goalId");
    });
  });

  describe("attachments", () => {
    const candidate = (messageId: string, id: string, overrides: Partial<TaskMailCandidate["attachment"]> = {}): TaskMailCandidate => ({
      messageId,
      attachment: { id, filename: `${id}.pdf`, mimeType: "application/pdf", size: 2048, ...overrides },
      fits: true,
    });
    const pinned = (id: string, overrides: Partial<TaskAttachment> = {}): TaskAttachment => ({
      id, taskId: "task-1", name: `${id}.pdf`, mimeType: "application/pdf", size: 2048, image: false, available: true, createdAt: "2026-10-01T10:00:00Z", ...overrides,
    });
    afterEach(() => vi.restoreAllMocks());

    it("widens to two columns with the source and mail files on the right, and submits checked files", async () => {
      const onSubmit = vi.fn().mockResolvedValue(undefined);
      const oversized = { ...candidate("m1", "big"), attachment: { id: "big", filename: "big.pdf", mimeType: "application/pdf", size: MAX_TASK_ATTACHMENT_BYTES + 1 }, fits: false };
      render(
        <TaskEditorDialog
          initial={{ title: "Review deck", kind: "action", dueKind: "none" }}
          sourceSubject="Deck for review"
          sourceSender="Ronnie"
          evidence="Please review the deck."
          mailAttachments={{ primary: [candidate("m1", "guide"), oversized], earlier: [candidate("m0", "old")] }}
          onClose={vi.fn()}
          onSubmit={onSubmit}
        />,
      );
      const modal = document.querySelector(".task-editor-modal")!;
      expect(modal).toHaveClass("task-editor-modal-wide");
      const columns = modal.querySelector(".task-editor-columns")!;
      expect(columns).not.toBeNull();
      expect(screen.getByRole("textbox", { name: "Title" }).closest(".task-editor-main-column")).not.toBeNull();
      expect(screen.getByText("Deck for review").closest(".task-editor-side-column")).not.toBeNull();
      expect(screen.getByText("From the email").closest(".task-editor-side-column")).not.toBeNull();

      const guide = screen.getByRole("checkbox", { name: /guide\.pdf/ });
      expect(guide).not.toBeChecked();
      const big = screen.getByRole("checkbox", { name: /big\.pdf/ });
      expect(big).toBeDisabled();
      expect(screen.getByText(/Too large.*20 MB/)).toBeInTheDocument();

      fireEvent.click(guide);
      fireEvent.click(screen.getByRole("button", { name: "Add Task" }));
      await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
        selectedAttachments: [{ messageId: "m1", attachmentId: "guide" }],
      })));
    });

    it("keeps earlier messages' files behind a disclosure", () => {
      render(
        <TaskEditorDialog
          initial={{ title: "Review", kind: "action", dueKind: "none" }}
          mailAttachments={{ primary: [candidate("m1", "guide")], earlier: [candidate("m0", "old")] }}
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      expect(screen.queryByRole("checkbox", { name: /old\.pdf/ })).not.toBeInTheDocument();
      const toggle = screen.getByRole("button", { name: "1 more file from earlier messages" });
      expect(toggle).toHaveAttribute("aria-expanded", "false");
      fireEvent.click(toggle);
      expect(toggle).toHaveAttribute("aria-expanded", "true");
      expect(screen.getByRole("checkbox", { name: /old\.pdf/ })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Hide files from earlier messages" }));
      expect(screen.queryByRole("checkbox", { name: /old\.pdf/ })).not.toBeInTheDocument();

      cleanup();
      render(
        <TaskEditorDialog
          initial={{ title: "Review", kind: "action", dueKind: "none" }}
          mailAttachments={{ primary: [], earlier: [candidate("m0", "a"), candidate("m0", "b")] }}
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      expect(screen.getByRole("button", { name: "2 more files from earlier messages" })).toBeInTheDocument();
    });

    it("disables submit with an error when more than twenty files are selected", () => {
      const files = Array.from({ length: 21 }, (_, index) => candidate("m1", `f${index}`));
      render(
        <TaskEditorDialog
          initial={{ title: "Review", kind: "action", dueKind: "none" }}
          mailAttachments={{ primary: files, earlier: [] }}
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      for (const file of files) fireEvent.click(screen.getByRole("checkbox", { name: new RegExp(`${file.attachment.id}\\.pdf`) }));
      expect(screen.getByRole("alert")).toHaveTextContent(/at most 20/);
      expect(screen.getByRole("button", { name: "Add Task" })).toBeDisabled();
    });

    it("stays single-column when there are no mail files to pick", () => {
      render(
        <TaskEditorDialog
          initial={{ title: "Review", kind: "action", dueKind: "none" }}
          mailAttachments={{ primary: [], earlier: [] }}
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      expect(document.querySelector(".task-editor-modal")).not.toHaveClass("task-editor-modal-wide");
      expect(document.querySelector(".task-editor-columns")).toBeNull();
      expect(screen.queryByRole("group", { name: "Attachments" })).not.toBeInTheDocument();
    });

    it("lists pinned files when editing, opens, saves, and removes them, and marks ones still syncing", async () => {
      let files = [pinned("guide"), pinned("syncing", { available: false })];
      vi.spyOn(mailClient, "listTaskAttachments").mockImplementation(async () => [...files]);
      const open = vi.spyOn(mailClient, "openTaskAttachment").mockResolvedValue();
      const save = vi.spyOn(mailClient, "saveTaskAttachment").mockResolvedValue();
      const remove = vi.spyOn(mailClient, "removeTaskAttachment").mockImplementation(async (id) => {
        files = files.filter((file) => file.id !== id);
        return true;
      });
      render(
        <TaskEditorDialog
          initial={{ title: "Review", kind: "action", dueKind: "none" }}
          submitLabel="Save Task"
          taskId="task-1"
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      expect(await screen.findByRole("button", { name: "guide.pdf" })).toBeInTheDocument();
      await waitFor(() => expect(document.querySelector(".task-editor-modal")).toHaveClass("task-editor-modal-wide"));
      expect(screen.getByRole("button", { name: "guide.pdf" }).closest(".task-editor-side-column")).not.toBeNull();

      // The syncing file cannot be opened or saved yet, but Remove remains available.
      expect(screen.getByText("Syncing…")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "syncing.pdf" })).toBeDisabled();
      expect(screen.getByRole("button", { name: /Save syncing\.pdf/ })).toBeDisabled();
      expect(screen.getByRole("button", { name: /Remove syncing\.pdf/ })).toBeEnabled();

      fireEvent.click(screen.getByRole("button", { name: "guide.pdf" }));
      expect(open).toHaveBeenCalledWith("guide");
      fireEvent.click(screen.getByRole("button", { name: /Save guide\.pdf/ }));
      expect(save).toHaveBeenCalledWith("guide");
      fireEvent.click(screen.getByRole("button", { name: /Remove guide\.pdf/ }));
      fireEvent.click(within(screen.getByRole("group", { name: "Remove guide.pdf" })).getByRole("button", { name: "Remove" }));
      await waitFor(() => expect(remove).toHaveBeenCalledWith("guide"));
      await waitFor(() => expect(screen.queryByRole("button", { name: "guide.pdf" })).not.toBeInTheDocument());
    });

    it("keeps Title focused when async pinned files widen the editor, and isolates state when taskId changes", async () => {
      let resolveFirst!: (items: TaskAttachment[]) => void;
      let resolveSecond!: (items: TaskAttachment[]) => void;
      vi.spyOn(mailClient, "listTaskAttachments")
        .mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }))
        .mockImplementationOnce(() => new Promise((resolve) => { resolveSecond = resolve; }));
      const view = render(
        <TaskEditorDialog
          initial={{ title: "First", kind: "action", dueKind: "none" }}
          submitLabel="Save Task"
          taskId="task-1"
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      const title = screen.getByRole("textbox", { name: "Title" });
      await waitFor(() => expect(title).toHaveFocus());
      resolveFirst([pinned("one")]);
      expect(await screen.findByRole("button", { name: "one.pdf" })).toBeInTheDocument();
      expect(document.querySelector(".task-editor-modal")).toHaveClass("task-editor-modal-wide");
      expect(title).toHaveFocus();

      view.rerender(
        <TaskEditorDialog
          initial={{ title: "Second", kind: "action", dueKind: "none" }}
          submitLabel="Save Task"
          taskId="task-2"
          onClose={vi.fn()}
          onSubmit={vi.fn()}
        />,
      );
      expect(screen.queryByRole("button", { name: "one.pdf" })).not.toBeInTheDocument();
      expect(document.querySelector(".task-editor-modal")).not.toHaveClass("task-editor-modal-wide");
      resolveSecond([pinned("two", { taskId: "task-2" })]);
      expect(await screen.findByRole("button", { name: "two.pdf" })).toBeInTheDocument();
    });

    it("offers Attach File quietly in single-column edit mode and widens once a file lands", async () => {
      let files: TaskAttachment[] = [];
      vi.spyOn(mailClient, "listTaskAttachments").mockImplementation(async () => [...files]);
      const add = vi.spyOn(mailClient, "addTaskAttachment").mockImplementation(async (_taskId, file) => {
        const attachment = pinned("added", { name: file.name });
        files = [attachment];
        return attachment;
      });
      const changed = vi.fn();
      window.addEventListener(TASK_ATTACHMENTS_CHANGED, changed);
      try {
        const { container } = render(
          <TaskEditorDialog
            initial={{ title: "Review", kind: "action", dueKind: "none" }}
            submitLabel="Save Task"
            taskId="task-1"
            onClose={vi.fn()}
            onSubmit={vi.fn()}
          />,
        );
        expect(await screen.findByRole("button", { name: "Attach File…" })).toBeInTheDocument();
        expect(document.querySelector(".task-editor-modal")).not.toHaveClass("task-editor-modal-wide");
        const input = container.querySelector('input[type="file"]') ?? document.querySelector('input[type="file"]');
        fireEvent.change(input!, { target: { files: [new File(["x"], "added.pdf", { type: "application/pdf" })] } });
        await waitFor(() => expect(add).toHaveBeenCalledWith("task-1", expect.objectContaining({ name: "added.pdf" })));
        await waitFor(() => expect(changed).toHaveBeenCalled());
        expect(await screen.findByRole("button", { name: "added.pdf" })).toBeInTheDocument();
        await waitFor(() => expect(document.querySelector(".task-editor-modal")).toHaveClass("task-editor-modal-wide"));
      } finally {
        window.removeEventListener(TASK_ATTACHMENTS_CHANGED, changed);
      }
    });
  });
});

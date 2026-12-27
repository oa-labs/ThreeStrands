import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { Note } from "./domain";
import { NoteConflictBanner } from "./NoteConflictBanner";
import { replicatedSyncResolveConflict, type DeviceRosterEntry, type FrontierConflict } from "./replicatedSync";

vi.mock("./replicatedSync", async (original) => ({
  ...await original<typeof import("./replicatedSync")>(),
  replicatedSyncResolveConflict: vi.fn(async () => {}),
}));

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.mocked(replicatedSyncResolveConflict).mockReset(); vi.mocked(replicatedSyncResolveConflict).mockResolvedValue(undefined); });

const note = (overrides: Partial<Note> = {}): Note => ({
  id: "n1", title: "Plan", body: "line one\nmine", dailyDate: null, createdAt: "t0", updatedAt: "t1", trashed: false, trashedAt: null, ...overrides,
});
const roster: DeviceRosterEntry[] = [
  { deviceId: "self", status: "active", isSelf: true, label: null },
  { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
  { deviceId: "phone", status: "active", isSelf: false, label: "Phone" },
];
const conflictOn = (field: string, values: [string, unknown][]): FrontierConflict => ({
  entityType: "note", entityId: "n1", field,
  candidates: values.map(([deviceId, value], index) => ({ operationId: `${deviceId}:${index + 1}`, deviceId, value })),
});
const bodyConflict = () => conflictOn("body", [["self", "line one\nmine"], ["laptop", "line one\nlaptop text"]]);

function renderBanner(conflicts: FrontierConflict[], shown: Note = note(), progress?: { current: number; total: number }) {
  const handlers = { onResolved: vi.fn(), onKeptBoth: vi.fn() };
  render(<NoteConflictBanner note={shown} title={shown.title} conflicts={conflicts} roster={roster} progress={progress} {...handlers} />);
  return { ...handlers, banner: within(screen.getByRole("region", { name: "Note conflict" })) };
}

const resolve = vi.mocked(replicatedSyncResolveConflict);

describe("NoteConflictBanner", () => {
  describe("Keep Shown Version", () => {
    it("resolves each conflicted field with the version shown now, then reloads", async () => {
      const conflicts = [bodyConflict(), conflictOn("title", [["self", "Plan"], ["laptop", "Other title"]])];
      const create = vi.spyOn(mailClient, "createNote");
      const { banner, onResolved } = renderBanner(conflicts);
      fireEvent.click(banner.getByRole("button", { name: "Keep Shown Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalledTimes(1));
      expect(resolve.mock.calls).toEqual([
        [conflicts[0], conflicts[0]!.candidates[0]],
        [conflicts[1], conflicts[1]!.candidates[0]],
      ]);
      expect(create).not.toHaveBeenCalled();
    });

    it("keeps what is shown even when the shown value is not the first candidate", async () => {
      const conflict = conflictOn("body", [["laptop", "line one\nlaptop text"], ["self", "line one\nmine"]]);
      const { banner, onResolved } = renderBanner([conflict]);
      fireEvent.click(banner.getByRole("button", { name: "Keep Shown Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalled());
      expect(resolve).toHaveBeenCalledWith(conflict, conflict.candidates[1]);
    });

    it("shows the error, leaves the note alone, and can be retried", async () => {
      const conflict = bodyConflict();
      resolve.mockRejectedValueOnce(new Error("Sync is busy"));
      const create = vi.spyOn(mailClient, "createNote");
      const { banner, onResolved } = renderBanner([conflict]);
      fireEvent.click(banner.getByRole("button", { name: "Keep Shown Version" }));
      expect(await banner.findByRole("alert")).toHaveTextContent("Sync is busy");
      expect(onResolved).not.toHaveBeenCalled();
      expect(create).not.toHaveBeenCalled();
      // The choices are offered again and the other version is still reachable.
      expect(banner.getByRole("button", { name: "Keep Shown Version" })).toBeEnabled();
      expect(banner.getByRole("button", { name: "Use Other Version" })).toBeEnabled();
      fireEvent.click(banner.getByRole("button", { name: "Keep Shown Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalledTimes(1));
      expect(banner.queryByRole("alert")).not.toBeInTheDocument();
      expect(resolve).toHaveBeenLastCalledWith(conflict, conflict.candidates[0]);
    });
  });

  describe("Use Other Version", () => {
    it("shows the error, does not reload, and can be retried", async () => {
      const conflict = bodyConflict();
      resolve.mockRejectedValueOnce(new Error("Disk full"));
      const { banner, onResolved } = renderBanner([conflict]);
      fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
      expect(await banner.findByRole("alert")).toHaveTextContent("Disk full");
      expect(onResolved).not.toHaveBeenCalled();
      fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalledTimes(1));
      expect(resolve).toHaveBeenLastCalledWith(conflict, conflict.candidates[1]);
    });

    it("keeps this device's value for a field the other device did not change", async () => {
      const conflicts = [bodyConflict(), conflictOn("title", [["self", "Plan"], ["phone", "Phone title"]])];
      const { banner, onResolved } = renderBanner(conflicts);
      fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalled());
      expect(resolve).toHaveBeenCalledWith(conflicts[0], conflicts[0]!.candidates[1]);
      // The first other device is the laptop, which never wrote the title.
      expect(resolve).toHaveBeenCalledWith(conflicts[1], conflicts[1]!.candidates[0]);
    });
  });

  describe("with three or more devices", () => {
    const three = () => conflictOn("body", [["self", "line one\nmine"], ["laptop", "line one\nlaptop text"], ["phone", "line one\nphone text"]]);

    it("offers each other device and defaults to the first", () => {
      const { banner } = renderBanner([three()]);
      const picker = banner.getByRole("combobox", { name: "Other version" });
      expect(within(picker).getAllByRole("option").map((option) => option.textContent)).toEqual(["From Work laptop", "From Phone"]);
      expect(picker).toHaveValue("0");
    });

    it("uses the chosen device's version, not the first one", async () => {
      const conflict = three();
      const { banner, onResolved } = renderBanner([conflict]);
      fireEvent.change(banner.getByRole("combobox", { name: "Other version" }), { target: { value: "1" } });
      fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalled());
      expect(resolve).toHaveBeenCalledTimes(1);
      expect(resolve).toHaveBeenCalledWith(conflict, conflict.candidates[2]);
    });

    it("compares against the chosen device and keeps that device's copy for Save Other Version as a Copy", async () => {
      const conflict = three();
      const create = vi.spyOn(mailClient, "createNote").mockImplementation(async (title, body) => note({ id: "copy", title, body }));
      vi.spyOn(mailClient, "findNoteByTitle").mockResolvedValue(null);
      const { banner, onKeptBoth } = renderBanner([conflict]);
      fireEvent.change(banner.getByRole("combobox", { name: "Other version" }), { target: { value: "1" } });
      expect(within(banner.getByRole("region", { name: "Changed passages from Phone" })).getByText(/phone text/)).toBeVisible();
      expect(banner.queryByText(/laptop text/)).not.toBeInTheDocument();
      fireEvent.click(banner.getByRole("button", { name: "Save Other Version as a Copy" }));
      await waitFor(() => expect(onKeptBoth).toHaveBeenCalled());
      expect(create).toHaveBeenCalledWith("Plan (from Phone)", "line one\nphone text");
    });
  });

  describe("Reviewing the differences", () => {
    it("explains an empty Trash version and resolves the selected state and text", async () => {
      const trash = conflictOn("trashed", [["self", false], ["laptop", true]]);
      const body = conflictOn("body", [["self", "line one\nmine"], ["laptop", null]]);
      const { banner, onResolved } = renderBanner([trash, body]);
      expect(banner.getByRole("heading", { name: "Keep this note or move it to Trash?" })).toBeVisible();
      expect(banner.getByText("The version from Work laptop has no note text.")).toBeVisible();
      expect(banner.getByRole("button", { name: "Keep Note" })).toBeEnabled();
      expect(banner.queryByRole("button", { name: /comparison|copy/i })).not.toBeInTheDocument();
      fireEvent.click(banner.getByRole("button", { name: "Move to Trash" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalled());
      expect(resolve.mock.calls).toEqual([[trash, trash.candidates[1]], [body, body.candidates[1]]]);
    });

    it("offers restoration and avoids comparing or copying identical text", async () => {
      const conflict = conflictOn("trashed", [["self", true], ["laptop", false]]);
      const { banner, onResolved } = renderBanner([conflict], note({ trashed: true, trashedAt: "t2" }));
      expect(banner.getByText("The note text is the same in both versions.")).toBeVisible();
      expect(banner.getByRole("button", { name: "Keep in Trash" })).toBeEnabled();
      expect(banner.queryByRole("button", { name: /comparison|copy/i })).not.toBeInTheDocument();
      fireEvent.click(banner.getByRole("button", { name: "Restore from Trash" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalled());
      expect(resolve).toHaveBeenCalledWith(conflict, conflict.candidates[1]);
    });

    it("offers a separate text copy when the Trash version has distinct content", () => {
      const { banner } = renderBanner([bodyConflict(), conflictOn("trashed", [["self", false], ["laptop", true]])]);
      const copy = banner.getByRole("button", { name: "Save Other Version as a Copy" });
      expect(copy).toHaveAccessibleDescription(/keeps the shown version as the original/);
      expect(banner.getByRole("region", { name: "Changed passages from Work laptop" })).toBeVisible();
      expect(banner.getByRole("button", { name: "Move to Trash" })).toBeEnabled();
    });

    it("shows both titles for a rename and keeps the text comparison closed", () => {
      const { banner } = renderBanner([conflictOn("title", [["self", "Plan"], ["laptop", "Plan v2"]])]);
      expect(banner.getByText("Plan")).toBeVisible();
      expect(banner.getByText("Plan v2")).toBeVisible();
      expect(banner.getByText("The note text is the same in both versions.")).toBeVisible();
      expect(banner.queryByRole("button", { name: /compare|comparison/i })).not.toBeInTheDocument();
    });

    it("opens changed passages by default and lets readers hide and reopen them", () => {
      const current = "Shared introduction.\n\n## Before\n\nUse **peas**.";
      const other = "Shared introduction.\n\n## After\n\nUse **beans**.";
      const { banner } = renderBanner([conflictOn("body", [["self", current], ["laptop", other]])], note({ body: current }));
      const shown = within(banner.getByRole("region", { name: "Changed passages in the shown version" }));
      expect(shown.getByRole("heading", { name: "Before" })).toBeVisible();
      expect(shown.getByText("peas").tagName).toBe("STRONG");
      expect(banner.queryByText("Shared introduction.")).not.toBeInTheDocument();

      const toggle = banner.getByRole("button", { name: "Hide Comparison" });
      expect(toggle).toHaveAttribute("aria-expanded", "true");
      fireEvent.click(toggle);
      expect(banner.queryByRole("region", { name: "Changed passages in the shown version" })).not.toBeInTheDocument();
      fireEvent.click(banner.getByRole("button", { name: "Compare Changes" }));
      expect(banner.getByRole("heading", { name: "After" })).toBeVisible();
    });

    it("labels changed passages with their unchanged section headings", () => {
      const body = (first: string, second: string) => [
        "## Supplies", "- " + first, "Shared instructions.", "Use " + first + " first.",
        "Plans\n-----", "- " + second, "## Archive", "Shared archive.",
      ].join("\n\n");
      const current = body("paper", "Monday");
      const other = body("cardstock", "Tuesday");
      const { banner } = renderBanner([conflictOn("body", [["self", current], ["laptop", other]])], note({ body: current }));

      for (const [name, item, day] of [
        ["Changed passages in the shown version", "paper", "Monday"],
        ["Changed passages from Work laptop", "cardstock", "Tuesday"],
      ]) {
        const side = banner.getByRole("region", { name });
        const excerpts = side.querySelectorAll(".notes-conflict-excerpt");
        expect(Array.from(excerpts, (excerpt) =>
          Array.from(excerpt.querySelectorAll("h2, li, p"), (element) => element.textContent),
        )).toEqual([["Supplies", item], [`Use ${item} first.`], ["Plans", day]]);
      }
    });

    it("reports changed link destinations using their readable labels", () => {
      const current = "- [**Avery**](threestrands:contact/first) and [[Old draft|Draft]]\n\n[Reference][manual]\n\n[manual]: https://example.test/old";
      const other = "- [**Avery**](threestrands:contact/second) and [[New draft|Draft]]\n\n[Reference][manual]\n\n[manual]: https://example.test/new";
      const { banner } = renderBanner([conflictOn("body", [["self", current], ["laptop", other]])], note({ body: current }));
      expect(banner.getByText("Link destinations changed for “Avery”, “Draft”, “Reference”.")).toBeVisible();
      expect(banner.getAllByText("Avery")).toHaveLength(2);
      expect(banner.queryByRole("link")).not.toBeInTheDocument();
      expect(banner.queryByText(/threestrands:|https:\/\/|Old draft|New draft/)).not.toBeInTheDocument();
    });

    it("shows image labels while suppressing images and authored HTML", () => {
      const body = "## Sketch\n\n![A garden sketch](https://example.test/photo)\n\n<iframe src='https://example.test/frame'></iframe>";
      const { banner } = renderBanner([conflictOn("body", [["self", ""], ["laptop", body]])], note({ body: "" }));
      const other = banner.getByRole("region", { name: "Changed passages from Work laptop" });
      expect(within(other).getByText("A garden sketch")).toBeVisible();
      expect(other.querySelector("img, iframe, [src]")).toBeNull();
    });

    it("explains when different Markdown produces the same preview", () => {
      const current = "Use **peas**.";
      const other = "Use __peas__.";
      const { banner } = renderBanner([conflictOn("body", [["self", current], ["laptop", other]])], note({ body: current }));
      expect(banner.getByText("The note looks the same in both versions. The underlying Markdown differs.")).toBeVisible();
    });
  });

  it("ignores a second click while a resolution is still saving", async () => {
    let finish: () => void = () => {};
    resolve.mockImplementation(() => new Promise<void>((done) => { finish = done; }));
    const { banner, onResolved } = renderBanner([bodyConflict()]);
    const keep = banner.getByRole("button", { name: "Keep Shown Version" });
    fireEvent.click(keep);
    fireEvent.click(keep);
    fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
    fireEvent.click(banner.getByRole("button", { name: "Save Other Version as a Copy" }));
    expect(keep).toBeDisabled();
    expect(resolve).toHaveBeenCalledTimes(1);
    finish();
    await waitFor(() => expect(onResolved).toHaveBeenCalledTimes(1));
    expect(resolve).toHaveBeenCalledTimes(1);
  });

  it("shows queue progress only when supplied", () => {
    const { banner } = renderBanner([bodyConflict()]);
    expect(banner.queryByText(/conflicted notes/)).not.toBeInTheDocument();
    cleanup();
    const withProgress = renderBanner([bodyConflict()], note(), { current: 1, total: 3 }).banner;
    expect(withProgress.getByText("1 of 3 conflicted notes")).toBeInTheDocument();
  });
});

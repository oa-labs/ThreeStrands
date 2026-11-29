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

function renderBanner(conflicts: FrontierConflict[], shown: Note = note()) {
  const handlers = { onResolved: vi.fn(), onKeptBoth: vi.fn() };
  render(<NoteConflictBanner note={shown} title={shown.title} conflicts={conflicts} roster={roster} {...handlers} />);
  return { ...handlers, banner: within(screen.getByRole("region", { name: "Note conflict" })) };
}

const resolve = vi.mocked(replicatedSyncResolveConflict);

describe("NoteConflictBanner", () => {
  describe("Keep This Version", () => {
    it("resolves each conflicted field with the version shown now, then reloads", async () => {
      const conflicts = [bodyConflict(), conflictOn("title", [["self", "Plan"], ["laptop", "Other title"]])];
      const create = vi.spyOn(mailClient, "createNote");
      const { banner, onResolved } = renderBanner(conflicts);
      fireEvent.click(banner.getByRole("button", { name: "Keep This Version" }));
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
      fireEvent.click(banner.getByRole("button", { name: "Keep This Version" }));
      await waitFor(() => expect(onResolved).toHaveBeenCalled());
      expect(resolve).toHaveBeenCalledWith(conflict, conflict.candidates[1]);
    });

    it("shows the error, leaves the note alone, and can be retried", async () => {
      const conflict = bodyConflict();
      resolve.mockRejectedValueOnce(new Error("Sync is busy"));
      const create = vi.spyOn(mailClient, "createNote");
      const { banner, onResolved } = renderBanner([conflict]);
      fireEvent.click(banner.getByRole("button", { name: "Keep This Version" }));
      expect(await banner.findByRole("alert")).toHaveTextContent("Sync is busy");
      expect(onResolved).not.toHaveBeenCalled();
      expect(create).not.toHaveBeenCalled();
      // The choices are offered again and the other version is still reachable.
      expect(banner.getByRole("button", { name: "Keep This Version" })).toBeEnabled();
      expect(banner.getByRole("button", { name: "Use Other Version" })).toBeEnabled();
      fireEvent.click(banner.getByRole("button", { name: "Keep This Version" }));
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

    it("compares against the chosen device and keeps that device's copy for Keep Both", async () => {
      const conflict = three();
      const create = vi.spyOn(mailClient, "createNote").mockImplementation(async (title, body) => note({ id: "copy", title, body }));
      vi.spyOn(mailClient, "findNoteByTitle").mockResolvedValue(null);
      const { banner, onKeptBoth } = renderBanner([conflict]);
      fireEvent.change(banner.getByRole("combobox", { name: "Other version" }), { target: { value: "1" } });
      fireEvent.click(banner.getByRole("button", { name: "Compare" }));
      expect(within(banner.getByRole("list", { name: "Changes from this version to the one from Phone" })).getAllByRole("listitem").map((item) => item.textContent))
        .toContain("Only from Phone: +phone text");
      fireEvent.click(banner.getByRole("button", { name: "Keep Both" }));
      await waitFor(() => expect(onKeptBoth).toHaveBeenCalled());
      expect(create).toHaveBeenCalledWith("Plan (from Phone)", "line one\nphone text");
    });
  });

  describe("Compare", () => {
    const open = (banner: ReturnType<typeof renderBanner>["banner"]) => fireEvent.click(banner.getByRole("button", { name: "Compare" }));

    it("says when the other device moved the note to Trash", () => {
      const { banner } = renderBanner([conflictOn("trashed", [["self", false], ["laptop", true]])]);
      open(banner);
      expect(banner.getByText("Work laptop moved this note to Trash.")).toBeInTheDocument();
    });

    it("says when the other device restored the note from Trash", () => {
      const { banner } = renderBanner([conflictOn("trashed", [["self", true], ["laptop", false]])], note({ trashed: true, trashedAt: "t2" }));
      open(banner);
      expect(banner.getByText("Work laptop restored this note from Trash.")).toBeInTheDocument();
    });

    it("shows the other device's title when it renamed the note", () => {
      const { banner } = renderBanner([conflictOn("title", [["self", "Plan"], ["laptop", "Plan v2"]])]);
      open(banner);
      expect(banner.getByText("Plan v2")).toBeInTheDocument();
      expect(banner.getByText(/Title from Work laptop/)).toBeInTheDocument();
    });

    it("shows no title or Trash line when only the text differs", () => {
      const { banner } = renderBanner([bodyConflict()]);
      open(banner);
      expect(banner.queryByText(/Title from/)).not.toBeInTheDocument();
      expect(banner.queryByText(/Trash/)).not.toBeInTheDocument();
    });
  });

  it("ignores a second click while a resolution is still saving", async () => {
    let finish: () => void = () => {};
    resolve.mockImplementation(() => new Promise<void>((done) => { finish = done; }));
    const { banner, onResolved } = renderBanner([bodyConflict()]);
    const keep = banner.getByRole("button", { name: "Keep This Version" });
    fireEvent.click(keep);
    fireEvent.click(keep);
    fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
    fireEvent.click(banner.getByRole("button", { name: "Keep Both" }));
    expect(keep).toBeDisabled();
    expect(resolve).toHaveBeenCalledTimes(1);
    finish();
    await waitFor(() => expect(onResolved).toHaveBeenCalledTimes(1));
    expect(resolve).toHaveBeenCalledTimes(1);
  });
});

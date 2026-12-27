import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FrontierConflictEditor, type FrontierConflict } from "./FrontierConflictEditor";
import { USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS } from "./meetingSummaryInstructions";

const conflict: FrontierConflict = {
  entityType: "task",
  entityId: "task-1",
  field: "title",
  candidates: [
    { operationId: "op-a", deviceId: "device-aaaaaaaa", value: "From laptop" },
    { operationId: "op-b", deviceId: "device-bbbbbbbb", value: "From phone" },
    { operationId: "op-c", deviceId: "device-cccccccc", value: "From tablet" },
  ],
};

describe("FrontierConflictEditor", () => {
  afterEach(cleanup);

  it("renders one choice per frontier candidate, not a fixed binary choice", () => {
    render(<FrontierConflictEditor conflict={conflict} disabled={false} onResolve={vi.fn()} />);
    expect(screen.getAllByRole("radio")).toHaveLength(3);
    expect(screen.getByText(/From laptop/)).toBeInTheDocument();
    expect(screen.getByText(/From phone/)).toBeInTheDocument();
    expect(screen.getByText(/From tablet/)).toBeInTheDocument();
  });

  it("resolves with the selected candidate, defaulting to the first", () => {
    const onResolve = vi.fn();
    render(<FrontierConflictEditor conflict={conflict} disabled={false} onResolve={onResolve} />);

    fireEvent.click(screen.getByRole("button", { name: "Resolve conflict" }));
    expect(onResolve).toHaveBeenCalledWith(conflict.candidates[0]);

    onResolve.mockClear();
    const radios = screen.getAllByRole("radio");
    fireEvent.click(radios[2]);
    fireEvent.click(screen.getByRole("button", { name: "Resolve conflict" }));
    expect(onResolve).toHaveBeenCalledWith(conflict.candidates[2]);
  });

  it("disables the resolve action while disabled", () => {
    render(<FrontierConflictEditor conflict={conflict} disabled onResolve={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Resolve conflict" })).toBeDisabled();
  });

  it("labels and resolves an explicit reset to the default meeting instructions", () => {
    const useDefault = { ...conflict.candidates[1], value: USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS };
    const instructionsConflict = {
      entityType: "preferences",
      entityId: "portable",
      field: "meetingSummaryInstructions",
      candidates: [{ ...conflict.candidates[0], value: "Group tasks by owner." }, useDefault],
    };
    const onResolve = vi.fn();
    const { rerender } = render(<FrontierConflictEditor conflict={instructionsConflict} disabled={false} onResolve={onResolve} />);

    expect(screen.getAllByRole("radio")).toHaveLength(2);
    fireEvent.click(screen.getByRole("radio", { name: /Use default instructions/ }));
    const replacement = { ...useDefault, operationId: "op-d", deviceId: "device-dddddddd" };
    rerender(<FrontierConflictEditor conflict={{ ...instructionsConflict, candidates: [instructionsConflict.candidates[0], replacement] }} disabled={false} onResolve={onResolve} />);
    expect(screen.getByRole("radio", { name: /Use default instructions/ })).toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: "Resolve conflict" }));
    expect(onResolve).toHaveBeenCalledWith(replacement);
  });

  it.each([["contact", "location"], ["mail_account", "displayName"]])(
    "labels a cleared %s field and preserves the empty string when selected",
    (entityType, field) => {
      const cleared = { ...conflict.candidates[1], value: "" };
      const onResolve = vi.fn();
      render(<FrontierConflictEditor conflict={{ ...conflict, entityType, field, candidates: [conflict.candidates[0], cleared] }} disabled={false} onResolve={onResolve} />);

      fireEvent.click(screen.getByRole("radio", { name: /Cleared by user/ }));
      fireEvent.click(screen.getByRole("button", { name: "Resolve conflict" }));
      expect(onResolve).toHaveBeenCalledWith(cleared);
    },
  );

  it("handles a conflict-free frontier of exactly one candidate", () => {
    const onResolve = vi.fn();
    const single: FrontierConflict = {
      ...conflict,
      candidates: [conflict.candidates[0]],
    };
    render(<FrontierConflictEditor conflict={single} disabled={false} onResolve={onResolve} />);
    expect(screen.getAllByRole("radio")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Resolve conflict" }));
    expect(onResolve).toHaveBeenCalledWith(single.candidates[0]);
  });

  it("keeps long structured values in a full-width, wrapping conflict card", () => {
    const longValue = { aiFeatures: Object.fromEntries(Array.from({ length: 20 }, (_, index) => [`feature${index}`, true])) };
    const preferencesConflict: FrontierConflict = {
      ...conflict,
      entityType: "preferences",
      field: "aiFeatures",
      candidates: [{ ...conflict.candidates[0], value: longValue }],
    };
    const { container } = render(<FrontierConflictEditor conflict={preferencesConflict} disabled={false} onResolve={vi.fn()} />);
    const card = container.querySelector(".frontier-conflict-editor");
    expect(card).toHaveTextContent(JSON.stringify(longValue));
    expect(screen.getByRole("radio").closest("label")?.querySelector("span")).toHaveTextContent(JSON.stringify(longValue));
  });
});

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { ScheduleSendPicker } from "./ScheduleSendPicker";

const future = () => Date.now() + 3600000;

function setup(choices: { scheduledAt: number; offsetSeconds: number }[], onSchedule = vi.fn().mockResolvedValue(undefined), props = {}) {
  vi.spyOn(mailClient, "schedulingInfo").mockResolvedValue({ deviceName: "MacBook", sharing: false });
  const choicesSpy = vi.spyOn(mailClient, "scheduleChoices").mockResolvedValue(choices);
  const onClose = vi.fn();
  render(<ScheduleSendPicker onClose={onClose} onSchedule={onSchedule} {...props} />);
  return { onSchedule, onClose, choicesSpy };
}

describe("ScheduleSendPicker", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("schedules the single matching time with its offset and zone", async () => {
    const { onSchedule } = setup([{ scheduledAt: future(), offsetSeconds: 3600 }]);
    const send = screen.getByRole("button", { name: "Send Later" });
    await waitFor(() => expect(send).toBeEnabled());
    fireEvent.click(send);
    await waitFor(() => expect(onSchedule).toHaveBeenCalledOnce());
    const firstCall = onSchedule.mock.calls[0];
    expect(firstCall).toBeDefined();
    if (!firstCall) throw new Error("expected schedule call");
    expect(firstCall[0]).toMatchObject({ offsetSeconds: 3600, timeZone: expect.any(String) });
  });

  it("requires choosing between the two offsets of a repeated time", async () => {
    const { onSchedule } = setup([
      { scheduledAt: future(), offsetSeconds: -14400 },
      { scheduledAt: future() + 3600000, offsetSeconds: -18000 },
    ]);
    const picker = await screen.findByRole("combobox", { name: "UTC Offset" });
    expect(screen.getByRole("button", { name: "Send Later" })).toBeDisabled();
    expect(screen.getByRole("option", { name: "UTC−04:00" })).toBeInTheDocument();
    fireEvent.change(picker, { target: { value: "-18000" } });
    fireEvent.click(screen.getByRole("button", { name: "Send Later" }));
    await waitFor(() => expect(onSchedule.mock.calls[0]?.[0].offsetSeconds).toBe(-18000));
  });

  it("cannot schedule a time that has passed or one that does not exist", async () => {
    const past = setup([{ scheduledAt: Date.now() - 60000, offsetSeconds: 0 }]);
    await waitFor(() => expect(past.choicesSpy).toHaveBeenCalled());
    await screen.findByRole("button", { name: "Send Later" });
    expect(screen.getByRole("button", { name: "Send Later" })).toBeDisabled();
    cleanup();
    setup([]);
    await waitFor(() => expect(mailClient.scheduleChoices).toHaveBeenCalled());
    expect(screen.getByRole("button", { name: "Send Later" })).toBeDisabled();
  });

  it("looks up new choices when the time or zone changes and shows lookup errors", async () => {
    const { choicesSpy } = setup([{ scheduledAt: future(), offsetSeconds: 0 }]);
    await waitFor(() => expect(screen.getByRole("button", { name: "Send Later" })).toBeEnabled());
    choicesSpy.mockRejectedValue(new Error("Unknown timezone"));
    fireEvent.change(screen.getByRole("textbox", { name: "Schedule Timezone" }), { target: { value: "Nowhere/City" } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Unknown timezone");
    expect(choicesSpy).toHaveBeenLastCalledWith(expect.any(String), "Nowhere/City");
    expect(screen.getByRole("button", { name: "Send Later" })).toBeDisabled();
  });

  it("shows a failed schedule and lets the user try again", async () => {
    const onSchedule = vi.fn().mockRejectedValueOnce(new Error("Could not schedule")).mockResolvedValue(undefined);
    setup([{ scheduledAt: future(), offsetSeconds: 0 }], onSchedule);
    await waitFor(() => expect(screen.getByRole("button", { name: "Send Later" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send Later" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not schedule");
    await waitFor(() => expect(screen.getByRole("button", { name: "Send Later" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send Later" }));
    await waitFor(() => expect(onSchedule).toHaveBeenCalledTimes(2));
  });

  it("offers Reschedule for an existing schedule and Cancel closes", async () => {
    const { onClose } = setup([{ scheduledAt: future(), offsetSeconds: 0 }], undefined, { initialAt: future(), initialZone: "UTC" });
    expect(screen.getByRole("dialog", { name: "Reschedule Email" })).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "Reschedule" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledOnce();
  });
});

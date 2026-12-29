import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, vi } from "vitest";
import { mailClient } from "../data/client";
import { DEMO_ACCOUNT_ID } from "../data/demoDataset";
import type { Account, Message, ThreadDetail, ThreadTask } from "../domain";

/**
 * Finds the open conversation's subject heading once its messages have loaded.
 * The reader header shows the selected list row's subject before the
 * conversation finishes loading, so the heading alone does not mean the
 * messages, Reply buttons, or context panel are there yet.
 */
export async function findOpenConversation(name: string | RegExp): Promise<HTMLElement> {
  const heading = await screen.findByRole("heading", { name });
  await waitFor(() => expect(document.querySelector(".reader .message-stack")).not.toBeNull());
  return heading;
}

/** Opens the folder picker and chooses `name`. */
export function selectFolder(name: string) {
  fireEvent.click(screen.getByRole("button", { name: /Choose folder, current folder/ }));
  fireEvent.click(within(screen.getByRole("group", { name: "Folders" })).getByRole("button", { name }));
}

/**
 * Lists the demo account plus a second one, "Work" (work@example.com). Pass the
 * fields a test depends on, such as `color`, as `overrides`.
 */
export async function withWorkAccount(overrides: Partial<Account> = {}): Promise<Account[]> {
  const [primary] = await mailClient.listAccounts();
  const accounts = [primary!, { ...primary!, email: "work@example.com", displayName: "Work", sortOrder: 1, ...overrides }];
  vi.spyOn(mailClient, "listAccounts").mockResolvedValue(accounts);
  return accounts;
}

/** Connects one calendar account; the email and date are what a test usually reads back. */
export function mockConnectedCalendar(email = "calendar@example.com", connectedAt = "2026-09-18T00:00:00Z") {
  return vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email, connectedAt, status: "connected" }]);
}

/** An open action task on the demo account; override whatever the test asserts on. */
export function threadTask(overrides: Partial<ThreadTask> = {}): ThreadTask {
  return {
    id: "t1", accountId: DEMO_ACCOUNT_ID, threadId: null, sourceMessageId: null, subjectSnapshot: null, title: "Send the contract",
    kind: "action", dueKind: "none", status: "open", createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", ...overrides,
  };
}

/**
 * Makes `getThread(threadId)` return the demo thread with the messages `build`
 * returns. `build` receives the thread's first message as a template and the
 * original list.
 */
export async function withMessages(
  build: (latest: Message, original: Message[]) => Message[],
  threadId = "welcome",
) {
  const detail = await mailClient.getThread(threadId);
  const latest = detail.messages[0]!;
  const getThread = vi.spyOn(mailClient, "getThread").mockResolvedValue({ ...detail, messages: build(latest, detail.messages) } as ThreadDetail);
  return { getThread, latest };
}

export const demoThreadIds = ["welcome", "roadmap", "privacy"];

export async function archiveSelected() {
  const button = await screen.findByRole("button", { name: "Archive (e)" });
  await act(async () => {
    button.click();
  });
}

export async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

export async function resetDemoThreads({ labels = false, stars = false }: { labels?: boolean; stars?: boolean } = {}) {
  localStorage.removeItem("threestrands.demoCorrespondence");
  for (const threadId of demoThreadIds) {
    await mailClient.mutateThread({ kind: "archive", threadId, value: false });
    await mailClient.mutateThread({ kind: "spam", threadId, value: false });
    await mailClient.mutateThread({ kind: "trash", threadId, value: false });
    if (stars) await mailClient.mutateThread({ kind: "star", threadId, value: false });
    if (labels) await mailClient.mutateThread({ kind: "label", threadId, labelId: "work", value: false });
  }
}

/** Resets demo threads and reading settings, and runs each test on advanceable fake timers. */
export function useConversationFixture() {
  beforeEach(async () => {
    await resetDemoThreads({ labels: true });
    localStorage.removeItem("threestrands.settings.autoReadDelaySeconds");
    localStorage.removeItem("threestrands.settings.labelUsageByAccount");
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });

  afterEach(() => {
    cleanup();
    // Restore spies (including any on timer functions) while the fake clock is
    // still installed, so a later restoreAllMocks cannot reinstate a fake timer.
    vi.restoreAllMocks();
    vi.useRealTimers();
  });
}

export { installTauriInternals } from "./tauriInternals";

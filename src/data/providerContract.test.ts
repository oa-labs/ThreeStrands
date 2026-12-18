import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MailClient } from "./clientTypes";
import { tauriClient } from "./client";
import { demoClient } from "./demoClient";

// The native client is exercised against a fake backend: a recorded `invoke`
// that answers each command by running the demo client with the arguments the
// native client sent. A renamed command or a changed argument key then fails
// here, which no other test would notice.
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

// Canned arguments are only as typed as the fake needs.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Args = Record<string, any>;
const fakeBackend: Record<string, (args: Args) => Promise<unknown>> = {
  list_threads: (a) => demoClient.listThreads(a.accountId),
  get_thread: (a) => demoClient.getThread(a.id),
  search_threads: (a) => demoClient.searchThreads(a.request, a.accountId, a.filters),
  create_label: (a) => demoClient.createLabel(a.request.name, a.request.accountId, a.request.folder),
  mutate_thread: (a) => demoClient.mutateThread(a.mutation),
  delete_label: (a) => demoClient.deleteLabel(a.id, a.accountId),
  ai_summarize_thread: (a) => demoClient.summarizeThread(a.threadId, a.config.provider, a.config.model, a.config.endpoint, a.config.reasoning),
};

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((command: string, args: Args = {}) => {
    const handler = fakeBackend[command];
    if (!handler) throw new Error(`native client invoked unexpected command "${command}"`);
    return handler(args);
  });
});

function providerContract(name: string, client: MailClient) {
  describe(`${name} provider contract`, () => {
    it("returns list rows that resolve to coherent details", async () => {
      const threads = await client.listThreads();
      expect(threads.length).toBeGreaterThan(0);
      const detail = await client.getThread(threads[0]!.id);
      expect(detail.thread.id).toBe(threads[0]!.id);
      expect(detail.messages.every((message) => message.threadId === detail.thread.id)).toBe(true);
    });

    it("searches and applies a reversible label mutation", async () => {
      const threads = await client.searchThreads({ query: "ThreeStrands" });
      expect(threads.length).toBeGreaterThan(0);
      const thread = threads[0]!;
      const label = await client.createLabel(`Contract ${crypto.randomUUID()}`);
      await client.mutateThread({
        kind: "label",
        threadId: thread.id,
        labelId: label.id,
        value: true,
      });
      expect((await client.getThread(thread.id)).thread.labels).toContain(label.id);
      await client.mutateThread({
        kind: "label",
        threadId: thread.id,
        labelId: label.id,
        value: false,
      });
      const restored = (await client.getThread(thread.id)).thread;
      expect(restored.labels).not.toContain(label.id);
      expect(restored.labels).toEqual(thread.labels);
      await client.deleteLabel(label.id);
    });

    it("summarizes a thread and persists the result", async () => {
      const threads = await client.listThreads();
      const thread = threads[0]!;
      const result = await client.summarizeThread(thread.id, "openai", "gpt-4o", null);
      expect(result.summary.length).toBeGreaterThan(0);
      const detail = await client.getThread(thread.id);
      expect(detail.thread.summary).toBe(result.summary);
      expect(detail.thread.summaryGeneratedAt).toBe(result.generatedAt);
      expect(result.revision).toBe(thread.lastMessageAt);
      expect(detail.thread.summaryRevision).toBe(result.revision);
    });
  });
}

providerContract("demo", demoClient);
providerContract("native", tauriClient);

describe("client parity", () => {
  it("gives the native and demo clients the same method names", () => {
    const names = (client: MailClient) => Object.keys(client).sort();
    expect(names(demoClient).length).toBeGreaterThan(250);
    expect(names(tauriClient)).toEqual(names(demoClient));
  });
});

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { saveAiProvider } from "./aiSettings";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AssistantThreadPreview } from "./AssistantThreadPreview";
import { mailClient } from "./data/client";
import type { Message, ThreadDetail } from "./domain";

const message = (id: string, text: string): Message => ({
  id,
  threadId: "t1",
  sender: "Alice <alice@example.com>",
  recipients: ["You <you@example.com>"],
  sentAt: "2026-11-20T12:00:00Z",
  bodyHtml: "",
  bodyText: text,
  unread: false,
  attachments: [],
} as Message);

const detail = { thread: { id: "t1", participants: [], summary: null }, messages: [message("m1", "First"), message("m2", "Second")] } as unknown as ThreadDetail;

describe("AssistantThreadPreview summaries", () => {
  beforeEach(() => saveAiProvider("openai"));
  afterEach(() => { cleanup(); vi.restoreAllMocks(); saveAiProvider("none"); });

  it("shows the error and keeps Summarize Thread available when summarizing fails", async () => {
    vi.spyOn(mailClient, "getThread").mockResolvedValue(detail);
    const summarize = vi.spyOn(mailClient, "summarizeThread").mockRejectedValueOnce(new Error("Provider unavailable"));
    render(<AssistantThreadPreview threadId="t1" aiConfigured onOpenThread={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Summarize Thread" }));
    expect(await screen.findByText("Provider unavailable")).toBeInTheDocument();
    expect(screen.queryByText("Thread summary")).not.toBeInTheDocument();
    const retry = screen.getByRole("button", { name: "Summarize Thread" });
    expect(retry).toBeEnabled();
    summarize.mockResolvedValueOnce({ summary: "A short summary", generatedAt: "", revision: "" });
    fireEvent.click(retry);
    expect(await screen.findByText("A short summary")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Provider unavailable")).not.toBeInTheDocument());
  });
});

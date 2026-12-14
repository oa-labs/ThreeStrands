import { describe, expect, it } from "vitest";
import { chatAnswerNoteTitle, chatAnswerText } from "./chatAnswerNote";

describe("chatAnswerText", () => {
  it("joins the answer and its reply draft, skipping an absent draft", () => {
    expect(chatAnswerText({ content: " Answer ", replyDraft: null })).toBe("Answer");
    expect(chatAnswerText({ content: "Answer", replyDraft: "Draft" })).toBe("Answer\n\nDraft");
  });
});

describe("chatAnswerNoteTitle", () => {
  it("prefers the answer's first heading, without markup", () => {
    expect(chatAnswerNoteTitle("Intro\n\n## **Project Brief** [v2]\nBody", "Make a brief")).toBe("Project Brief v2");
  });

  it("falls back to the question's first line, then to a generic title", () => {
    expect(chatAnswerNoteTitle("No heading", "\nCreate a project brief\nfor the client")).toBe("Create a project brief");
    expect(chatAnswerNoteTitle("No heading", undefined)).toBe("AI answer");
  });

  it("keeps titles within the limit and never makes one that names a day", () => {
    expect([...chatAnswerNoteTitle("x", "a".repeat(300))].length).toBeLessThanOrEqual(80);
    expect(chatAnswerNoteTitle("# 2026-12-14", undefined)).toBe("2026-12-14 (AI answer)");
    expect(chatAnswerNoteTitle("x", "a | b")).toBe("a b");
  });
});

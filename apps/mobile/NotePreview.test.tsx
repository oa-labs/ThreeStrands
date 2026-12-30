import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { NoteItem } from "../../src/noteEntities";
import { meetingLine } from "../../src/noteMeetings";
import { NotePreview, renderPreview } from "./NotePreview";

const byteOffset = (text: string, index: number) => new TextEncoder().encode(text.slice(0, index)).length;

function item(body: string, marker: string, id: string, title: string, task: boolean): NoteItem {
  const index = body.indexOf(marker);
  const markerStart = byteOffset(body, index);
  return { id, title, task, checked: marker.includes("x"), persisted: task,
    start: markerStart - 2, markerStart, markerEnd: markerStart + marker.length, end: markerStart + marker.length };
}

describe("mobile Markdown preview", () => {
  it("uses byte offsets to bind square checklists and round tasks to different source items", () => {
    const body = "Café ☕\n\n- [ ] Pack lunch\n- (x) Call the library";
    const square = item(body, "[ ]", "square-id", "Pack lunch", false);
    const round = item(body, "(x)", "round-id", "Call the library", true);
    const onCheck = vi.fn();
    render(<NotePreview body={body} items={[square, round]} disabled={false} onCheck={onCheck} onWiki={vi.fn()} onUrl={vi.fn()} />);
    const checklist = screen.getByRole("checkbox", { name: "Pack lunch", checked: false });
    const task = screen.getByRole("checkbox", { name: "Call the library", checked: true });
    expect(checklist).toHaveClass("square");
    expect(task).toHaveClass("round");
    expect(checklist.closest("li")).toHaveClass("note-check-item");
    expect(checklist.nextElementSibling).toHaveTextContent("Pack lunch");
    expect(task.nextElementSibling).toHaveTextContent("Call the library");
    fireEvent.click(task);
    expect(onCheck).toHaveBeenCalledWith(round);
  });

  it("puts generated meeting titles before metadata and retains nested notes", () => {
    const event = { version: 1, kind: "event", id: "event", account: "calendar-account", calendar: "calendar" } as const;
    const contact = { version: 1, kind: "contact", id: "riley@example.test" } as const;
    const planned = meetingLine({
      event, time: "9:00 am", name: "Library planning", linkNote: true,
      attendees: [{ label: "Riley", reference: contact }],
    }, "Library planning");
    const allDay = meetingLine({ event, time: "All day", name: "Community fair", linkNote: false, attendees: [] }, null);
    const body = [
      "## Meetings", "", planned, "  - Bring drawings", allDay, "- Ordinary meeting notes",
      "", "## Elsewhere", "", planned,
    ].join("\n");
    const onWiki = vi.fn();
    const { container } = render(<NotePreview daily body={body} items={[]} disabled={false}
      onCheck={vi.fn()} onWiki={onWiki} onUrl={vi.fn()} />);
    const [linked, plain] = container.querySelectorAll(".meeting-item");
    if (!linked || !plain) throw new Error("expected linked and plain meeting items");
    expect(linked.firstElementChild).toHaveTextContent("Library planning");
    expect(linked.children[1]).toHaveTextContent("9:00 am · Riley");
    expect(linked.querySelector("ul")).toHaveTextContent("Bring drawings");
    expect(plain.firstElementChild).toHaveTextContent("Community fair");
    expect(plain.children[1]).toHaveTextContent("All day");
    expect(screen.getByText("Ordinary meeting notes").closest("li")).not.toHaveClass("meeting-item");
    const libraryButton = screen.getAllByRole("button", { name: "Library planning" })[0];
    if (!libraryButton) throw new Error("expected a Library planning button");
    fireEvent.click(libraryButton);
    expect(onWiki).toHaveBeenCalledWith("Library planning");
  });

  it("preserves nested checklist items and ordinary bullets", () => {
    const body = "- A paragraph\n  - [ ] Water the seedlings before sunrise\n    - Bring the watering can\n  - Write a summary";
    const square = item(body, "[ ]", "square-id", "Water the seedlings before sunrise", false);
    render(<NotePreview body={body} items={[square]} disabled={false} onCheck={vi.fn()} onWiki={vi.fn()} onUrl={vi.fn()} />);
    const check = screen.getByRole("checkbox", { name: square.title });
    expect(check.nextElementSibling).toHaveTextContent("Bring the watering can");
    expect(screen.getByText("Write a summary").closest("li")).not.toHaveClass("note-check-item");
  });

  it("renders safe note links and never loads remote images or accepts authored action markup", () => {
    const html = renderPreview([
      '[[Library|Open Library]]',
      '[Read](https://example.com/article)',
      '[Mail](mailto:a@example.com)',
      '[Creds](https://user:pass@example.org/track)',
      '[Unsafe](javascript:alert%281%29)',
      '![Photo](https://example.com/track.png)',
      '![Receipt](attachment:test)',
      '<script>alert(1)</script>',
      '<img src="https://example.com/pixel.png" onerror="alert(1)">',
      '<button aria-hidden="true" data-note-item="fake" data-extra="bad" onclick="alert(1)">Danger</button>',
    ].join("\n\n"), [], false);
    const result = document.createElement("div");
    result.innerHTML = html;
    expect(result.querySelector("[data-wiki]")).toHaveAttribute("data-wiki", "Library");
    const external = [...result.querySelectorAll("[data-external]")].map(el => el.getAttribute("data-external"));
    expect(external).toEqual(["https://example.com/article", "mailto:a@example.com"]);
    expect(result.querySelector("img,script,[data-note-item],[data-extra],[aria-hidden],[onclick],a")).toBeNull();
    expect(result.querySelectorAll("button")).toHaveLength(3);
    expect(result).toHaveTextContent("Creds");
    expect(result).toHaveTextContent("Receipt");
    expect(result).not.toHaveTextContent("alert(1)");
  });

  it("hides CRLF YAML frontmatter while keeping UTF-8 byte offsets aligned", () => {
    const body = ["---", "title: Private metadata", "---", "Café ☕", "- [ ] Pack lunch", "- (x) Call library"].join("\r\n");
    const square = item(body, "[ ]", "square-id", "Pack lunch", false);
    const round = item(body, "(x)", "round-id", "Call library", true);
    render(<NotePreview body={body} items={[square, round]} disabled={false} onCheck={vi.fn()} onWiki={vi.fn()} onUrl={vi.fn()} />);
    expect(screen.queryByText(/Private metadata/)).toBeNull();
    expect(screen.getByRole("checkbox", { name: "Pack lunch", checked: false })).toHaveClass("square");
    expect(screen.getByRole("checkbox", { name: "Call library", checked: true })).toHaveClass("round");
  });

  it("preserves single line breaks, table alignment, and draft checkbox glyphs", () => {
    const html = renderPreview([
      "First line",
      "Second line",
      "",
      "| Col | Num |",
      "| :--- | ---: |",
      "| A | 1 |",
      "",
      "- [ ] Draft checklist",
      "- (x) Draft task",
    ].join("\n"), [], false);
    const result = document.createElement("div");
    result.innerHTML = html;
    expect(html).toContain("First line<br>Second line");
    expect(result.querySelector("th")).toHaveAttribute("align", "left");
    expect(result.querySelectorAll("th")[1]).toHaveAttribute("align", "right");
    expect(result).toHaveTextContent("☐ Draft checklist");
    expect(result).toHaveTextContent("☑ Draft task");
  });
});

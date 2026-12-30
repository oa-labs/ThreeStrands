import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it } from "vitest";
import type { FollowThroughItem, MeetingContext } from "./domain";
import {
  adhocFollowThroughSectionText, discardFollowThroughRecovery, FOLLOW_THROUGH_MARKER, FOLLOW_THROUGH_REVIEW_RETENTION_MS, followThroughSections, followUpBody, followUpRecipients, insertAdhocFollowThrough, insertFollowThrough,
  itemLines, itemsFromSection, MAX_FOLLOW_THROUGH_ITEM_CHARS, MAX_FOLLOW_THROUGH_ITEMS, MAX_FOLLOW_THROUGH_REVIEWS,
  readFollowThroughRecovery, readFollowUpHandoff, rememberFollowUpHandoff, saveFollowThroughRecovery, summaryNoteMarkdown} from "./meetingFollowThrough";
import { noteItemRanges, noteReferenceHref, ORIGIN_AI_MARKER, type NoteReference } from "./noteEntities";

const fixtures = JSON.parse(readFileSync("fixtures/meeting-follow-through.json", "utf8")) as {
  references: Record<string, NoteReference>;
  target: string;
  sections: { name: string; body: string; sections: { date: string | null; text: string }[] }[];
  insert: { name: string; body: string; meeting: string; date: string; items: FollowThroughItem[]; expected: string }[];
};
const fill = (text: string) => Object.keys(fixtures.references).sort((a, b) => b.length - a.length)
  .reduce((out, name) => {
    const reference = fixtures.references[name];
    if (!reference) throw new Error(`expected reference ${name}`);
    return out.replaceAll(`{${name}}`, noteReferenceHref(reference));
  }, text);
const target = fixtures.references[fixtures.target];
if (!target) throw new Error(`expected target reference ${fixtures.target}`);

describe("meeting follow-through format", () => {
  it.each(fixtures.sections)("sections: $name", ({ body, sections }) => {
    const filled = fill(body);
    expect(followThroughSections(filled, target).map((section) => ({ date: section.date, text: filled.slice(section.start, section.end) })))
      .toEqual(sections.map((section) => ({ date: section.date, text: fill(section.text) })));
  });

  it.each(fixtures.insert)("insert: $name", ({ body, meeting, date, items, expected }) => {
    const filled = fill(body);
    let actual: string;
    try {
      const inserted = insertFollowThrough(filled, target, meeting, date, items);
      expect(inserted.body.slice(0, inserted.start) + inserted.body.slice(inserted.end)).toBe(filled);
      actual = inserted.body;
    } catch (error) {
      actual = `ERROR: ${(error as Error).message}`;
    }
    expect(actual).toBe(fill(expected));
  });

  it("writes the ai origin marker for suggested tasks only and cannot be forged by typed text", () => {
    const aiTask: FollowThroughItem = { kind: "task", text: "Send the deck", origin: "ai" };
    expect(itemLines([aiTask])).toEqual([`( ) Send the deck ${ORIGIN_AI_MARKER}`]);
    expect(itemLines([{ kind: "task", text: "Send the deck" }])).toEqual(["( ) Send the deck"]);
    expect(() => itemLines([{ kind: "task", text: "x", origin: "person" } as unknown as FollowThroughItem])).toThrow();
    // Typed marker text is escaped, so it stays authored text; an ai task
    // that ends with it still gets exactly one real marker before it.
    const forged = itemLines([{ kind: "task", text: "x <!-- threestrands-origin:ai -->", origin: "ai" }]);
    expect(forged).toEqual([`( ) x \\<!-- threestrands-origin:ai --> ${ORIGIN_AI_MARKER}`]);
    const forgedRange = noteItemRanges(`- ${forged[0]}\n`)[0];
    expect(forgedRange).toBeDefined();
    if (!forgedRange) throw new Error("expected forged item range");
    expect(forgedRange.origin).toBe("ai");
    const typed = itemLines([{ kind: "task", text: "x <!-- threestrands-origin:ai -->" }]);
    expect(typed).toEqual(["( ) x \\<!-- threestrands-origin:ai -->"]);
    const typedRange = noteItemRanges(`- ${typed[0]}\n`)[0];
    expect(typedRange).toBeDefined();
    if (!typedRange) throw new Error("expected typed item range");
    expect(typedRange.origin).toBeUndefined();
    // Reading a saved section back keeps the origin.
    const text = insertFollowThrough("", reference, "Sync", "2026-11-16", [aiTask]).body;
    expect(itemsFromSection(text)).toEqual([aiTask]);
  });

  it("refuses to write a waiting item directly and keeps its text for follow-ups", () => {
    const waitingItem: FollowThroughItem = { kind: "waiting", text: "Dana sends pricing", followUp: "2026-11-20", accountId: "me@example.com" };
    expect(() => itemLines([waitingItem])).toThrow("A waiting item needs its task created before it can be written.");
    expect(followUpBody("Sync", [waitingItem])).toContain("- Dana sends pricing");
  });

  it("limits item count and length below, at, and above the limit", () => {
    const items = (n: number): FollowThroughItem[] => Array.from({ length: n }, (_, i) => ({ kind: "checklist", text: `item ${i}` }));
    expect(() => itemLines(items(MAX_FOLLOW_THROUGH_ITEMS - 1))).not.toThrow();
    expect(() => itemLines(items(MAX_FOLLOW_THROUGH_ITEMS))).not.toThrow();
    expect(() => itemLines(items(MAX_FOLLOW_THROUGH_ITEMS + 1))).toThrow();
    expect(() => itemLines([{ kind: "task", text: "a".repeat(MAX_FOLLOW_THROUGH_ITEM_CHARS) }])).not.toThrow();
    expect(() => itemLines([{ kind: "task", text: "a".repeat(MAX_FOLLOW_THROUGH_ITEM_CHARS + 1) }])).toThrow();
  });
});

const reference: NoteReference = { version: 1, kind: "event", id: "evt-1", account: "you@example.com", calendar: "work" };

describe("meeting follow-through local state", () => {
  afterEach(() => localStorage.clear());

  it("keeps a review in progress per occurrence, bounded in count and age, until discarded", () => {
    const now = 1_000_000_000_000;
    saveFollowThroughRecovery({ reference, reviewId: "r1", operationId: "op", destinationNoteId: "n1", items: [{ id: "i", kind: "task", text: "Send" }], updatedAt: 0 }, now);
    expect(readFollowThroughRecovery(reference, now)).toMatchObject({ reviewId: "r1", operationId: "op", items: [{ text: "Send" }] });
    expect(readFollowThroughRecovery({ ...reference, id: "evt-2" }, now)).toBeNull();
    expect(readFollowThroughRecovery(reference, now + FOLLOW_THROUGH_REVIEW_RETENTION_MS)).not.toBeNull();
    expect(readFollowThroughRecovery(reference, now + FOLLOW_THROUGH_REVIEW_RETENTION_MS + 1)).toBeNull();
    discardFollowThroughRecovery("r1", now);
    expect(readFollowThroughRecovery(reference, now)).toBeNull();

    for (let index = 0; index <= MAX_FOLLOW_THROUGH_REVIEWS; index++) {
      saveFollowThroughRecovery({ reference: { ...reference, id: `evt-${index}` }, reviewId: `r${index}`, operationId: "op", destinationNoteId: null, items: [], updatedAt: 0 }, now + index);
    }
    expect(JSON.parse(localStorage.getItem("threestrands.meetings.followThroughReviews")!)).toHaveLength(MAX_FOLLOW_THROUGH_REVIEWS);
    expect(readFollowThroughRecovery({ ...reference, id: "evt-0" }, now + 100)).toBeNull();
  });

  it("remembers one handoff per occurrence", () => {
    expect(readFollowUpHandoff(reference)).toBeNull();
    rememberFollowUpHandoff(reference, "h1");
    expect(readFollowUpHandoff(reference)).toBe("h1");
    rememberFollowUpHandoff(reference, null);
    expect(readFollowUpHandoff(reference)).toBeNull();
  });

});

describe("follow-up drafting helpers", () => {
  it("addresses the event's other people, never the user's own addresses", () => {
    const context = { event: { attendees: ["Ann@Example.org", "you@example.com", "cal@example.com", "ann@example.org", "room"] } } as unknown as MeetingContext;
    expect(followUpRecipients(context, ["you@example.com", "cal@example.com"])).toEqual(["ann@example.org"]);
    expect(followUpRecipients(null, [])).toEqual([]);
  });

  it("assembles the body from the reviewed decisions and actions", () => {
    expect(followUpBody("Sync", [{ kind: "decision", text: "Ship  Friday" }, { kind: "task", text: "Send deck" }, { kind: "link", task: { version: 1, kind: "task", id: "t" }, title: "Contract" }]))
      .toBe("Thanks for joining Sync. A quick summary:\n\nDecisions:\n- Ship Friday\n\nNext steps:\n- Send deck\n- Contract\n");
  });
});

describe("reading a saved section back", () => {
  it("returns the items it was written from", () => {
    const items: FollowThroughItem[] = [
      { kind: "decision", text: "Ship *now*" }, { kind: "task", text: "Send [deck]" }, { kind: "checklist", text: "Room" },
      { kind: "action", text: "Dana prices" }, { kind: "link", task: { version: 1, kind: "task", id: "t1" }, title: "Contract" },
    ];
    const text = insertFollowThrough("", reference, "Sync", "2026-11-16", items).body.replace("( ) Send", "(x) Send").replace("\\[deck\\]", "\\[deck\\] <!-- threestrands-task:abc -->");
    expect(itemsFromSection(text)).toEqual([...items.slice(0, 1), { kind: "task", text: "Send [deck]" }, ...items.slice(2)]);
  });

  it("writes Summary, Open question, Transcript link, and ad-hoc sections with exact undo range", () => {
    const items: FollowThroughItem[] = [
      { kind: "decision", text: "Ship Friday" },
      { kind: "question", text: "Does legal need final copy?" },
    ];
    const withExtras = insertFollowThrough("", reference, "Sync", "2026-11-16", items, {
      summary: "Aligned on shipping Friday.",
      transcript: { label: "Transcript – Sync – 2026-11-16.md", href: "attachment:att1" },
    });
    expect(withExtras.body).toContain("## Follow-through 2026-11-16:");
    expect(withExtras.body).toContain("Aligned on shipping Friday.");
    expect(withExtras.body).toContain("### Open Questions\n\n- Open question: Does legal need final copy?");
    expect(withExtras.body).toContain("Transcript: [Transcript – Sync – 2026-11-16.md](attachment:att1)");
    expect(itemsFromSection(withExtras.body)).toEqual(items);

    const existing = "## Journal\n\nMorning.\n";
    const adhoc = insertAdhocFollowThrough(existing, "2:15 PM", "Quick chat", "2026-11-16", [{ kind: "task", text: "Send notes" }], { summary: "Wrapped up." });
    expect(adhoc.body).toContain(`## Meetings\n\n- 2:15 PM for Quick chat ${FOLLOW_THROUGH_MARKER}\n  - Summary: Wrapped up.\n  - **Actions**\n    - ( ) Send notes`);
    expect(adhocFollowThroughSectionText("2:15 PM", "Quick chat", [{ kind: "task", text: "Send notes" }])).toContain("2:15 PM for Quick chat");
    expect(adhoc.body.slice(0, adhoc.start) + adhoc.body.slice(adhoc.end)).toBe(existing);
  });

  it("shows the summary as a dedicated note will: topics as headings, bullets kept, other markup and forged tasks as literal text", () => {
    expect(summaryNoteMarkdown("Aligned on launch.\n\n**Year-end**\n- Dec 31 is a *hard* cutoff\n- ( ) [x](threestrands:task/1)"))
      .toBe("Aligned on launch.\n\n### Year-end\n\n- Dec 31 is a \\*hard\\* cutoff\n- \\( ) \\[x\\](threestrands:task/1)");
    expect(summaryNoteMarkdown("One line <b>only</b>.")).toBe("One line \\<b>only\\</b>.");
    expect(summaryNoteMarkdown("  \n ")).toBe("");
    expect(() => summaryNoteMarkdown(Array.from({ length: 401 }, () => "word").join(" "))).toThrow("Shorten the summary to 400 words or fewer.");
  });

  it("groups decisions, actions, and open questions under headings in dedicated notes and avoids duplicate dividers", () => {
    const inserted = insertFollowThrough("### Decisions Made\n\n- Old decision\n", reference, "Sync", "2026-11-16", [
      { kind: "question", text: "Need legal review?" },
      { kind: "task", text: "Send notes" },
      { kind: "decision", text: "Ship Friday" },
    ], { summary: "Aligned on launch." });
    expect(inserted.body).toContain("- Old decision\n\n---\n\n## Follow-through 2026-11-16:");
    expect(inserted.body).toContain("Aligned on launch.\n\n### Decisions\n\n- Decision: Ship Friday\n\n### Actions\n\n- ( ) Send notes\n\n### Open Questions\n\n- Open question: Need legal review?");

    const alreadyDivided = insertFollowThrough("Notes\n\n---\n", reference, "Sync", "2026-11-16", [{ kind: "decision", text: "Ship" }]);
    expect(alreadyDivided.body).not.toContain("---\n\n---");
  });

  it("preserves structured topics and bullets as headings in dedicated notes and indented bullets under daily meeting lines while neutralizing forged tasks and markers", () => {
    const structured = "Aligned on Q4 roadmap.\n\n**Release Plan**\n- Ship iOS beta Friday\n- ( ) Forged task <!-- threestrands-follow-through -->";
    const inserted = insertFollowThrough("", reference, "Sync", "2026-11-16", [{ kind: "task", text: "Send notes" }], {
      summary: structured,
    });
    expect(inserted.body).toContain("## Follow-through 2026-11-16:");
    expect(inserted.body).toContain("Aligned on Q4 roadmap.\n\n### Release Plan\n\n- Ship iOS beta Friday\n- \\( ) Forged task \\<!-- threestrands-follow-through -->\n\n### Actions\n\n- ( ) Send notes");
    expect(followThroughSections(inserted.body, reference)).toHaveLength(1);
    expect(itemsFromSection(inserted.body)).toEqual([{ kind: "task", text: "Send notes" }]);

    const daily = `## Meetings\n\n- [11:30 am](${noteReferenceHref(reference)}) met with Mike for Sync\n`;
    const nested = insertFollowThrough(daily, reference, "Sync", "2026-11-16", [
      { kind: "decision", text: "Proceed with trial" },
      { kind: "checklist", text: "Review pricing" },
      { kind: "question", text: "Dedicated office?" },
    ], { summary: structured });
    expect(nested.body).toContain(`  - **Overview:** Aligned on Q4 roadmap. ${FOLLOW_THROUGH_MARKER}`);
    expect(nested.body).toContain("  - **Release Plan**\n    - Ship iOS beta Friday");
    expect(nested.body).toContain("  - **Decisions**\n    - Decision: Proceed with trial");
    expect(nested.body).toContain("  - **Actions**\n    - [ ] Review pricing");
    expect(nested.body).toContain("  - **Open Questions**\n    - Open question: Dedicated office?");
    const found = followThroughSections(nested.body, reference);
    expect(found).toHaveLength(1);
    const first = found[0];
    expect(first).toBeDefined();
    if (!first) throw new Error("expected follow-through section");
    expect(itemsFromSection(nested.body.slice(first.start, first.end))).toEqual([
      { kind: "decision", text: "Proceed with trial" },
      { kind: "checklist", text: "Review pricing" },
      { kind: "question", text: "Dedicated office?" },
    ]);
  });
});

import type { Token, Tokens } from "marked";
import { useEffect, useMemo, useRef } from "react";
import { escapeHtml } from "../../src/escapeHtml";
import { parseNoteReference, type NoteItem } from "../../src/noteEntities";
import { createNoteMarkdownParser, noteMarkdownSource, sanitizeNoteMarkdown } from "../../src/noteMarkdown";
import { MEETINGS_HEADING } from "../../src/noteMeetings";

// Generated entries start with an event reference and use typed contact
// references for attendees. Ordinary prose and nested notes keep their layout.
function meetingParts(tokens: Token[]) {
  const [time, ...tail] = tokens;
  if (time?.type !== "link" || parseNoteReference(time.href)?.kind !== "event") return;
  const attendees: Token[][] = [];
  let title: Token[] = [];
  for (let index = 0; index < tail.length; index++) {
    const token = tail[index];
    if (!token) continue;
    if (token.type === "text" && token.raw.startsWith(" for ")) {
      const text = token.text.slice(5);
      const trimmed: Token = { ...token, type: "text", text, raw: token.raw.slice(5) };
      title = [...(text ? [trimmed] : []), ...tail.slice(index + 1)];
      break;
    }
    if (token.type !== "text" || token.raw !== (attendees.length ? ", " : " met with ")) return;
    const contact = tail[++index];
    if (contact?.type !== "link" || parseNoteReference(contact.href)?.kind !== "contact") return;
    attendees.push(contact.tokens ?? []);
  }
  if (title.length) return { time: time.tokens ?? [], attendees, title };
  return undefined;
}

export function renderPreview(body: string, items: NoteItem[], disabled: boolean, focused?: string, daily = false) {
  let markerPrefix = "THREESTRANDS_NOTE_ITEM_";
  while (body.includes(markerPrefix)) markerPrefix += "_";
  const expression = new RegExp(`^${markerPrefix}(\\d+)\\b`);
  const bytes = new TextEncoder().encode(body);
  const decode = new TextDecoder("utf-8", { ignoreBOM: true });
  const parts: string[] = [];
  let offset = 0;
  for (const [index, item] of items.entries()) {
    parts.push(decode.decode(bytes.subarray(offset, item.markerStart)), `${markerPrefix}${index}`);
    offset = item.markerEnd;
  }
  parts.push(decode.decode(bytes.subarray(offset)));
  // Splice byte-offset markers before noteMarkdownSource normalizes line endings and strips frontmatter.
  const source = noteMarkdownSource(parts.join(""));

  const meetings = new Set<Tokens.ListItem>();
  const markdown = createNoteMarkdownParser({
    mode: "interactive",
    hooks: {
      processAllTokens(tokens) {
        if (!daily) return tokens;
        let inMeetings = false;
        for (const token of tokens) {
          if (token.type === "heading" && token.depth <= 2) {
            inMeetings = token.depth === 2 && token.text.toLowerCase() === MEETINGS_HEADING.toLowerCase();
          }
          if (inMeetings && token.type === "list" && !token.ordered) {
            for (const item of token.items) meetings.add(item);
          }
        }
        return tokens;
      },
    },
    renderer: {
      listitem(item) {
        const [first, ...rest] = item.tokens;
        if (!first || (first.type !== "text" && first.type !== "paragraph") || !first.tokens) return false;
        const [marker, ...label] = first.tokens;
        if (marker?.type === "noteItem") {
          return `<li class="note-check-item"><div class="note-check-row">${this.parser.parseInline([marker])}<div>${this.parser.parseInline(label).trimStart()}${this.parser.parse(rest)}</div></div></li>`;
        }
        if (!meetings.has(item) || first.text.includes("\n")) return false;
        const meeting = meetingParts(first.tokens);
        if (!meeting) return false;
        const title = this.parser.parseInline(meeting.title);
        const attendees = meeting.attendees.map(person => this.parser.parseInline(person));
        const metadata = [this.parser.parseInline(meeting.time), ...attendees].join(" · ");
        return `<li class="meeting-item"><div class="meeting-title">${title}</div><div class="meeting-meta">${metadata}</div>${this.parser.parse(rest)}</li>`;
      },
    },
    extensions: [{
      name: "noteItem", level: "inline",
      start: source => source.indexOf(markerPrefix),
      tokenizer(source) {
        const match = expression.exec(source);
        if (match) return { type: "noteItem", raw: match[0], index: Number(match[1]) };
        return undefined;
      },
      renderer(token) {
        const item = items[token.index as number];
        if (!item) return "";
        return `<button type="button" class="note-check ${item.task ? "round" : "square"}${item.id === focused ? " focused-task" : ""}"
          data-note-item="${escapeHtml(item.id)}" role="checkbox" aria-checked="${item.checked}"
          aria-label="${escapeHtml(item.title)}"${disabled ? " disabled" : ""}><span class="check-mark">${item.checked ? "✓" : ""}</span></button>`;
      },
    }],
  });
  return sanitizeNoteMarkdown(markdown.parse(source, { async: false }), "interactive");
}

export function NotePreview({ body, items, disabled, focused, daily, onCheck, onWiki, onUrl }: {
  body: string; items: NoteItem[]; disabled: boolean; focused?: string; daily?: boolean;
  onCheck(item: NoteItem): void; onWiki(title: string): void; onUrl(url: string): void;
}) {
  const html = useMemo(() => renderPreview(body, items, disabled, focused, daily), [body, items, disabled, focused, daily]);
  const preview = useRef<HTMLDivElement>(null);
  const revealed = useRef<string>(undefined);
  useEffect(() => {
    if (!focused || revealed.current === focused) return;
    const task = preview.current?.querySelector(".focused-task");
    if (!task) return;
    revealed.current = focused;
    task.scrollIntoView?.({ block: "center" });
  }, [focused, html]);

  return <div className="note-preview" ref={preview}
    onClick={event => {
      const button = (event.target as Element).closest<HTMLButtonElement>("button");
      if (!button || button.disabled) return;
      const { noteItem, wiki, external } = button.dataset;
      if (wiki) onWiki(wiki);
      else if (external) onUrl(external);
      else if (noteItem) {
        const item = items.find(value => value.id === noteItem);
        if (item) onCheck(item);
      }
    }}
    dangerouslySetInnerHTML={{ __html: html }}
  />;
}

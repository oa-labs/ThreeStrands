import { diffLines } from "./noteConflicts";
import { createNoteMarkdownParser, noteMarkdownSource, sanitizeNoteMarkdown } from "./noteMarkdown";

const parser = createNoteMarkdownParser({ mode: "plain" });

type Link = { label: string; href: string; kind: string };

function passages(body: string) {
  return parser.lexer(noteMarkdownSource(body)).flatMap((token) => {
    if (token.type === "space") return [];
    const html = parser.parser([token]).trim();
    if (!html) return [];
    const links: Link[] = [];
    // walkTokens' callback is synchronous; ignore the Promise array it may return.
    void parser.walkTokens([token], (inline) => {
      if (inline.type === "link" || inline.type === "image" || inline.type === "noteWikiLabel") {
        links.push({ label: inline.text, href: inline.href, kind: inline.type });
      }
    });
    return [{ html, links, heading: token.type === "heading" }];
  });
}

function destinations(links: Link[]) {
  const byLabel = new Map<string, { link: Link; hrefs: string[] }>();
  for (const link of links) {
    const key = JSON.stringify([link.kind, link.label]);
    const entry = byLabel.get(key);
    if (entry) entry.hrefs.push(link.href);
    else byLabel.set(key, { link, hrefs: [link.href] });
  }
  return byLabel;
}

function displayLabel(link: Link): string {
  if (link.kind !== "link") return link.label;
  const label = document.createElement("template");
  label.innerHTML = sanitizeNoteMarkdown(parser.parseInline(link.label, { async: false }), "plain");
  return label.content.textContent ?? "";
}

export function noteConflictPreview(shownBody: string, otherBody: string) {
  const shown = passages(shownBody);
  const other = passages(otherBody);
  const blockByKey = new Map<string, (typeof shown)[number]>();
  const keys = (blocks: typeof shown) => blocks.map((block) => {
    const key = JSON.stringify([block.html, block.links, block.heading]);
    blockByKey.set(key, block);
    return key;
  }).join("\n");
  const changes = diffLines(keys(shown), keys(other));
  const changedPassages = (side: "removed" | "added") => {
    const result: string[] = [];
    let sectionHeading: string | undefined;
    for (const { kind, text } of changes) {
      if (kind !== "same" && kind !== side) continue;
      const block = blockByKey.get(text);
      if (!block) continue;

      // An unchanged heading labels the first changed passage in its section.
      if (block.heading) sectionHeading = kind === "same" ? block.html : undefined;
      if (kind === "same") continue;

      result.push(sanitizeNoteMarkdown((sectionHeading ?? "") + block.html, "plain"));
      sectionHeading = undefined;
    }
    return result;
  };
  const removed = changedPassages("removed");
  const added = changedPassages("added");

  const shownLinks = destinations(shown.flatMap(({ links }) => links));
  const otherLinks = destinations(other.flatMap(({ links }) => links));
  const changedLinks = new Set<string>();
  for (const [key, { link, hrefs }] of shownLinks) {
    const next = otherLinks.get(key)?.hrefs;
    if (next?.length === hrefs.length && hrefs.some((href, index) => href !== next[index])) {
      changedLinks.add(displayLabel(link));
    }
  }
  return { removed, added, changedLinks: [...changedLinks] };
}

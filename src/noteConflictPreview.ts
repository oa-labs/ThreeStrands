import { diffLines } from "./noteConflicts";
import { createNoteMarkdownParser, noteMarkdownSource, sanitizeNoteMarkdown } from "./noteMarkdown";

const parser = createNoteMarkdownParser(false);

type Link = { label: string; href: string; kind: string };

function passages(body: string) {
  return parser.lexer(noteMarkdownSource(body)).flatMap((token) => {
    if (token.type === "space") return [];
    const html = parser.parser([token]).trim();
    if (!html) return [];
    const links: Link[] = [];
    parser.walkTokens([token], (inline) => {
      if (inline.type === "link" || inline.type === "image" || inline.type === "noteWikiLabel") {
        links.push({ label: inline.text, href: inline.href, kind: inline.type });
      }
    });
    return [{ html, links }];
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
  label.innerHTML = sanitizeNoteMarkdown(parser.parseInline(link.label, { async: false }), false);
  return label.content.textContent ?? "";
}

export function noteConflictPreview(shownBody: string, otherBody: string) {
  const shown = passages(shownBody);
  const other = passages(otherBody);
  const htmlByKey = new Map<string, string>();
  const keys = (blocks: typeof shown) => blocks.map(({ html, links }) => {
    const key = JSON.stringify([html, links]);
    htmlByKey.set(key, html);
    return key;
  }).join("\n");
  const changes = diffLines(keys(shown), keys(other));
  const removed: string[] = [];
  const added: string[] = [];
  for (const { kind, text } of changes) {
    if (kind === "same" || !text) continue;
    const html = sanitizeNoteMarkdown(htmlByKey.get(text) ?? "", false);
    (kind === "removed" ? removed : added).push(html);
  }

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

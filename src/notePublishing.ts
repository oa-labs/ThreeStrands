import { createNoteMarkdownParser, noteMarkdownSource, sanitizeNoteMarkdown } from "./noteMarkdown";

const parser = createNoteMarkdownParser(true);

/** The fragment sent to public storage. Any visible label
 * can be published, while private destinations and image sources stay local. */
export function renderPublishedNoteBody(markdown: string): string {
  return sanitizeNoteMarkdown(parser.parse(noteMarkdownSource(markdown), { async: false }), true);
}

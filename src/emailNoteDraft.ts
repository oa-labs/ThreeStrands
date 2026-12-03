import type { Message } from "./domain";
import { LINKIFY_PATTERN, linkHrefFor, trimTrailingPunctuation } from "./linkify";
import { escapeMarkdownText } from "./noteEntities";
import { decodeHtmlEntities, sanitizeMessageHtml } from "./SafeMessage";

export type EmailNoteDraftRequest = { threadId: string; messageId: string; instruction: string; linkLabels: string[] };
export type EmailNoteDraftResult = { title: string; body: string; linkIndexes: number[] };
export type EmailNoteLink = { href: string; label: string; host: string };

export const MAX_DRAFT_LINKS_FOR_AI = 40;
export const MAX_EMAIL_NOTE_INSTRUCTION = 2_000;

/** Extract the same destinations Mail admits, retaining the exact URL for the saved note. */
export function emailNoteLinks(message: Pick<Message, "bodyHtml" | "bodyText">): EmailNoteLink[] {
  const links = new Map<string, EmailNoteLink>();
  const add = (href: string, text: string) => {
    if (links.has(href) || !/^https?:\/\//i.test(href) || /[\s<>\\]/u.test(href)) return;
    try {
      const url = new URL(href);
      if (url.username || url.password) return;
      const label = text.replace(/\s+/gu, " ").trim();
      links.set(href, { href, label: label && !/^(https?:\/\/|www\.)/i.test(label) ? label : url.hostname, host: url.hostname });
    } catch {
      // A malformed URL cannot be saved as a working link.
    }
  };
  if (message.bodyHtml.trim()) {
    const template = document.createElement("template");
    template.innerHTML = sanitizeMessageHtml(message.bodyHtml);
    for (const anchor of template.content.querySelectorAll("a[href]")) {
      add(anchor.getAttribute("href") ?? "", anchor.textContent || anchor.querySelector("img")?.alt || "");
    }
  } else {
    for (const [candidate] of decodeHtmlEntities(message.bodyText).matchAll(LINKIFY_PATTERN)) {
      const { url } = trimTrailingPunctuation(candidate);
      add(linkHrefFor(url), url);
    }
  }
  return [...links.values()];
}

function markdownDestination(href: string): string {
  let depth = 0;
  for (const character of href) {
    if (character === "(") depth += 1;
    if (character === ")") depth -= 1;
    if (depth < 0) break;
  }
  return depth === 0 ? href : `<${href.replaceAll("&", "&amp;")}>`;
}

export function emailNoteMarkdown(body: string, links: readonly EmailNoteLink[]): string {
  const references = links.map(({ label, href }) => `[${escapeMarkdownText(label)}](${markdownDestination(href)})`);
  return [body.trim(), ...references].filter(Boolean).join("\n\n");
}

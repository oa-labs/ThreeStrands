import DOMPurify from "dompurify";
import { Marked, type HooksObject, type RendererObject, type TokenizerAndRendererExtension } from "marked";
import { toEditorMarkdown } from "./noteEntities";
import { splitWikiLink } from "./noteWikiLinks";
import { escapeHtml } from "./escapeHtml";

export type NoteMarkdownMode = "plain" | "published" | "interactive";

export function noteExternalHref(
  href: string,
  options?: { allowMailto?: boolean; allowBareWww?: boolean },
): string | null {
  const allowMailto = Boolean(options?.allowMailto);
  const allowBareWww = Boolean(options?.allowBareWww);
  const trimmed = href.trim();
  if (allowBareWww && /^www\./i.test(trimmed)) {
    return noteExternalHref(`https://${trimmed}`, { allowMailto, allowBareWww: false });
  }
  if (!allowMailto && !/^https?:\/\//i.test(trimmed)) return null;
  try {
    const url = new URL(trimmed);
    if (url.username || url.password) return null;
    if (url.protocol === "http:" || url.protocol === "https:") return url.href;
    if (allowMailto && url.protocol === "mailto:") return url.href;
    return null;
  } catch {
    return null;
  }
}

export type NoteMarkdownParserOptions = {
  mode: NoteMarkdownMode;
  hooks?: HooksObject;
  renderer?: Pick<RendererObject, "listitem">;
  extensions?: TokenizerAndRendererExtension[];
};

export function createNoteMarkdownParser({
  mode,
  hooks,
  renderer,
  extensions = [],
}: NoteMarkdownParserOptions) {
  return new Marked({
    gfm: true,
    breaks: true,
    ...(hooks ? { hooks } : {}),
    renderer: {
      ...(renderer?.listitem ? { listitem: renderer.listitem } : {}),
      html: () => "",
      image({ text }) {
        return mode === "interactive"
          ? `<span class="muted">${escapeHtml(text || "Image")}</span>`
          : escapeHtml(text);
      },
      link({ href, tokens }) {
        const label = this.parser.parseInline(tokens);
        if (mode === "plain") return label;
        const target = mode === "interactive"
          ? noteExternalHref(href, { allowMailto: true, allowBareWww: true })
          : noteExternalHref(href);
        if (!target) return label;
        return mode === "interactive"
          ? `<button type="button" class="inline-link" data-external="${escapeHtml(target)}">${label}</button>`
          : `<a href="${escapeHtml(target)}">${label}</a>`;
      },
      checkbox({ checked }) {
        return checked ? "☑ " : "☐ ";
      },
    },
    extensions: [
      ...extensions,
      {
        name: "noteWikiLabel",
        level: "inline",
        start: (source) => source.indexOf("[["),
        tokenizer(source) {
          const match = /^\[\[([^[\]\r\n]+)\]\]/.exec(source);
          if (!match) return undefined;
          const { target, label } = splitWikiLink(match[1] ?? "");
          if (target) return { type: "noteWikiLabel", raw: match[0], text: label, href: target };
          return undefined;
        },
        renderer(token) {
          const label = escapeHtml(token.text);
          return mode === "interactive"
            ? `<button type="button" class="inline-link" data-wiki="${escapeHtml(token.href)}">${label}</button>`
            : label;
        },
      },
    ],
  });
}

// Notes hide terminated YAML frontmatter at the start of the document.
export const FRONTMATTER = /^---[ \t]*\n(?:[\s\S]*?\n)?---[ \t]*(?:\n|$)/;

const BASE_ALLOWED_TAGS = [
  "blockquote", "br", "code", "del", "em", "h1", "h2", "h3", "h4", "h5", "h6",
  "hr", "li", "ol", "p", "pre", "strong", "table", "tbody", "td", "th", "thead", "tr", "ul",
];

const BASE_ALLOWED_ATTR = ["start", "align"];

const SANITIZE_BY_MODE: Record<NoteMarkdownMode, { ALLOWED_TAGS: string[]; ALLOWED_ATTR: string[] }> = {
  plain: {
    ALLOWED_TAGS: BASE_ALLOWED_TAGS,
    ALLOWED_ATTR: BASE_ALLOWED_ATTR,
  },
  published: {
    ALLOWED_TAGS: [...BASE_ALLOWED_TAGS, "a"],
    ALLOWED_ATTR: [...BASE_ALLOWED_ATTR, "href"],
  },
  interactive: {
    ALLOWED_TAGS: [...BASE_ALLOWED_TAGS, "div", "span", "button"],
    ALLOWED_ATTR: [
      ...BASE_ALLOWED_ATTR,
      "class", "type", "role", "aria-checked", "aria-label", "disabled",
      "data-note-item", "data-wiki", "data-external",
    ],
  },
};

export function noteMarkdownSource(markdown: string): string {
  return toEditorMarkdown(markdown.replace(/\r\n?/g, "\n").replace(FRONTMATTER, ""));
}

export function sanitizeNoteMarkdown(html: string, mode: NoteMarkdownMode): string {
  return DOMPurify.sanitize(html, {
    ...SANITIZE_BY_MODE[mode],
    ALLOW_ARIA_ATTR: false,
    ALLOW_DATA_ATTR: false,
  });
}

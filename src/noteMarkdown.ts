import DOMPurify from "dompurify";
import { Marked } from "marked";
import { toEditorMarkdown } from "./noteEntities";
import { splitWikiLink } from "./noteWikiLinks";

function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (character) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[character] ?? character);
}

export function createNoteMarkdownParser(externalLinks: boolean) {
  return new Marked({
    gfm: true,
    breaks: true,
    renderer: {
      html: () => "",
      image({ text }) {
        return escapeHtml(text);
      },
      link({ href, tokens }) {
        const label = this.parser.parseInline(tokens);
        if (!externalLinks || !/^https?:\/\//i.test(href)) return label;
        try {
          const url = new URL(href);
          if (url.username || url.password) return label;
          return `<a href="${escapeHtml(url.href)}">${label}</a>`;
        } catch {
          return label;
        }
      },
      checkbox({ checked }) {
        return checked ? "☑ " : "☐ ";
      },
    },
    extensions: [{
      name: "noteWikiLabel",
      level: "inline",
      start: (source) => source.indexOf("[["),
      tokenizer(source) {
        const match = /^\[\[([^[\]\r\n]+)\]\]/.exec(source);
        if (!match) return;
        const { target, label } = splitWikiLink(match[1]);
        if (target) return { type: "noteWikiLabel", raw: match[0], text: label, href: target };
      },
      renderer(token) {
        return escapeHtml(token.text);
      },
    }],
  });
}

// Notes hide terminated YAML frontmatter at the start of the document.
export const FRONTMATTER = /^---[ \t]*\n(?:[\s\S]*?\n)?---[ \t]*(?:\n|$)/;

const ALLOWED_TAGS = [
  "a", "blockquote", "br", "code", "del", "em", "h1", "h2", "h3", "h4", "h5", "h6",
  "hr", "li", "ol", "p", "pre", "strong", "table", "tbody", "td", "th", "thead", "tr", "ul",
];

export function noteMarkdownSource(markdown: string): string {
  return toEditorMarkdown(markdown.replace(/\r\n?/g, "\n").replace(FRONTMATTER, ""));
}

export function sanitizeNoteMarkdown(html: string, externalLinks: boolean): string {
  return DOMPurify.sanitize(html, {
    ALLOWED_TAGS,
    ALLOWED_ATTR: externalLinks ? ["href", "start", "align"] : ["start", "align"],
    ALLOW_ARIA_ATTR: false,
    ALLOW_DATA_ATTR: false,
  });
}

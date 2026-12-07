import DOMPurify from "dompurify";
import { Marked } from "marked";
import { toEditorMarkdown } from "./noteEntities";
import { splitWikiLink } from "./noteWikiLinks";

function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (character) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[character] ?? character);
}

const parser = new Marked({
  renderer: {
    html: () => "",
    image({ text }) {
      return escapeHtml(text);
    },
    link({ href, tokens }) {
      const label = this.parser.parseInline(tokens);
      if (!/^https?:\/\//i.test(href)) return label;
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
    name: "publishedWikiLabel",
    level: "inline",
    start: (source) => source.indexOf("[["),
    tokenizer(source) {
      const match = /^\[\[([^[\]\r\n]+)\]\]/.exec(source);
      if (!match) return;
      const { target, label } = splitWikiLink(match[1]);
      if (target) return { type: "publishedWikiLabel", raw: match[0], text: label };
    },
    renderer(token) {
      return escapeHtml(token.text);
    },
  }],
});

// Notes hide terminated YAML frontmatter at the start of the document.
const FRONTMATTER = /^---[ \t]*\n(?:[\s\S]*?\n)?---[ \t]*(?:\n|$)/;

const ALLOWED_TAGS = [
  "a", "blockquote", "br", "code", "del", "em", "h1", "h2", "h3", "h4", "h5", "h6",
  "hr", "li", "ol", "p", "pre", "strong", "table", "tbody", "td", "th", "thead", "tr", "ul",
];

/** The fragment shown for approval and sent to storage. Any visible label
 * can be published, while private destinations and image sources stay local. */
export function renderPublishedNoteBody(markdown: string): string {
  const body = markdown.replace(/\r\n?/g, "\n").replace(FRONTMATTER, "");
  return DOMPurify.sanitize(parser.parse(toEditorMarkdown(body), { async: false }), {
    ALLOWED_TAGS,
    ALLOWED_ATTR: ["href", "start", "align"],
    ALLOW_ARIA_ATTR: false,
    ALLOW_DATA_ATTR: false,
  });
}

export function renderInactivePublishingPreview(html: string): string {
  return DOMPurify.sanitize(html, { ALLOWED_TAGS, ALLOWED_ATTR: ["start", "align"] });
}

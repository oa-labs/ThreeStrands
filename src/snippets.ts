import { parseAddress, splitAddressList } from "./emailAddress";

type SnippetVariables = { firstName?: string };

const SNIPPET_TOKENS: Record<string, (vars: SnippetVariables) => string | undefined> = {
  first_name: (vars) => vars.firstName,
};

function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch]!);
}

/**
 * Replaces `{token}` placeholders with resolved values; an unresolved or unknown token is left as-is rather than silently stripped.
 * The snippet body is HTML and so is the result: values come from message headers a sender controls, so they are escaped to stay text.
 */
export function renderSnippetBody(body: string, vars: SnippetVariables): string {
  return body.replace(/\{(\w+)\}/g, (match, token: string) => {
    const resolved = SNIPPET_TOKENS[token]?.(vars);
    return resolved === undefined ? match : escapeHtml(resolved);
  });
}

/** Derives a `{first_name}` value from the first recipient's display name, e.g. "Jane Doe <jane@example.com>" -> "Jane". */
export function firstNameFromRecipient(to: string): string | undefined {
  const first = splitAddressList(to)[0];
  if (!first) return undefined;
  const { name, email } = parseAddress(first);
  if (name === email) return undefined;
  return name.split(" ")[0] || undefined;
}

/** Strips a snippet's stored HTML body down to a single-line plain-text preview. */
export function snippetBodyPreview(html: string): string {
  const container = document.createElement("div");
  container.innerHTML = html;
  return (container.textContent ?? "").replace(/\s+/g, " ").trim();
}

/** Wording shared by every confirmation that deletes a snippet. */
export const SNIPPET_DELETE_CONFIRM = {
  title: "Delete this snippet?",
  cancelLabel: "Cancel",
  confirmLabel: "Delete Snippet",
  detail: (name: string) => `"${name}" is removed from your snippets. This can't be undone.`,
} as const;

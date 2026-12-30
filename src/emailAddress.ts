export interface ParsedAddress {
  name: string;
  email: string;
}

// RFC 5322 allows a display name to be a quoted-string ("Doe, Jane") with
// backslash-escaped '"' and '\' inside it. Strip that quoting so the UI shows
// the plain name rather than the wire encoding.
function normalizeDisplayName(value: string): string {
  const trimmed = value.trim();
  const unquoted =
    trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')
      ? trimmed.slice(1, -1).replace(/\\(["\\])/g, "$1")
      : trimmed;
  return unquoted.replace(/\s+/g, " ").trim();
}

// Parses a "From"/"To"-style header value ("Display Name <email@example.com>"
// or a bare address) into a display name and email. Falls back to the email
// (or the raw value) when no display name is present.
export function parseAddress(value: string): ParsedAddress {
  const trimmed = value.trim();
  const openBracket = trimmed.lastIndexOf("<");
  const closeBracket = trimmed.lastIndexOf(">");

  if (openBracket >= 0 && closeBracket > openBracket) {
    const email = trimmed.slice(openBracket + 1, closeBracket).trim();
    const name = normalizeDisplayName(trimmed.slice(0, openBracket));
    if (email) return { name: name || email, email };
  }

  return { name: normalizeDisplayName(trimmed), email: trimmed };
}

// Preserve the complete sender-authored display name. Delegated senders can
// arrive as a single-quoted name followed by "via ..."; that suffix describes
// the delivery path rather than the sender identity, so omit it from the UI.
export function formatDisplayName(value: string): string {
  const name = value.trim();
  const delegatedName = name.match(/^'(.+)'\s+via\s+.+$/i)?.[1];

  return delegatedName?.trim() || name;
}

// A loose "is this a full address yet" check, not RFC 5322 validation — just
// enough to decide whether a segment is a committed recipient or still being
// typed. The server validates for real at send time.
export function looksLikeCompleteAddress(email: string): boolean {
  const at = email.indexOf("@");
  if (at <= 0) return false;
  const domain = email.slice(at + 1);
  return domain.includes(".") && !domain.startsWith(".") && !domain.endsWith(".");
}

// One word of letters (apostrophes and hyphens allowed inside), as each side
// of an inverted "Last, First" name must be to count as inverted.
const SINGLE_WORD_NAME = /^\p{L}[\p{L}'’-]*$/u;

function firstNameOf(formattedName: string): string {
  if (formattedName.split(",").length - 1 === 1) {
    const [last = "", first = ""] = formattedName.split(",").map((part) => part.trim());
    if (SINGLE_WORD_NAME.test(last) && SINGLE_WORD_NAME.test(first)) return first;
  }
  return (formattedName.split(/\s+/)[0] ?? "").replace(/,+$/, "") || formattedName;
}

// The thread list's participant line, in stored (first-appearance) order. One
// person keeps their full display name as written; several people shorten to
// first names, with the user shown as "me". A bare email has no display name,
// so it contributes its local part.
export function participantLine(stored: readonly string[], ownAddresses: readonly string[]): string {
  // Conversations synced before participants were deduplicated by address can
  // list one person under several display names; keep the first.
  const seen = new Set<string>();
  const participants = stored.filter((participant) => {
    const email = parseAddress(participant).email.toLocaleLowerCase();
    if (seen.has(email)) return false;
    seen.add(email);
    return true;
  });
  if (!participants.length) return "";
  const own = new Set(ownAddresses.map((address) => parseAddress(address).email.toLocaleLowerCase()));
  const isOwn = (participant: string) => own.has(parseAddress(participant).email.toLocaleLowerCase());
  if (participants.length === 1) {
    const [only] = participants;
    if (only === undefined) return "";
    return isOwn(only) ? "me" : formatDisplayName(parseAddress(only).name);
  }
  return participants
    .map((participant) => {
      if (isOwn(participant)) return "me";
      const parsed = parseAddress(participant);
      if (!parsed.name || parsed.name === parsed.email) {
        return parsed.email.split("@")[0] || parsed.email;
      }
      const formatted = formatDisplayName(parsed.name);
      if (!formatted) return parsed.email.split("@")[0] || parsed.email;
      return firstNameOf(formatted);
    })
    .join(", ");
}

// One "@", a dotted domain, and nothing that separates or wraps addresses.
// Still not RFC 5322 validation, but strict enough to decide whether typed
// text may become a recipient badge; the server validates again on send.
const EMAIL_ADDRESS = /^[^\s@,;<>"]+@[^\s@,;<>"]+\.[^\s@,;<>"]+$/;

export function isEmailAddress(email: string): boolean {
  return EMAIL_ADDRESS.test(email.trim());
}

// A recipient as typed or stored: `jane@example.com` or `Jane <jane@example.com>`.
// Nothing may follow the closing ">", or that text would be silently dropped.
export function isValidRecipient(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed.includes("<") && !trimmed.endsWith(">")) return false;
  return isEmailAddress(parseAddress(trimmed).email);
}

// Splits typed or pasted text into the addresses that may become recipient
// badges and the rest, which stays in the field to fix. Commas, semicolons,
// and whitespace separate addresses; "Jane <jane@example.com>" is one.
export function splitTypedAddresses(text: string): { addresses: { email: string; name: string | null }[]; rest: string } {
  const addresses: { email: string; name: string | null }[] = [];
  const rest: string[] = [];
  for (const segment of splitAddressList(text.replace(/;/g, ","))) {
    if (isValidRecipient(segment)) {
      const parsed = parseAddress(segment);
      addresses.push({ email: parsed.email, name: parsed.name !== parsed.email ? parsed.name : null });
      continue;
    }
    for (const token of segment.split(/[\s,]+/)) {
      if (!token) continue;
      if (isEmailAddress(token)) addresses.push({ email: token, name: null });
      else rest.push(token);
    }
  }
  return { addresses, rest: rest.join(" ") };
}

// The recipients in an address list that are not email addresses.
export function invalidRecipients(list: string): string[] {
  return splitAddressList(list).filter((segment) => !isValidRecipient(segment));
}

// Splits an RFC-style address list without treating commas inside quoted
// display names or angle brackets as recipient separators. Stored mail can
// also carry an unquoted comma in a display name ("Daniel O'Connor, CFA®
// <dan@example.com>"); a piece holding no address joins the "Name <address>"
// piece after it rather than becoming a recipient of its own.
export function splitAddressList(value: string): string[] {
  const result: string[] = [];
  let start = 0;
  let quoted = false;
  let angleDepth = 0;

  for (let index = 0; index <= value.length; index++) {
    const character = value[index];
    if (character === '"' && value[index - 1] !== "\\") quoted = !quoted;
    else if (!quoted && character === "<") angleDepth++;
    else if (!quoted && character === ">") angleDepth = Math.max(0, angleDepth - 1);

    if (index === value.length || (character === "," && !quoted && angleDepth === 0)) {
      const address = value.slice(start, index).trim();
      if (address) result.push(address);
      start = index + 1;
    }
  }

  const merged: string[] = [];
  let pendingName = "";
  for (const piece of result) {
    if (!piece.includes("@")) {
      pendingName = pendingName ? `${pendingName}, ${piece}` : piece;
    } else if (pendingName && piece.includes("<")) {
      merged.push(`${pendingName}, ${piece}`);
      pendingName = "";
    } else {
      if (pendingName) merged.push(pendingName);
      merged.push(piece);
      pendingName = "";
    }
  }
  if (pendingName) merged.push(pendingName);
  return merged;
}

// RFC 5322 specials. A display name holding any of them must be a quoted
// string, or a comma in "Doe, Jane" splits one recipient into two.
const DISPLAY_NAME_SPECIALS = /[()<>[\]:;@\\,."]/;

/** One recipient as header text: `Name <email>`, quoting the name when it needs it, or the bare address. */
export function formatAddress(name: string | null, email: string): string {
  const display = name?.replace(/\s+/g, " ").trim();
  if (!display || display.toLocaleLowerCase() === email.toLocaleLowerCase()) return email;
  return `${DISPLAY_NAME_SPECIALS.test(display) ? `"${display.replace(/(["\\])/g, "\\$1")}"` : display} <${email}>`;
}

/**
 * Re-encodes every complete recipient in a list with `formatAddress`, so an
 * unquoted comma in a name (from older drafts or pasted text) no longer reads
 * as a separator. Pieces without an address are kept as written, and so is a
 * trailing separator.
 */
export function normalizeAddressList(value: string): string {
  const pieces = splitAddressList(value).map((segment) => {
    const parsed = parseAddress(segment);
    const email = parsed.email.trim();
    return email.includes("@") ? formatAddress(parsed.name === parsed.email ? null : parsed.name, email) : segment.trim();
  });
  if (!pieces.length) return value;
  return /,\s*$/.test(value) ? `${pieces.join(", ")}, ` : pieces.join(", ");
}

/** Clean a copied mailto link for an address field. Link headers never fill other fields. */
export function normalizePastedEmailAddresses(text: string): string {
  const trimmed = text.trim();
  if (!/^mailto:/i.test(trimmed)) return text;
  const destination = trimmed.slice("mailto:".length).split("?")[0] ?? "";
  // Preserve literal plus signs and malformed escapes, as when opening a mailto link.
  return destination.replace(/(?:%[0-9a-f]{2})+/gi, (run) => {
    try { return decodeURIComponent(run).replace(/[\r\n]+/g, " "); }
    catch { return run; }
  });
}

/** Consumer Gmail addresses (`@gmail.com` / `@googlemail.com`) cannot use an organization's Internal Workspace OAuth client. */
export function isPublicGmailAddress(email: string | null | undefined): boolean {
  if (!email) return false;
  const trimmed = email.trim().toLowerCase();
  const parts = trimmed.split("@");
  if (parts.length !== 2 || !parts[0]) return false;
  return parts[1] === "gmail.com" || parts[1] === "googlemail.com";
}

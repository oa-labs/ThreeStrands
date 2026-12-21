# Mail safety and privacy invariants

These invariants protect trust signals, pre-send safety, automated mute rules,
and domain privacy across Mail. Do not weaken them without explicit developer
approval and boundary-level regression tests.

## Mail Trust and spoofing checks

- **Raw `Authentication-Results` never authenticate**: A stored payload
  proves nothing about which receiving server wrote an
  `Authentication-Results` header, so sender verdicts never come from
  those headers — not even as a hint (the refusal dates to commit
  `46cc1648`). They come only from ThreeStrands' own client-side DKIM
  verification of the raw RFC 5322 bytes against DNS-published keys.
- **Client-side DKIM and DKIM-aligned DMARC**: DMARC is evaluated from
  DKIM alone (SPF cannot be checked by a client, so DMARC is never
  reported as failing). Alignment has no Public Suffix List: a passing
  signature aligns only when the `From:` domain equals `d=` or is a
  subdomain of it, with `adkim=s` requiring an exact match. A final
  verdict is persisted once per message in `message_verification` and
  never re-queried, so later key rotation cannot invalidate verified
  mail; retryable DNS failures stay transient instead of being stored.
- **Verification fetches are on-demand only**: Gmail `format=raw` is
  fetched only when the user opens a message or the Trust section /
  one-click unsubscribe needs a verdict — never in a background sweep
  and never at sync — and messages whose estimated raw size exceeds
  5 MB are skipped as "not checked". IMAP verifies from its body cache
  with no extra traffic. Raw bytes are never persisted for ordinary
  mail. One-click unsubscribe additionally requires a verified
  signature covering both `List-Unsubscribe` and
  `List-Unsubscribe-Post`, with exactly one copy of each header.
- **Phishing and tracking warnings**: Flag a `Reply-To` at another
  organization, links whose visible text names a different site than they
  open, destination link sites, and tracking images.
- **Visibility**: Show the Trust section on all bulk conversations, and on
  non-bulk conversations whenever any Trust warning applies.

## Sender-neutral bulk detection

- Classify a conversation as bulk strictly from message and mailbox signals:
  the newest message from someone else carries a `List-Unsubscribe` option, or
  the conversation is in the Updates or Promotions category.
- Never determine bulk status from who the sender is.

## "Before you send" checks

- Pre-send checks (promised attachment missing, empty subject, unfamiliar
  address within one or two edits of a known correspondent, first-time
  recipient on new mail or forwards, recipients previously emailed only from
  another account, outsiders on a mostly internal message) must remain local,
  deterministic, and non-blocking.
- Never make network or AI calls to run "Before you send" checks, and omit
  the section when nothing needs a look.

## Muted Senders mutation safety

- Creating a mute establishes a persistent server-side rule and must always
  pass through an explicit dialog (with Undo on the resulting notice).
- Sync applies a mute **only** to new mail that arrives unread — marking it
  read and archiving it through the ordinary mutation queue — and **never**
  to mail the user has already read or moved back to the Inbox.

## Contact and organization-domain boundaries

- Never compute or display "Others at [domain]" for personal mail providers or
  the user's own domains.
- Contact history excludes automated and bulk mail; bulk sender history reads
  the account's stored messages directly rather than polluting contact
  history.

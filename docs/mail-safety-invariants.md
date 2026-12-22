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
  one-click unsubscribe needs a verdict — never in a background sweep —
  and messages whose estimated raw size exceeds 5 MB are skipped as
  "not checked" for DKIM. The one exception is sync-time opaque S/MIME
  (next bullet), whose raw fetch is exempt from the 5 MB gate up to
  the provider's raw cap. IMAP verifies from its body cache with no
  extra traffic. Raw bytes are never persisted for ordinary mail.
  One-click unsubscribe additionally requires a verified signature
  covering both `List-Unsubscribe` and `List-Unsubscribe-Post`, with
  exactly one copy of each header.
- **Automatic verification obeys Verify Sender Signatures**: A DNS
  lookup (or a certificate fetch) can tell a sender the message was
  opened, so the Trust-section read — the automatic check — follows
  the device-local **Settings → Privacy** choice (`known` by default,
  `all`, or `manual`; never exported or synced, and an unknown stored
  value reads as `known`). `manual` performs no automatic DKIM/DMARC
  lookups. `known` looks up only signatures whose `d=` aligns with
  the From domain (the existing alignment rule) and only when the
  user has sent mail to the From address or saved it as a contact, so
  a spoofed known address cannot direct a lookup elsewhere. `all` is
  the ungated check. The Trust section's **Check Sender
  Signatures** button and one-click unsubscribe are explicit
  requests and always run the full check. A check skipped by the
  setting persists nothing and reads as "not checked", never as a
  failure — as do all transient results.
- **Client-side S/MIME verification**: Only the root MIME entity can
  make a message S/MIME-signed (a nested signed part never earns a
  verdict or hides an attachment). Detached `multipart/signed` and
  opaque-signed messages are verified from the raw bytes with strict
  current-time certificate validity (never the sender's `signingTime`
  or `Date:`), the Email Protection EKU required, and the single
  `From:` address matched against the signer's `rfc822Name` SANs.
  Chain trust uses the OS store per platform (macOS Security.framework,
  Windows CryptoAPI, Linux Rust path validation against system roots);
  the Linux backend checks no revocation, falls back to TLS roots
  where the distribution publishes no email-protection roots
  (Debian/Ubuntu), and fails closed on `rfc822Name` name constraints.
  Automatic chain evaluation uses no network in every
  Verify Sender Signatures mode (macOS network fetch disabled;
  Windows cache-only URL retrieval and revocation with no AIA;
  Linux already offline); explicit checks use the OS defaults. Only
  a Trusted automatic result is persisted — any other automatic
  outcome is transient, so an explicit check can still run.
  A final verdict is persisted once per message in
  `message_smime_verification` and never re-verified;
  `trustUnavailable` is transient and never stored. Opaque-signed
  messages are unwrapped at ingest (IMAP from the body cache; Gmail
  with one sync-time `format=raw` fetch, because an opaque message is
  unreadable until unwrapped — the stored unwrapped payload is kept
  on later syncs instead of fetching raw again, and a failed fetch or
  unwrap keeps the provider copy). The unwrapped inner message then
  renders through the ordinary sandboxed pipeline under the outer
  identity headers, within the usual MIME limits; mail synced before
  opaque unwrapping keeps its `.p7m` form. The processed root
  `smime.p7s` signature part is hidden from the attachment tray in
  newly normalized messages (messages already stored keep their
  attachment list until re-synced); a signature part nested anywhere
  else stays visible. Encrypted (`enveloped-data`) messages are
  detected only: `unsupportedEncrypted` is persisted without fetching
  raw bytes, and decryption remains Phase 3.
- **Harvested S/MIME sender certificates**: When a freshly verified
  message is `Trusted`, each trusted signer's leaf certificate is saved
  per account, keyed by the lowercased `From:` address and the
  certificate's SHA-256 fingerprint, so Phase 3 encryption has
  recipient certificates ready — at most 8 per address, oldest evicted,
  and each is deleted once it expires.
  Only trusted signers harvest (never expired, untrusted, mismatched,
  or signature-invalid ones), the certificate is kept after its source
  message is deleted, and it is purged with its account. Harvested
  certificates are never exported, replicated to other devices, or
  sent anywhere.
- **S/MIME signing keys**: On macOS and Windows, signing uses the OS
  key store and the private key never leaves it. On Linux, an imported
  PKCS#12 file's certificate chain and decrypted private key are kept only
  in the OS secret store (Secret Service), never in the database or on
  disk, and are deleted with the profile. Signing keys, certificates, and
  the file's password are never exported, replicated to other devices,
  logged, or sent anywhere; settings transfer carries only the
  per-address signing preference.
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

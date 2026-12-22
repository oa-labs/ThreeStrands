# Mail verification (S/MIME and client-side DKIM)

**Status:** Phase 1 implemented 2026-12-21 (Stages 0–4 and the follow-ups in
[Stage breakdown](#stage-breakdown-for-phase-1)). Windows and Linux trust
backends are compile-checked only. Phase 2 signing implemented 2026-12-22 on
macOS, Windows, and Linux (Windows compile-checked only; Linux built and unit
tested on macOS, not yet run on Linux). Phase 3 is not started.
**Baseline:** `0.217.1`, reviewed 2026-12-21.
**Builds on:** [Mail safety and privacy invariants](mail-safety-invariants.md),
[Email rendering policy](email-rendering-policy.md),
[AI requests and evaluations](ai-request-foundations.md),
[IMAP design](imap-design.md), and
[Settings transfer](settings-transfer.md).

## Outcome and scope

Restore cryptographic sender verification in ThreeStrands without trusting
unattested `Authentication-Results` headers. Since commit `46cc1648`,
`crates/mail-mime/src/sender_trust.rs` deliberately sets
`authentication: None` on stored Gmail and IMAP payloads because raw message
headers do not prove which receiving server inserted an `Authentication-Results`
entry, and `crates/mail-mime/src/mime.rs` withholds RFC 8058 one-click
unsubscribe without verified DKIM evidence. This **Mail Verification** track
replaces reliance on unattested headers with client-side cryptographic checks.

### Phase 1 (first delivery, desktop-first)

- **Phase 1A — Client-side DKIM verification (and DKIM-aligned DMARC):**
  Verify DKIM signatures locally against raw RFC 5322 bytes and DNS `TXT`
  lookups (`<selector>._domainkey.<d>`), evaluate DMARC alignment between the
  `From:` domain and verified DKIM `d=` (plus `_dmarc.<domain>`), persist
  timestamped results in SQLite so later DNS key rotation does not invalidate
  historical mail, and unlock RFC 8058 one-click `List-Unsubscribe-Post` when
  verified DKIM covers the unsubscribe headers (`crates/mail-mime/src/mime.rs`).
- **Phase 1B — Inbound S/MIME signature verification and opaque-signed rendering:**
  Verify outermost `multipart/signed` messages
  (`protocol="application/pkcs7-signature"` or `application/x-pkcs7-signature`)
  and unwrap, render, and verify outermost opaque
  `application/pkcs7-mime; smime-type=signed-data` /
  `application/x-pkcs7-mime` messages using pure-Rust CMS parsing (Option A)
  and OS trust stores on desktop (**macOS, Windows, Linux**).

### Future phases (out of Phase 1 scope)

- **Phase 2 — Outbound S/MIME signing:** OS identity discovery and private-key
  signing (macOS Keychain, Windows `"MY"` store + CNG, encrypted PKCS#12 via
  `keyring` on Linux), `multipart/signed` wrapping in
  `src-tauri/src/correspondence/mime.rs`, account/identity settings, and a
  Compose signing toggle.
- **Phase 3 — S/MIME decryption and encryption:** `EnvelopedData` /
  `AuthEnvelopedData` decryption and sign-then-encrypt outbound mail,
  in-memory-only decryption, hard-exclusion from all AI features, recipient
  certificate harvesting/import, and safe `Bcc:` handling.
- **Mobile follow-up:** Android `AndroidCAStore` / `KeyChain` bridge in
  `src-tauri/gen/android/app/src/main/java/app/threestrands/mail/NativeServices.kt`.

### Explicit non-goals

- **Client-side SPF:** Fundamentally impossible for a mail client. SPF
  validates the SMTP connecting IP at delivery time, which a client never
  observes; `Received:` and `Return-Path` headers ahead of the receiving MX
  can be forged.
- **Client-side BIMI (deferred):** Requires DMARC enforcement
  (`p=quarantine`/`reject`), fetching untrusted remote SVG Tiny PS logos and
  VMC/CMC PEM certificates over HTTPS, strict SVG sanitization, and maintaining
  separate Mark Verifying Authority roots. Out of scope for Phase 1.
- **OpenPGP:** Out of scope for this track.

## Decisions

Settled by the developer on 2026-12-21:

| Question | Decision | Why |
| --- | --- | --- |
| Track scope | Combine S/MIME and client-side DKIM under one **Mail Verification** track. Build **Phase 1 only** (inbound S/MIME signature verification + opaque-signed rendering + client-side DKIM) first; defer outbound signing (Phase 2) and encrypt/decrypt (Phase 3). | Restores cryptographic sender verification for incoming mail first without committing to private-key UX or encryption workflows before Phase 1 lands. |
| Platform priority | Desktop first (**macOS, Windows, Linux**). Android follows later. | Covers the primary desktop builds first; mobile OS trust and `KeyChain` JNI bridges are a separate follow-up. |
| CMS implementation (Option A) | Pure-Rust CMS parsing and cryptographic signature verification (`cms`, `x509-cert`, `rsa`, `p256`, `p384`, subject to `pnpm supply-chain` / `cargo vet` / `cargo deny` and 7-day release age) paired with OS trust stores (and later OS private-key stores). | One memory-safe, fuzzable CMS implementation across all platforms, reusing crates already in `src-tauri/Cargo.lock` (`der`, `spki`, `const-oid`, `aes`, `cbc`, `sha1`, `sha2`, `x509-parser`, `security-framework`, `rustls-native-certs`, `windows = "=0.62.2"`). |
| Revocation checking | Use **OS default revocation behavior** for now (macOS `SecTrust` / Windows `CertGetCertificateChain` defaults, soft-failing when revocation status is unknown or offline). Linux has no such OS service, so its backend does not check revocation. **Update 2026-12-22:** automatic checks evaluate offline in every Verify Sender Signatures mode (macOS fetch disabled; Windows cache-only retrieval/revocation, no AIA), and only explicit checks use these defaults. | Matches standard desktop OS mail clients without custom revocation stacks. Note: network OCSP/CRL checks contact the issuing CA when evaluating a certificate, revealing that mail from that sender is being checked; automatic evaluation therefore fetches nothing (see [DNS privacy note](#dns-privacy-note)). |
| Expired certificates on historical mail | Strict **current-time validity check**: a message signed in the past with a certificate that has since expired is reported as **"Expired certificate"**. | Avoids relying on untrusted sender-chosen `Date:` or `signingTime` claims to grant a green verified badge. |
| DKIM verifier (Stage 0) | **In-house RFC 6376 verifier** on the approved S/MIME crates (`rsa`, `ed25519-dalek`, `sha2`); not `mail-auth`. | `mail-auth` 0.17's pure-Rust mode needs `rsa ^0.9` (the older `der 0.7` RustCrypto generation, so two stacks would ship), its default mode builds `aws-lc-rs` (C/assembly), and it brings SPF, ARC, ML-DSA, and `mail-parser` that Phase 1 does not use. |
| DNS resolution (Stage 0) | **OS resolver APIs**, no new crates: macOS `DNSServiceQueryRecord` (`dns_sd` in libSystem), Windows `DnsQuery_W` (`windows = "=0.62.2"`, feature `Win32_NetworkManagement_Dns`), Linux `res_nquery` (libresolv). | `hickory-resolver` 0.26 added 17 unvetted crates (about 187k lines to review, much of it a cache we would not use). OS resolvers follow system DNS settings (VPN split DNS, encrypted DNS profiles). Cost: a small `unsafe` FFI shim per platform and an in-house TXT answer parser, which must refuse malformed wire data without panicking. |
| DMARC alignment without a Public Suffix List | A passing DKIM signature is aligned only when the `From:` domain equals `d=` or is a subdomain of it; the DMARC record is found by a DNS tree walk (at most 8 `_dmarc` queries) and `adkim=s` is honoured. Revisit with a PSL crate later if needed. | No PSL is available without a new crate. Publishing a key for `d=` requires control of its DNS, which covers its subdomains, so this rule never yields a false pass. Cost: subdomain or sibling signers (`d=mail.example.com` for `From: …@example.com`) show as unaligned "partly verified" rather than DMARC pass. The rule lives in one function so a PSL-based relaxed rule can replace it. |
| Gmail DKIM source and fetch policy | Our own verification only; Gmail's `Authentication-Results` stay untrusted, not even shown as a hint. Fetch `format=raw` only on open or when the Trust section / one-click unsubscribe needs it, no background sweep, skip messages estimated over 5 MB as "not checked", persist the verdict once. | The API cannot show which `Authentication-Results` Gmail wrote (see [Gmail's own DKIM results](#gmail-s-own-dkim-results)); the limits bound quota and the attachment re-download that `format=raw` costs. |
| S/MIME and delivery confirmations | A **trusted** S/MIME signature authenticates a delivery confirmation the same way a DMARC pass does, so it can teach a reusable delivery pattern. Every other S/MIME status leaves the confirmation message-specific. | The certificate chains to a trusted root and binds the `From:` address, which proves the sender at least as strongly as an aligned DKIM signature. |
| Sender certificate harvest | Keep the leaf certificate of **every trusted signer**, not only people the user has corresponded with. Store it per account, at most 8 per address, kept after its message is deleted, deleted once it expires, purged with the account, never exported or synced. | A correspondent's first signed message is often the only chance to get their certificate, and a reply-history gate would miss it. Gmail hosted S/MIME, Apple Mail, and Thunderbird keep certificates from signed mail the same way. Signed mail is mostly person-to-person, and the caps bound what is kept. |
| Encrypted mail storage and AI boundary (Phase 3 invariant) | Decrypt encrypted mail **in memory only** (never persist plaintext to SQLite or FTS search indexes) and **hard-exclude** encrypted mail from all AI features (Brief, Thread Chat, Inbox Assistants, contact enrichment, etc.). | Locks in the privacy boundary now so future Phase 3 work cannot leak decrypted plaintext into local indexes, replicated sync, or remote AI providers. |

## Security and privacy invariants

These invariants apply across all phases of Mail Verification:

- **Outermost-scope binding (anti-MIME-smuggling):** Only treat a message as
  S/MIME-signed (or encrypted) when the **root** MIME entity is
  `multipart/signed` (`application/pkcs7-signature` or
  `application/x-pkcs7-signature`) or `application/(x-)pkcs7-mime` (or a signed
  payload sitting directly inside an outermost encrypted envelope in Phase 3).
  Never promote a nested signed part inside an unsigned `multipart/mixed` to a
  message-level verified badge.
- **EFAIL defenses:** Relevant to opaque-signed unwrapping in Phase 1 and
  decryption in Phase 3. Keep unwrapped and decrypted HTML strictly inside
  `SafeMessage`'s CSP-scoped sandboxed iframe with remote images behind the
  native proxy and blocked-source flow ([email rendering policy](email-rendering-policy.md)).
  Never concatenate untrusted outer HTML with unwrapped or decrypted content.
  Enforce `MAX_MIME_DEPTH`, `MAX_MIME_PARTS`, `MAX_DECODED_BODY_BYTES`, and
  raw-size limits on unwrapped/decrypted inner MIME trees.
- **Strict S/MIME EKU, KeyUsage, algorithm, and identity checks:** Require the
  Email Protection EKU (`1.3.6.1.5.5.7.3.4`) rather than TLS server auth;
  require appropriate KeyUsage (`digitalSignature` / `nonRepudiation` for
  signing; `keyEncipherment` / `keyAgreement` for encryption); match the
  single `From:` address against `subjectAltName` (`rfc822Name`, RFC 8550);
  evaluate validity against the current time; reject MD5 and weak RSA keys
  (`< 2048`-bit); and explicitly flag legacy SHA-1.
- **Untrusted input safety:** Zero `panic!`, `unwrap`, `expect`, `assert!`, or
  unchecked indexing on ASN.1, DER, CMS, DNS, or DKIM inputs. Return typed
  errors and test refusals at the boundary.
- **Preserve existing Mail Trust invariants:** Keep refusing unattested raw
  `Authentication-Results` headers in `crates/mail-mime/src/sender_trust.rs`.
  During Phase 1 implementation, update
  [mail-safety-invariants.md](mail-safety-invariants.md) to document
  cryptographic client-side DKIM and S/MIME verification alongside the existing
  header-provenance rules.

## Phase 1A — Client-side DKIM and DKIM-aligned DMARC

### Raw RFC 5322 byte sourcing

- **IMAP:** Already fetches and caches raw `BODY.PEEK[]` bytes in
  `src-tauri/src/provider/imap/provider/body_fetch.rs`. Verification reads
  directly from that cache with no extra server fetch.
- **Gmail:** Currently syncs via `GET /threads/{id}?format=full`
  (`src-tauri/src/provider/gmail.rs`), which normalizes MIME parts and cannot
  verify DKIM signatures. `MailFetch::raw_message(id)` (Stage 1) calls
  `GET /messages/{id}?format=raw` (5 quota units per call; Gmail has no
  `threads.get?format=raw`).
  - **Gmail fetch policy (developer decision, 2026-12-21):** our own
    verification is the only source of DKIM verdicts; Gmail's
    `Authentication-Results` headers stay untrusted (see
    [Gmail's own DKIM results](#gmail-s-own-dkim-results)). To bound quota
    and bandwidth, fetch `format=raw` only when the user opens a message or
    when the Trust section or one-click unsubscribe needs a verdict for it;
    never in a background sweep. Skip messages whose estimated raw size is
    over **5 MB** and report them as "not checked" rather than as a warning:
    `format=raw` re-downloads attachments that `format=full` leaves out. Sync
    does not keep Gmail's `sizeEstimate`, so the estimate comes from the
    stored `format=full` payload: every part's `body.size` times 4/3 (base64)
    plus the header bytes. Persist the compact verdict,
    never the raw bytes for ordinary non-S/MIME mail, so a message is fetched
    at most once.
  - **Verify Sender Signatures setting (2026-12-22):** the Trust-section
    read is the automatic check, so it obeys **Settings → Privacy →
    Verify Sender Signatures** (`known` default, `all`, `manual`; stored
    on this device only, never exported or synced). `manual` performs no
    automatic DKIM/DMARC lookups; `known` queries only signatures whose
    `d=` aligns with the From domain, and only when the user has sent
    mail to the From address or saved it as a contact; `all` is ungated.
    The Trust section's **Check Sender Signatures** button and one-click
    unsubscribe are explicit requests and always run the full check. A
    skipped check persists nothing and reads as "not checked".
  - IMAP needs none of this: its raw bytes are already in the body cache, so
    verification costs no extra server traffic.
  - Respect Gmail API quota accounting in `src-tauri/src/provider/gmail/quota.rs`
    (`format=raw` costs 5 units, like `format=full`).

#### Gmail's own DKIM results

Gmail checks DKIM on arrival, but the API only exposes that verdict as an
`Authentication-Results: mx.google.com; …` header inside the message, with
nothing that distinguishes it from a header the sender wrote. The topmost
copy is usually Gmail's for mail delivered from the internet, but mail that
reaches the mailbox without that inbound check (`messages.import` /
`messages.insert`, "check mail from other accounts", some Workspace-internal
paths) carries only sender-written headers, and the API does not flag those
messages. ThreeStrands therefore keeps refusing these headers
(commit `46cc1648`) and does not show them even as a hint. Trade-off
accepted: mail not yet opened shows "not checked", and mail whose signing
key was rotated before we first verified it cannot be verified.

### DKIM verification and DNS lookup

1. Parse `DKIM-Signature` headers (RFC 6376) from the raw wire bytes without
   altering headers or line endings.
2. Canonicalize headers and body (`relaxed` / `simple`) and check the body
   hash (`bh=`) **before** issuing any DNS lookup so tampered or truncated
   messages fail locally with zero network traffic.
3. Resolve `<selector>._domainkey.<d>` `TXT` records through the OS resolver
   (see [Decisions](#decisions)) behind a resolver trait that tests replace
   with a mock, using a local TTL-bounded `(domain, selector)` cache to avoid
   repeated DNS lookups and reduce timing exposure.
4. Verify RSA (SHA-256; reject SHA-1 or flag as weak) and Ed25519 signatures.
   Confirm `h=` covers `From`, and record whether `h=` also covers both
   `List-Unsubscribe` and `List-Unsubscribe-Post` (for RFC 8058).
5. Evaluate DMARC alignment between verified DKIM `d=` and the `From:`
   domain without a Public Suffix List (see [Decisions](#decisions)): a
   passing signature is aligned when the `From:` domain equals `d=` or is a
   subdomain of it. Find the DMARC record by a DNS tree walk (DMARCbis
   style: `_dmarc.<From domain>`, then each parent, at most 8 queries, also
   cached locally) and honour `adkim=s` (exact match only):
   - **Verified aligned DKIM pass:** DMARC pass when the domain publishes a
     DMARC record; otherwise an aligned DKIM pass with no DMARC policy.
   - **Verified unaligned third-party DKIM pass** (e.g., an ESP signer):
     Report as neutral / partly verified, **not** a DMARC failure, because the
     client cannot check whether SPF passed.
   - **Explicit cryptographic failure** (`bad signature` or `body hash mismatch`):
     Report as a warning.
   - **No DKIM signature or DNS unavailable:** Report as neutral
     ("No sender checks" / unavailable).

### Persistence

Store a timestamped verification verdict per message in SQLite (e.g., a
`message_verification` table referencing `messages(id) ON DELETE CASCADE` and
cleaned up on account removal). Persist the verified status, signing domains,
algorithm metadata, whether unsubscribe headers were covered, and verification
timestamp so DNS key rotation or selector deletion months later never
invalidates already-verified mail.

### Integration with existing features

- Populate `AuthenticationVerdicts` (`dkim`, `dkim_domains`, and
  `dmarc: Some("pass")` when aligned DKIM passes) in `MessageTrust`
  (`crates/mail-mime/src/sender_trust.rs`, `src-tauri/src/db/sender.rs`).
  This restores verified verdicts in the existing Trust UI
  (`src/senderSignals.ts`) and enables reusable delivery confirmations in
  `src-tauri/src/db/sender_feedback.rs` using cryptographically verified
  evidence instead of raw headers.
- Enable RFC 8058 one-click `List-Unsubscribe-Post`
  (`crates/mail-mime/src/mime.rs`) **only** when a verified DKIM signature
  covers both `List-Unsubscribe` and `List-Unsubscribe-Post`. Otherwise keep
  the current manual web link / `mailto:` draft fallback.

### DNS privacy note

Per-sender DNS lookups reveal to the configured DNS resolver/ISP which domains
mail the user. Mitigations in Phase 1:

- Verify at ingest/first-check time and cache `(domain, selector)` public keys
  and `_dmarc.<domain>` records locally with TTL bounds.
- Do not re-query DNS every time a message is reopened.
- Use the OS resolver, so lookups go wherever the user's system DNS
  configuration already sends them (including VPN and encrypted DNS
  profiles) rather than to a resolver ThreeStrands picks.
- Gate automatic lookups behind **Verify Sender Signatures**
  (2026-12-22): by default only known senders' aligned signatures are
  queried, so merely opening a stranger's mail reveals nothing to
  their chosen DNS name; explicit checks (button, unsubscribe) still
  run in full. Automatic S/MIME chain evaluation fetches nothing in
  any mode. The setting itself stays on this device.
- Leave room for a future optional DNS-over-HTTPS (DoH) resolver if
  stricter resolver privacy is requested.

## Phase 1B — Inbound S/MIME verification and opaque-signed rendering

### Detection and raw byte retrieval

- Detect S/MIME candidates strictly from the **root** MIME entity:
  - Outermost `multipart/signed` with `protocol="application/pkcs7-signature"`
    or `application/x-pkcs7-signature`.
  - Outermost `application/pkcs7-mime` or `application/x-pkcs7-mime` with
    `smime-type=signed-data`, or heuristic CMS `SignedData` inspection when
    `smime-type` is omitted.
- **IMAP:** Read raw wire bytes directly from the existing body cache
  (`src-tauri/src/provider/imap/provider/body_fetch.rs`).
- **Gmail:** `format=full` cannot unwrap an opaque-signed message, and
  one is unreadable until unwrapped, so — a deliberate deviation from
  the lazy-on-open fetch above — sync fetches `MailFetch::raw_message(id)`
  once at ingest when a fetched message's payload root is
  `application/(x-)pkcs7-mime` with `smime-type=signed-data` (or no
  `smime-type`), unwraps it, and keeps Gmail's id, threadId, labelIds,
  internalDate, and snippet on the unwrapped copy. There is no raw-byte
  cache table: the unwrapped payload is what gets stored (marked
  `smimeUnwrapped`), and a later sync keeps that stored payload
  instead of raw-fetching the same message twice. A raw-fetch or
  unwrap failure keeps the `format=full` copy. Signature verification
  itself stays lazy (Trust section / open), reading raw bytes then;
  for already-unwrapped-under-`smimeUnwrapped` mail the payload root
  is the inner message, so the stored marker — not the root type — is
  what identifies it as opaque-signed.

### CMS parsing and signature verification (`src-tauri/src/smime/`)

- **Detached `multipart/signed`:** Slice the exact raw wire bytes of child
  part 1 using the outer MIME boundary without re-encoding or normalizing line
  endings (RFC 1847 / RFC 8551), and decode the detached CMS `SignedData` from
  part 2 (`smime.p7s`).
- **Opaque `signed-data`:** Parse CMS `SignedData`, extract
  `encapContentInfo.eContent`, and pass the inner MIME bytes through the
  existing `rfc822::to_raw_message` and `mime::normalize` pipeline (enforcing
  `MAX_MIME_DEPTH`, `MAX_MIME_PARTS`, and `MAX_DECODED_BODY_BYTES`) so bodies,
  inline CID images, and attachments render normally through `SafeMessage`.
- **Cryptographic verification:** Verify `SignerInfo` message digest and
  signature across `RSASSA-PKCS1-v1_5`, `RSASSA-PSS`, `ECDSA` (P-256 / P-384),
  and `Ed25519`. Extract the signer leaf certificate, embedded intermediate
  certificates, digest/signature algorithm metadata, and optional `signingTime`
  attribute (informational only — never used to override current-time expiry).

### OS trust store verification (`src-tauri/src/smime/trust/`)

Define a platform-neutral `SmimeTrustVerifier` trait returning typed outcomes:

- `Trusted`
- `Expired` (strict current-time check)
- `UntrustedIssuer`
- `Revoked`
- `EmailMismatch`
- `InvalidSignature`
- `WeakAlgorithm`
- `Malformed`

Platform backends (desktop first):

- **macOS:** `Security.framework`: the public
  `SecPolicyCreateWithProperties(kSecPolicyAppleSMIME)` policy,
  `SecTrustCreateWithCertificates` passing embedded CMS intermediates,
  `SecTrustEvaluateWithError`, current-time evaluation, and OS default
  revocation. Uses `security-framework`, `security-framework-sys`, and
  `core-foundation`, which were already in `src-tauri/Cargo.lock`.
- **Windows:** Win32 CryptoAPI via the already-pinned `windows = "=0.62.2"`
  crate (enable `Win32_Security_Cryptography`): load embedded CMS intermediates
  into an in-memory `CERT_STORE_PROV_MEMORY` store, call
  `CertGetCertificateChain` with `szOID_PKIX_KP_EMAIL_PROTECTION` and OS
  default revocation, and verify via
  `CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE)`. Revocation is
  checked on the chain excluding the root and soft-fails when the status is
  unknown or offline.
- **Linux:** Load the p11-kit email-protection bundle
  (`/etc/pki/ca-trust/extracted/pem/email-ca-bundle.pem` or
  `/etc/ca-certificates/extracted/email-ca-bundle.pem`). Where neither exists
  (Debian, Ubuntu), fall back to the TLS roots from `rustls-native-certs`.
  Validate the path in Rust with `rustls-webpki` (`smime/trust/pathval.rs`),
  with strict current-time validity and `rfc822Name` SAN matching. Known
  limits:
  - Revocation is not checked.
  - The chain EKU check is `required_if_present`: an intermediate without an
    EKU extension passes. The shared policy layer still requires Email
    Protection (`1.3.6.1.5.5.7.3.4`) on the leaf.
  - `rfc822Name` name constraints, which webpki cannot evaluate, fail closed
    as an untrusted issuer.
- **Android (future follow-up):** Add a JNI/Kotlin helper in
  `NativeServices.kt` validating against `AndroidCAStore` via PKIX
  `CertPathValidator` plus explicit Email Protection EKU and SAN checks.

### Persistence, certificate harvesting, and attachments

- Persist the verification outcome and certificate metadata (`subject`,
  `san_emails`, `issuer`, `not_before`, `not_after`, `sha256_fingerprint`,
  `algorithm`, `verified_at`). Automatic (offline) evaluation persists
  only `Trusted`; every other automatic outcome stays transient so an
  explicit check can still run with network access.
- Harvest the leaf certificate of each trusted signer into a
  `smime_certificates` table keyed by `(account_id, email,
  sha256_fingerprint)`, so Phase 3 encryption has recipient certificates ready.
  Only a message whose overall S/MIME status is trusted contributes, and only a
  certificate with an `rfc822Name` SAN matching the `From:` address (a
  subject-name-only match verifies but is not harvested). The policy
  is the [Sender certificate harvest](#decisions) decision: per account, at
  most 8 per address (the least recently seen is dropped), kept after the
  source message is deleted, deleted once expired by the periodic storage
  maintenance, purged with the account, and never exported or synced.
- Hide the processed detached `smime.p7s` signature part from the ordinary
  downloadable attachments tray while exposing certificate inspection from the
  Trust UI.

### UI integration

Affected files: `src/domain/contacts.ts`, `src/senderSignals.ts`,
`src/SenderSections.tsx`, `src/MessageCard.tsx`.

Reuse shared design primitives from `DESIGN.md` (`Modal`,
`ContextSectionHeader`, `ContextRow`, `ICON_SIZE`, and `src/styles/tokens.css`).
Extend `MessageTrust` with an optional `smime` verification struct and surface
outcomes in `trustReport`:

| Status | Presentation |
| --- | --- |
| `Trusted` | Verified row in Trust section ("S/MIME verified", issuer CA + signer email), subtle badge in reader header, and **View certificate** modal (subject, SAN emails, issuer CA, validity dates, SHA-256 fingerprint, algorithm). |
| `Expired` | Warning ("Expired certificate") showing the expiry date. |
| `UntrustedIssuer` / `Revoked` / `EmailMismatch` / `WeakAlgorithm` | Warning with the specific reason. |
| `InvalidSignature` | `strong: true` warning at the top of the message ("S/MIME signature invalid"). |

## Future phases

### Phase 2 — Outbound S/MIME signing

Implemented 2026-12-22 on macOS, Windows, and Linux (epic
`threestrands-9b9`).

- **Signing core (`src-tauri/src/smime/sign.rs`):** builds a detached CMS
  `SignedData` (v1, `issuerAndSerialNumber`, signed attributes contentType,
  signingTime, messageDigest, smimeCapabilities) from the `cms`/`x509-cert`
  types, with the `cms` `builder` feature still off. `wrap_signed` turns the
  message `build_mime` produces into `multipart/signed`
  (`protocol="application/pkcs7-signature"`, `micalg=sha-256` or `sha-384`),
  moving the content headers into the signed entity and re-encoding text as
  quoted-printable so the signed bytes survive 7-bit transport. RSA (≥ 2048
  bits) signs PKCS#1 v1.5 with SHA-256; ECDSA P-256 and P-384 sign with
  SHA-256 and SHA-384. On macOS and Windows, private keys never leave the OS
  store.
- **Choosing a certificate:** an identity can sign as an address when its
  leaf would pass the inbound policy for that sender, with the address in an
  `rfc822Name` SAN (no subject `emailAddress` fallback). The certificate
  expiring last is used unless the user pins one.
- **macOS (`smime/identity/macos.rs`):** Keychain identities, chain from
  `SecTrust` with the root dropped (no network fetch; falls back to the leaf
  alone), signing with `SecKey::create_signature`.
- **Windows (`smime/identity/windows.rs`):** the current-user `MY` store,
  chain from `CertGetCertificateChain`, NCrypt keys only, signing with
  `NCryptSignHash`. A key that needs a PIN or consent to open is still
  offered and prompts at signing time.
- **Linux (`smime/pkcs12.rs`, `smime/identity/app_store.rs`):** Linux has
  no system store that holds private keys, so the user imports a `.p12` or
  `.pfx` file under Sending Addresses. The file must carry a MAC and use
  PBES2 (PBKDF2 with AES-CBC), the OpenSSL 3 default; files with legacy 3DES
  or RC2 encryption are refused with a hint to export them again with
  AES-256. The leaf must pass the signing policy for one of its addresses.
  The chain and the decrypted PKCS#8 key are kept together in the Secret
  Service (keychain domain `smime-signing`, at most 16 certificates), and
  ThreeStrands signs in software. Removing a certificate clears any pin on
  it, and deleting a profile deletes the stored keys. The parser and store
  build on every platform for tests; only the store wiring and the file
  picker are Linux-only.
- **When signing happens:** at Send or Schedule, on a blocking thread with no
  database or accounts lock held, since the OS may prompt. Server-draft
  copies are never signed. If signing was requested and fails, the send
  fails with a clear error and the draft stays; it never falls back to
  unsigned. A signed message over the 24 MB local limit is refused.
- **Settings and Compose:** per sending address, Sign by Default (off by
  default) and a certificate picker when several match, under Sending
  Addresses. The Compose Sign toggle appears only when the From address has a
  certificate or the draft already asks to sign, and its choice is stored as
  `Draft.sign`.
- **Settings transfer:** exports only the per-address preference (sign by
  default, pinned fingerprint), never keys or certificates.
- **Known gaps:** recipients' clients may save the user's certificate and
  reply encrypted, which ThreeStrands can't open until Phase 3 (the settings
  note says so). Scheduling does not yet warn when the certificate expires
  before the send time. Windows signing has not run on Windows, and Linux
  signing has not run on Linux (no Linux build in this VM).

### Phase 3 — S/MIME decryption and encryption

- **Inbound decryption:** Detect outermost
  `application/(x-)pkcs7-mime; smime-type=enveloped-data` (or
  `authEnvelopedData`). Match CMS `RecipientInfo` (`KeyTransRecipientInfo`
  RSA-OAEP / PKCS#1 v1.5, `KeyAgreeRecipientInfo` ECDH) against OS identities
  and decrypt via OS key APIs (`SecKeyCreateDecryptedData` / `NCryptDecrypt`).
  Support `AES-128/256-GCM` (`AuthEnvelopedData`) and `AES-128/256-CBC`
  (`EnvelopedData`). If the decrypted payload is itself signed, run Phase 1B
  verification on it ("Signed and encrypted").
- **In-memory-only decryption (hard invariant):** Decrypt message bodies and
  attachments on demand **in memory only**. Never write decrypted plaintext to
  SQLite, FTS search indexes, caches, logs, or replicated sync.
- **Hard exclusion from AI features (hard invariant):** Exclude encrypted mail
  from every AI pipeline (`ai::requests`, Brief, Thread Chat, Inbox Assistants,
  contact enrichment, task/meeting suggestions). Do not send decrypted plaintext
  or encrypted envelopes to remote AI providers.
- **Outbound encryption:** Resolve recipient certificates from (a) OS
  certificate stores (macOS Keychain / Windows `"AddressBook"`), (b) verified
  certs harvested during Phase 1B, and (c) manually imported `.cer` / `.pem` /
  `.p7b`. Sign-then-encrypt (RFC 8551) to all recipients plus the sender's own
  cert (so Sent mail stays readable). Handle `Bcc:` safely via per-recipient
  envelopes or an explicit warning before sending, since a shared CMS
  `RecipientInfos` block exposes recipient certificate identifiers. Add a
  Compose lock toggle showing per-recipient certificate readiness.

## Dependencies and supply chain

### Phase 1 crates (Stage 0 outcome)

Approved by the developer on 2026-12-21 and added to `src-tauri/Cargo.toml`
with verification-only features (no `builder`, encryption, or key
generation):

| Crate | Locked version | Notes |
| --- | --- | --- |
| `cms` | `=0.3.0-rc.2` | No stable release on the `der 0.8` stack (0.2.x uses `der 0.7`). Pinned exactly; re-vet every bump and move to 0.3.0 when it ships. |
| `x509-cert` | `0.3.1` | 0.3.2 (2026-12-16) was under the 7-day release age; a later `cargo update` may take it once eligible. |
| `rsa` | `0.10.0` | `std` + `encoding`; no open RustSec advisory at lock time. |
| `p256`, `p384` | `0.14.0` | `ecdsa` + `std`. |
| `ed25519-dalek` | `3.0.0` | Already locked through `threestrands-sync-envelope`; now a direct dependency. |

They lock 25 new crates and move `ctutils` 0.4.7 → 0.4.9 (required by
`crypto-bigint 0.7.12`). None was covered by an imported audit, so each is a
`safe-to-deploy` **exemption** in `src-tauri/supply-chain/config.toml`, not a
certification: `base16ct 1.0.0`, `cms 0.3.0-rc.2`, `crypto-bigint 0.7.12`,
`crypto-primes 0.7.2`, `ctutils 0.4.9`, `der_derive 0.8.0`, `ecdsa 0.17.1`,
`elliptic-curve 0.14.3`, `ff 0.14.0`, `flagset 0.4.7`, `group 0.14.0`,
`p256 0.14.0`, `p384 0.14.0`, `pem-rfc7468 1.0.0`, `pkcs1 0.8.0`,
`primefield 0.14.0`, `primeorder 0.14.0`, `rfc6979 0.6.0`, `rsa 0.10.0`,
`sec1 0.8.1`, `serdect 0.4.3`, `tls_codec 0.4.2`, `tls_codec_derive 0.4.2`,
`wnaf 0.14.1`, `x509-cert 0.3.1`, `zeroize_derive 1.5.0`. (`tls_codec*` and
`serdect` are locked through optional features that are off and are not
compiled, but `cargo vet` still counts them.) Review effort per
`cargo vet suggest` is about 152k lines, dominated by `crypto-bigint`
(54.7k).

Later stages reuse crates already in `src-tauri/Cargo.lock` without lockfile
changes: `der`, `spki`, `const-oid`, `sha1`, `sha2`, `x509-parser`, and
`windows = "=0.62.2"`. Stage 2 enables the `Win32_NetworkManagement_Dns`
feature and Stage 3 `Win32_Security_Cryptography`; feature flags on the
pinned `windows` crate add no crates.

Stage 3's OS trust backends declare crates that were already compiled into
each platform's build with the same features, so `Cargo.lock` gained only
dependency-list lines on the `threestrands` entry (developer approval
2026-12-21):

| Crate | Targets | Used by |
| --- | --- | --- |
| `security-framework` 3, `security-framework-sys` 2, `core-foundation` 0.10 | macOS | `smime/trust/macos.rs` (Security.framework trust evaluation; already in the tree through `keyring` and `rustls-platform-verifier`) |
| `rustls-webpki` 0.103 (`std`, `ring`), `rustls-pki-types` 1 (`std`) | all | `smime/trust/pathval.rs` (X.509 path validation; compiled everywhere so its tests run on every platform; already in the tree through `rustls`) |
| `rustls-native-certs` 0.8 | Linux | `smime/trust/linux.rs` (system roots; already in the tree through `rustls-platform-verifier`) |

### Phase 2 crates (Linux signing)

Approved by the developer on 2026-12-22, without `des`, as Linux target
dependencies repeated under `[dev-dependencies]` so the PKCS#12 parser's
tests run on every platform:

| Crate | Locked version | Notes |
| --- | --- | --- |
| `pkcs12` | `=0.2.0-rc.0` | `kdf` only (PFX and SafeBag types, PKCS#12 MAC key derivation). Pinned exactly like `cms`; re-vet every bump. |
| `pkcs5` | `0.8.1` | `alloc` only: PBES2 parameter types. Its `pbes2` feature would add `aes-gcm`, `ctr`, `ghash`, `polyval`, `scrypt`, and `salsa20` (about 25k lines to review), so decryption is ours. |
| `pbkdf2` | `0.13.0` | `hmac` only. |

`aes` 0.9 and `cbc` 0.2 are declared directly but were already compiled into
the Linux build through `keyring`'s Secret Service store, and `p256`/`p384`
gain the `pkcs8` feature; neither adds a crate. The three new crates are
`safe-to-deploy` exemptions; review effort is about 7.5k lines. `des` 0.9.0
(1.3k lines) was declined, so legacy 3DES files are refused.

DKIM verification and DNS lookups add no crates (see
[Decisions](#decisions)); `mail-auth` and `hickory-resolver` were evaluated and
rejected.

### Supply-chain gate

Before adding any dependency or dispatching implementation subtasks:

1. Run `pnpm supply-chain` (`cargo vet`, `cargo deny`, and the 7-day release
   age check).
2. Never add `cargo vet` exemptions/certifications, ignore advisories, relax
   `pnpm-workspace.yaml`, or add release-age exclusions without explicit
   developer approval.
3. Name every unvetted package and exact version for developer review.

## Verification plan

- **Rust unit and integration tests:** Use `rcgen` (already in `src-tauri`
  `[dev-dependencies]`) to generate real CA, intermediate, and leaf fixtures
  covering:
  - Valid trusted chains (detached `multipart/signed` and opaque
    `signed-data`).
  - Expired certificates (must report **"Expired certificate"** even when
    `signingTime` / `Date:` is in the past).
  - Wrong EKU (TLS server cert rejected for Email Protection).
  - SAN `rfc822Name` mismatch against `From:`.
  - Tampered body or headers (invalid signature).
  - Nested non-root signed part inside unsigned `multipart/mixed` (must not
    verify the message).
  - Opaque `signed-data` unwrapping and rendering (body, inline CID, and
    attachments within MIME depth/part/byte limits).
  - Malformed ASN.1 / DER / CMS and weak algorithm (MD5, `< 2048`-bit RSA,
    SHA-1 flagging) boundary refusals with no panics.
  - DKIM canonicalization (`relaxed`/`simple`), body-hash pre-check skipping
    DNS on mismatch, aligned pass (proving DMARC pass), unaligned third-party
    signer (neutral, not DMARC fail), bad signature warning, DNS unavailable,
    persisted verdict surviving simulated key rotation, and RFC 8058 header
    coverage check — driven by a mock DNS resolver.
- **Frontend unit tests:** Extend `src/senderSignals.test.ts`,
  `src/MessageCard.test.tsx`, and `src/ContextPanel.test.tsx`.
- **Browser tests:** When Phase 1 UI lands, run affected Playwright specs for
  reading and Trust panel workflows.
- **Formatting and full suite:** Run `cargo fmt --all`,
  `cargo fmt --all --manifest-path src-tauri/Cargo.toml`, and every `validate`
  command in `agents.toml` before landing.

## Stage breakdown for Phase 1

1. **Stage 0 — Supply-chain spike (done 2026-12-21):** Checked `cms`,
   `x509-cert`, `rsa`, `p256`, `p384`, and DNS/DKIM crate candidates against
   `pnpm supply-chain`; the developer approved the S/MIME crates and chose OS
   resolvers plus an in-house DKIM verifier. Manifest, lockfile, and `cargo vet`
   exemptions are committed (see
   [Phase 1 crates](#phase-1-crates-stage-0-outcome)).
2. **Stage 1 — Raw RFC 5322 retrieval and caching (done 2026-12-21):** Add
   `MailFetch::raw_message` (Gmail `format=raw` with quota accounting) as
   shared raw-byte access across IMAP (`body_fetch.rs`) and Gmail.
3. **Stage 2 — Client-side DKIM and DKIM-aligned DMARC (done 2026-12-21):**
   Implement RFC 6376 verification, TTL-cached DNS TXT resolution through per-platform OS
   resolver shims (macOS, Windows, Linux) and a bounds-checked TXT answer
   parser, SQLite verdict persistence,
   `AuthenticationVerdicts` population, and RFC 8058 one-click unsubscribe
   integration.
4. **Stage 3 — S/MIME CMS `SignedData` verifier and OS trust backends (done
   2026-12-21; Windows and Linux backends are compile-checked only, not yet
   run on those platforms):**
   Implement detached and opaque CMS parsing/verification, opaque-signed MIME
   unwrapping, and desktop OS trust verifiers (macOS, Windows, Linux).
5. **Stage 4 — Trust UI, attachment handling, and docs (done 2026-12-21):** Wire `MessageTrust`
   with S/MIME state, add Trust section rows, reader badge, and **View
   certificate** modal, suppress processed `smime.p7s` from the download tray,
   and update [mail-safety-invariants.md](mail-safety-invariants.md).
6. **Follow-ups (done 2026-12-21):** Trusted S/MIME signatures authenticate
   delivery confirmations, and trusted signers' certificates are harvested
   into `smime_certificates` (see [Decisions](#decisions)).

### Known limits after Phase 1

- Mail synced before Stage 4 keeps the form it was stored in: an
  opaque-signed message ingested earlier stays wrapped.
- A Gmail opaque-signed message that fails to unwrap at ingest is fetched raw
  again each time it is re-ingested.
- Windows and Linux trust backends have only been compile-checked and unit
  tested; they have not been run against real mail on those platforms.

# Settings and account-list transfer

ThreeStrands moves configuration between desktop installations with a
password-encrypted settings bundle. This transfer includes a richer saved
address book than [CSV/vCard interchange](address-book.md#csv-and-vcard-interchange),
whose standard contact files are unencrypted.

## Included data

Current exports contain:

- appearance, reading, remote-image, selected-account, and non-secret AI
  preferences from the typed allowlist in `src/userPreferences.ts` (plus
  optional `writing_profiles` when non-empty);
- availability preferences and calendar colors;
- availability profiles, each account's default profile, and meeting type
  profiles (omitted when empty/default-only, so such an export still imports
  into builds before 0.182.0);
- account email addresses, provider identifiers, sender names, nicknames,
  colors, order, and non-secret IMAP settings (`imap`, `imap_label_bindings`,
  `gmail_imap_converted`), including each IMAP account's `authMethod`
  (`password`, omitted when it is the default, or `microsoft_oauth` for an
  Outlook.com / Microsoft 365 account that signs in through Microsoft
  Entra);
- local Split Inbox definitions (including `label_bindings`) and reusable
  snippets;
- signatures and signature defaults (`signatures`, optional for earlier exports);
- saved contact profiles, ordered linked addresses, photos, favorites, birthdays,
  and Keep in Touch settings;
- named contact groups and their membership, with an optional color and
  icon per group (omitted while unset, so an unstyled group still imports
  into builds before 0.216.0);
- muted senders (an address, or everyone at a domain, per account);
- blocked senders (an address per account, with when its mail last arrived),
  in a separate `blockedSenders` field that is left out when nothing is
  blocked, so such an export still imports into builds before blocks;
- calendar accounts (address, provider, order, selected calendars, and
  availability calendars) in a `calendarAccounts` field that is left out
  when there are none, so such an export still imports into builds before
  calendar accounts;
- S/MIME signing preferences per sending identity (sign by default and
  the pinned certificate fingerprint) in a `signingPreferences` field
  that is left out when none are set, so such an export still imports
  into builds before signing — never keys or certificates, which stay
  in the OS key store; and
- the local mail-retention preference.

The import replaces preferences, Split Inboxes, snippets, and saved contacts.
It replaces signatures, groups, muted senders, blocked senders, and signing
preferences when the bundle includes them; an earlier bundle without those
fields preserves the destination's signatures, groups (before 0.79.0), muted
senders (before 0.122.0), blocked senders (before blocks, or when the
exporting device had none), or signing preferences (before signing, or when
the exporting device had none set). The device-local record of which messages
a rule already acted on is never exported.

Account import uses a two-step preview (`preview_settings_import` followed by
`apply_settings_import(notHere)` or `cancel_settings_import`). Account metadata
merges by email address: an already connected account keeps its connection
status, accounts kept for setup on this device are created with `needs_reauth`
("Connect on this device"), and accounts the user places in `notHere` are
imported with `on_this_device = false` (available from another device) instead
of asking to reconnect here. Calendar accounts merge by address the same
way: an already connected one keeps its connection, a new one is created
with `needs_reauth` under Calendar Accounts, and the selected and
availability calendars from the file are written only to a new row or one
that has not chosen calendars yet. An export from before calendar
accounts leaves this device's calendar accounts and selections untouched.

In Settings → Mail Accounts, an **Account nickname** such as “Work” or
“Personal” labels the account and supplies its icon's initial. Nicknames are
private to ThreeStrands and sync with the account catalog. **Sender name**
continues to control the name on outgoing mail. Clearing a nickname restores
the sender-name or email fallback.

## Excluded data and trust boundary

Exports never contain:

- Google or Microsoft OAuth access or refresh tokens, IMAP/SMTP passwords,
  AI API keys, or other OS-keychain values;
- device-local Microsoft Entra client registrations (`microsoft_oauth_clients`)
  and the per-account OAuth client binding (`oauth_client_id`): an imported
  Microsoft OAuth IMAP account keeps its `authMethod` and arrives with
  `needs_reauth`, and reconnecting on the new device picks (or imports) the
  Entra client there;
- cached messages, attachments, search indexes, or correspondence history;
- unsaved mail-derived contact suggestions, co-recipient ranking evidence, or the
  device's “never suggest” list;
- notes, note attachments, or conversation snooze schedules;
- drafts, queued sends, sender delivery-pattern confirmations, or pending
  provider mutations;
- tasks, goals, sync credentials, or device enrollment keys;
- crash reports, logs, telemetry identifiers, or transient window/layout state.

The React layer supplies only typed preferences. The trusted Tauri layer reads
native metadata from SQLite, encrypts and writes the bundle, decrypts imports,
validates every field, and applies native data transactionally. It never reads
or writes the keychain during transfer.

## Format and compatibility

Current exports use version **5**, with the JSON envelope marker
`threestrands-settings` and base64-encoded salt, nonce, and ciphertext. Imports
continue to accept versions 1–4 with compatibility defaults and migrations.
New exports use the `.threestrands-settings` extension and default to
`settings.threestrands-settings`.

XChaCha20-Poly1305 encrypts the payload. Argon2id derives the 256-bit key from
the password and a random 128-bit salt. Authentication failure is reported as
an incorrect password or damaged file without applying an import. Unknown
fields, unsupported values or versions, invalid limits, and oversized files
are rejected before SQLite changes.

Under the same format version, removing a field, adding a required field, or
changing a field's meaning requires a backward-compatible default or migration.
Give added fields defaults so earlier exports still import. If compatibility
cannot be preserved under the existing version, bump the format version
intentionally and continue to import earlier versions. Cover every schema
change with a regression test that imports an export from the preceding schema.

Availability preferences include `minimumNoticeMinutes`, with a range of
0 to 10,080 minutes. Earlier exports get the default of 60 minutes. The
nested availability object ignores unknown keys when read by earlier builds.

Availability preferences also include `meetingBreakMinutes`, with a range of
0 to 120 minutes defaulting to `0`, and `maxMeetingsPerDay`, with a range of
0 to 20 defaulting to `0` (no limit). Earlier exports get both defaults.
Generated meeting times keep the break free beside other meetings and offer
no times on a day already holding the daily limit; checking an exact
proposed time never applies either setting.

Optional v5 fields include `aiFastModel` (0.53), `emailMinimumFontSize`
(0.56, defaulting to `0`), birthdays and Keep in Touch (0.67), calendar colors
(0.73), contact groups (0.79), account `nickname` (0.102.0), `emailZoom`
(0.163, defaulting to `100`), `emailTextColors` (0.165, defaulting to
`contrast`), writing profiles (0.171.0), availability profiles and meeting type
profiles, IMAP settings/label bindings (including optional
`attachmentDownloadMode`, defaulting to `automatic` and omitted when default
so exports stay compatible with earlier builds), `showStarredInbox`, reading/snooze
toggles (`markReadOnArchive`, `markReadOnOpen`, `markReadOnTrash`,
`markReadOnSnooze`, `snoozeReturnsUnread`, `afterTriage`), and AI toggles
(`proactiveBriefs`, `threadChat`, `meetingAssistance`), calendar
accounts, and contact group `color` and `icon` (0.216.0). Frozen fixtures under
`src-tauri/tests/fixtures/settings-transfer/` (`v5-0.101`, `v5-0.121`,
`v5-0.132`, `v5-0.140`, `v5-0.170`, `v5-0.181`, `v5-0.211`, `v5-0.214`,
`v5-0.215`, and `v5-0.216`)
cover preceding schemas alongside v1–v4 fixtures. CSV/vCard interchange, profile merging,
and device-local suggestion suppression in 0.83.0 do not change this
encrypted format.

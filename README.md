# ThreeStrands

ThreeStrands is a keyboard-first, local-first desktop email client for people
who spend much of their day in email. It brings three strands of work together
in one app (**Mail**, **Schedule**, and **Notes**) tied together by **Tasks**
and **Today**, so follow-ups, decisions, and scheduling stay beside the
conversation instead of slipping between apps.

ThreeStrands is free to download and use for personal and internal business use.
It connects directly to your providers: there is no ThreeStrands account or
server, sign-in credentials stay in your operating system's credential store, and
your messages and search index stay on your computer.

**Website and docs:** [www.threestrands.app](https://www.threestrands.app)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/src/assets/screenshots/dark/inbox-1440.webp">
  <img alt="The ThreeStrands inbox, shown with a fictional sample mailbox." src="site/src/assets/screenshots/light/inbox-1440.webp">
</picture>

> **Early release.** Only the macOS app is used and tested regularly right now.
> Windows and Linux builds are experimental.

## Mail, schedule, and notes — tied together by tasks

- **Mail.** Every common action has a shortcut, and a command palette (⌘K) has
  the rest. Triage in batches with undo, split newsletters and other high-volume
  mail into their own tabs, schedule messages with **Send Later**, and search
  all your mail locally, even offline. Actions you take offline sync when you
  reconnect.
- **Schedule (Calendar).** See your day or week from Google Calendar or Microsoft Calendar next to
  your mail, answer invitations, and use Find Times to put open slots based on
  your working hours into a reply. You can even start with only a calendar
  and add mail later.
- **Notes.** Take Markdown notes linked to conversations, meetings, tasks, and
  contacts, with a Daily Note right beside your schedule in **Today**.
- **Tasks & Today.** Turn a conversation, promise, or meeting note into an
  action, a follow-up, or a waiting-for, and link it to a quarterly or yearly
  goal. A linked waiting-for task completes on its own when the reply arrives.

Around those core workflows, ThreeStrands also includes:

- **Meeting Recording (macOS)** for recording microphone and system audio,
  on-device or optional cloud transcription, and summaries into notes.
- **Inbox Assistants** for reviewing aging reads, handled threads, and
  unanswered sent mail (proposals only; nothing archives or sends automatically).
- **Contacts** with groups, birthdays, Keep in Touch reminders, CSV/vCard
  import and export, and optional read-only Mac Contacts on macOS.
- **Files** for browsing every attachment you've sent or received or attached to
  a note.
- **Trust checks & S/MIME**, run on your computer, to explain suspicious
  senders, links, and attachments, verify DKIM/S/MIME signatures, and sign
  outgoing mail.
- **App Profiles** to keep work and personal accounts, calendars, local
  databases, and AI settings isolated on the same computer.
- **Optional AI & Connected Assistants (MCP)** for briefs, reply drafts, thread
  chat, draft review, and local AI assistant integrations. AI starts off until
  you add your own provider and API key, with no ThreeStrands server in between.

See the [help guides](https://www.threestrands.app/docs/index.html) and
[compatibility and limitations](https://www.threestrands.app/docs/compatibility.html)
for current behavior and setup instructions.

## Supported accounts

- **Work Gmail:** via your organization's Google Workspace OAuth setup.
- **Personal Gmail:** with a Google App Password (requires 2-Step Verification).
- **IMAP/SMTP:** including Fastmail and iCloud (with app passwords), Proton Mail
  through Proton Mail Bridge, and custom servers.
- **Google Calendar:** connects separately using ThreeStrands' built-in Google
  sign-in (personal or work) or an optional Workspace setup.
- **Outlook.com / Microsoft 365:** via IMAP/SMTP with Microsoft OAuth2
  (`XOAUTH2` / `OAUTHBEARER`), using ThreeStrands' built-in Microsoft sign-in
  or your organization's Microsoft Entra app registration (with optional custom
  server settings). Exchange On-Premises servers without OAuth/IMAP are not
  covered by this flow.
- **Microsoft Graph Calendar:** connects separately from mail under its own
  OAuth grant (`Calendars.ReadWrite`), reusing ThreeStrands' built-in
  Microsoft sign-in or a saved organization Entra client for Outlook.com /
  Microsoft 365 calendars.

## Install

Download the latest desktop installer from
[GitHub Releases](https://github.com/oa-labs/ThreeStrands/releases/latest):

- **macOS (10.15+):** signed and notarized `.dmg` for Apple Silicon (`aarch64`)
  or Intel (`x64`).
- **Windows (experimental, x86-64):** `.exe` installer (when included in a
  release).
- **Linux (experimental, x86-64):** `.deb`, `.rpm`, or `.AppImage` package.
- **Android (Notes & Tasks companion, Android 9+ ARM64):** currently built from
  source; prebuilt releases are not yet published on GitHub Releases. See
  [`docs/android.md`](docs/android.md) and [`DEVELOPERS.md`](DEVELOPERS.md).

See the [account setup guide](https://www.threestrands.app/docs/getting-started.html#connect-gmail)
for first-time setup instructions.

## Product principles

1. Every common action is available from the keyboard.
2. The interface responds immediately, including on unreliable connections.
3. Users can see and control what is synchronized or sent to optional services.
4. Provider-specific behavior is isolated behind a tested capability contract.
5. The desktop client connects directly to mail providers and requires no
   project-operated backend. Optional, end-to-end encrypted cross-device sync
   replicates application-owned workflow data through storage the user
   chooses.

Cross-device sync is described in
[`docs/cross-device-sync.md`](docs/cross-device-sync.md). It never carries
mail, provider credentials, or AI keys.

## Building from source

To build ThreeStrands yourself or contribute, see [`DEVELOPERS.md`](DEVELOPERS.md).

## Security

To report a security vulnerability privately, email **info@threestrands.app**
instead of opening a public GitHub issue. See [`SECURITY.md`](SECURITY.md).

## Independent implementation

ThreeStrands uses its own name, visual identity, product language, and
implementation. It learns from established interaction patterns across the
email category without copying proprietary code, assets, or trademarks.

## License

Copyright © 2026 OpenArc LLC. ThreeStrands is free to download and use for
personal and internal business use, and source available under the
[PolyForm Perimeter License 1.0.1](LICENSE).

You can inspect, build, use, and modify the software for permitted purposes,
including personal and internal business use. Copying and redistribution are
allowed subject to the license's conditions, including keeping the license and
required notices. Providing others with a competing product built from this
software is prohibited, even if that product is free.

The source is available so you can inspect how ThreeStrands handles your mail
and credentials. This is a source-available license with a noncompete restriction,
rather than an open-source license. The full text in [LICENSE](LICENSE) controls;
third-party dependencies remain subject to their own licenses. OpenArc LLC may
offer separate licenses for uses outside these terms — contact
[info@threestrands.app](mailto:info@threestrands.app).

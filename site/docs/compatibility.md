---
title: Compatibility and Limitations
nav: Compatibility
summary: Check mail, calendar, platform, recording, Android, offline, and delivery support before setting up.
reviewed: next
---

## Platforms {#platforms}

| Platform | Requirements and support |
| --- | --- |
| macOS | **10.15 Catalina or later** on Apple Silicon or Intel. Tested regularly. If a release lacks an Intel installer, its notes link to the latest one. Intel Macs get the changes with the next release that includes their installer. |
| Windows | Experimental **Windows 10/11** x86-64 builds with WebView2. |
| Linux | Experimental x86-64 builds with an Ubuntu 22.04 glibc baseline and an unlocked D-Bus Secret Service keyring such as GNOME Keyring or KWallet. |
| Android | [Source-built companion](android.html) for **Daily Notes**, **Notes**, and **Tasks** on ARM64, Android 9 / API 28 or later. It works offline and pairs with desktop over an **HTTPS S3** sync connector. Mail, Calendar, Contacts, AI, Meeting Recording, and opening note attachments are desktop-only. |

- **Installers.** Experimental desktop builds can be absent if a build fails. Choose a release installer from [the installation guide](getting-started.html#install-the-app).
- **Safe attachment previews** are available on macOS and Windows.
- **[Meeting Recording](meeting-recording.html)** is available on macOS. System audio plus microphone recording requires **macOS 14.4 or later**. Earlier versions capture the microphone only. Recording stops at four hours or below 2 GB of free disk space.

## Providers {#providers}

| Feature | Available connection | Limitations |
| --- | --- | --- |
| Mail | [Google Workspace Gmail](getting-started.html#google-workspace-gmail) with an organization-managed Internal OAuth app, [personal Gmail with a Google app password](getting-started.html#gmail-with-an-app-password), **Outlook.com / Microsoft 365** via IMAP/SMTP with Microsoft OAuth2 (built-in Microsoft sign-in or an organization Microsoft Entra app registration), and IMAP/SMTP with a password or app password (such as Fastmail and iCloud) | App passwords depend on Google account eligibility. [Switching Gmail to IMAP](mail-accounts.html#switch-gmail-to-imap) is per device. Exchange Online mailboxes need IMAP and Authenticated SMTP enabled (and admin consent if restricted); Exchange On-Premises without OAuth/IMAP is not covered. |
| Proton Mail | Local Proton Mail Bridge | Bridge must be running; use its credentials |
| Calendar | [Google Calendar](calendar.html#connect-google-calendar) with built-in Google sign-in when available, or a Workspace OAuth client, and [Microsoft Calendar (Outlook.com / Microsoft 365)](calendar.html#connect-microsoft-calendar) via Microsoft Graph | Separate connection from mail; Microsoft v1 omits coworker availability checks and "This and Following Events" recurring deletes; CalDAV is unavailable. |
| Contacts | Local profiles; CSV and vCard import/export; read-only **Mac Contacts** (macOS) | No ongoing Google Contacts or CardDAV synchronization |
| AI | Supported providers or a compatible custom endpoint | Optional; requires your own key and provider access |
| S/MIME signing | macOS Keychain, Windows certificate store, or a `.p12`/`.pfx` file you import on Linux | Signing and signature verification only; encrypted mail can't be opened yet. See [Signing certificates](mail-accounts.html#signing-certificates). |

IMAP support does not mean every provider's login method is supported. Check whether the provider allows password or app-password IMAP and SMTP access. Gmail via IMAP uses Gmail's conversation grouping when the server supplies it, and supports creating, renaming, and deleting native Gmail labels; general IMAP servers support folder management (**Manage Folders…**) and keyword labels where permitted, with structural edits performed on the account's **IMAP Editing Device** under Replicated Sync.

## Offline and Background Behavior {#offline-and-background-behavior}

- **Offline.** Read cached mail and search locally. Retention determines how much mail is cached. Local actions wait for a connection. Server search, new mail, sending, calendar updates, and AI each need their own connection.
- **App closed or suspended.** Polling pauses and catches up on launch or resume. New mail updates the app icon badge. The only OS notifications are macOS Meeting Recording offers.
- **Send Later.** The original computer must be awake, online, authorized, and running ThreeStrands. Review and confirm sends that missed their scheduled time.
- **Snoozed mail.** Any running, connected installation that received the encrypted snooze schedule can return the mail after checking the current provider state.

## Transfers and Address Books {#transfers-and-address-books}

- **Settings export** excludes mail, tasks, goals, notes, meeting recordings, drafts, and queued sends.
- **Replicated Sync** shares supported app data. Drafts use the mail provider, and meeting recordings stay on the recording Mac.
- **Contact CSV/vCard export** includes phone numbers and is unencrypted. It excludes photos, groups, and Keep in Touch settings.

See [Where Your Data Goes](settings-and-sync.html#where-your-data-goes) for the comparison.

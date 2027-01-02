---
title: Troubleshooting
nav: Troubleshooting
summary: Check mail, sending, drafts, calendar, and sync problems before removing data.
reviewed: next
---

## Mail Stopped Arriving {#mail-stopped-arriving}

1. Check the selected account and whether the computer is online. ThreeStrands checks for mail while running and catches up on launch or resume.
2. Check the inbox's last-check status. In **Settings → Diagnostics → Sync Health**, expand **Technical details** for the sync state, cursor, and pending changes. Give a new installation time to build its [90-day local mail cache](privacy.html#keep-mail-on-this-device).
3. If sign-in failed, reconnect through **Settings → Mail Accounts**. For Proton Mail Bridge, keep Bridge running and recheck its credentials and certificate.
4. After fixing the cause, use **Try Again** in Diagnostics for any rejected changes. **Dismiss** only clears the report.

The last successful sync should update after connecting. If mail is also missing in the provider's app, check the provider connection.

> **Note** Incoming mail updates the app icon badge. ThreeStrands doesn't send desktop notifications for it.

[Get help](get-help.html) with persistent errors before removing local data.

## Google Sign-In Fails {#google-sign-in-fails}

- **Google setup missing.** Re-import the organization’s Desktop OAuth JSON or join code on this computer, or use **Change Google Sign-in Setup…** to select the replacement your administrator provided. [Change a Gmail OAuth client](mail-accounts.html#change-a-gmail-oauth-client).
- **Google says the app is internal, access is blocked, or you chose the wrong account.** Sign in with the Workspace address the app was set up for. For an existing connection, use the same mailbox or calendar account. If that account is blocked, ask your administrator to check the project’s **Internal** audience and Workspace app access controls. If Google shows an “App is not verified” warning, confirm the project was not created as **External**. [Google Workspace setup](google-workspace.html#create-an-internal-oauth-app).
- **Browser sign-in hangs on “Waiting for Google…”.** Make sure you complete consent in the browser tab and didn’t pick the wrong Google account in a multi-account browser session. Check that VPNs or firewalls allow the local loopback callback (`http://127.0.0.1`).
- **Personal Gmail asks for an OAuth client.** Click **Use Personal Gmail** (or go back to **Add Account** and choose **Personal Gmail**). Google requires 2-Step Verification and may restrict app passwords for your account. If the mailbox is already connected through Gmail OAuth, [review the switch to IMAP](mail-accounts.html#switch-gmail-to-imap) before proceeding.
- **Calendar asks for a client or needs to reconnect.** Open **Settings → Calendar Accounts**. For Google Calendar, select the built-in Google sign-in when available, or use a Workspace OAuth client supplied by your organization that has the Google Calendar API enabled. For Microsoft Calendar, use the built-in Microsoft sign-in when available, or an organization Entra client with `Calendars.ReadWrite`. [Calendar connection options](calendar.html#connect-google-calendar).

## A Message Is Missing {#a-message-is-missing}

1. Confirm the account and choose **Clear Filters**.
2. Search all mail so you see archived messages as well as Inbox. If needed, add `in:trash`, `in:spam`, or `in:anywhere`. See [Search](search.html).
3. Stay online for a server search if the message may have aged out of the local cache. Mail-retention cleanup leaves server mail alone.
4. Check **Settings → Muted Senders → Blocked Senders** if you may have blocked the sender with **Mark Spam**.

> **Tip** If an attachment is missing from **Files**, find the message it came from. Starring a file doesn't keep a separate offline copy.

## A Message Will Not Send {#a-message-will-not-send}

Open **Outbox** from the folder menu or with <kbd>g</kbd> then <kbd>o</kbd>. Read the selected item's delivery status before choosing an action.

- Waiting for its scheduled time: keep the original computer awake, online, authorized, and running ThreeStrands.
- Missed scheduled time: review and confirm sending; another computer will not take over.
- Failed: address the reported account, network, or SMTP problem, then use the offered recovery action or return it to drafts.
- Delivery uncertain: choose **Check Sent Mail** and check your provider's Sent folder before sending a duplicate.

Finished sends move to **Sent**. See [Outbox](compose.html#outbox). Do not remove the account as a first troubleshooting step.

## A Draft Is Missing or Conflicted {#a-draft-is-missing-or-conflicted}

Check **Drafts** in ThreeStrands and at your provider. Gmail and mapped IMAP Drafts can reach other devices; an IMAP account without a mapped Drafts mailbox keeps drafts locally. Allow time for the provider to sync while online.

When a draft changed both here and elsewhere, review the composer's version choices before continuing. Keep a copy of needed text before discarding a version. See [Writing Mail](compose.html#start-a-message).

## Calendar Availability Looks Wrong {#calendar-availability-looks-wrong}

- **Calendar selection.** In **Settings → Calendar Accounts**, check **Calendars used for availability**. **Calendars shown in the sidebar** controls what you see.
- **Availability profile.** In **Settings → Availability → Profiles**, check available hours, **Account Defaults**, and **Meeting Types**. Verify the timezone and **Drive Time Buffer** under **Shared Settings**.
- **Search filters.** Check the date range and morning or afternoon filters in Find Times.

> **Warning** With **Availability unknown** or **Calendar check details**, some calendars couldn't be checked. Reconnect the named account or review permissions before relying on the times.

See [Calendar](calendar.html) for help with availability and scheduling.

## Sync Is Not Reaching Another Computer {#sync-is-not-reaching-another-computer}

1. In **Settings → Replicated Sync**, confirm each device has sync enabled, can reach the same connector, and has completed device approval. [Android](android.html) needs HTTPS with S3-compatible storage.
2. Join the existing group. If a device missed a **Protocol 4** upgrade, check whether Replicated Sync asks to reset and rejoin.
3. Check [Where Your Data Goes](settings-and-sync.html#where-your-data-goes) to see if the item syncs. Mail accounts require their own sign-in, drafts use the provider's Drafts mailbox, and appearance settings and file stars stay local.

> **Warning** Keep your local data and recovery phrase while troubleshooting. Keep the phrase and storage credentials private.

## Email Is Difficult to Read {#email-is-difficult-to-read}

Try **Email Zoom**, **Minimum Email Font Size**, and **Email Text Colors** in **Settings → Appearance**. Images are controlled separately under **Settings → Privacy**. Small text baked into an image will not change with a font setting. See [Appearance and Accessibility](appearance.html).

## AI Is Unavailable or Failing {#ai-is-unavailable-or-failing}

In **Settings → AI Features → Providers**, confirm the key is saved for your provider. Then, in **Settings & Models**, confirm the provider, model name, **Show AI In** choices, and your daily spending limit and model prices before clicking **Test Connection**. Usage or account limits at the provider can stop requests. A provider subscription and an API billing account may be different products; check the account associated with your API key.

For a custom endpoint, verify its URL and compatible model. Keep keys out of reports. See [AI Assistance](ai.html).

### Inspect AI Diagnostics {#ai-diagnostics}

1. On the affected computer, open **Settings → Diagnostics → AI Diagnostics** after a failed request or hidden suggestion in **Brief**, **Suggestions**, or **Ask About This Conversation**.
2. Find the entry and read the rejection reason, feature, provider, and model. Expand **Request details** for the request reference. **Refresh AI Diagnostics** reloads the list. **Clear AI Diagnostics** removes the entries. Older saved suggestions can predate diagnostics.
3. For a scheduling problem that needs more detail, enable **Capture Detailed AI Diagnostics** and repeat the action. For 15 minutes it collects rejected dates, times, durations, and timezones. Restarting stops capture.

> **Note** The latest 100 entries stay on this device for seven days or until cleared. Diagnostics stay out of sync and settings exports. Detailed values can include private information. Message bodies and evidence excerpts are never captured.

For additional logs, choose **Open Logs Folder** under **Application Logs**. Review and redact both logs and diagnostic values before [reporting a problem](get-help.html#report-a-problem). Include the relevant reason, provider, model, and request reference.

## Meeting Recording Is Unavailable or Missing Audio {#meeting-recording}

- **Recording is unavailable.** Meeting recording requires macOS. System audio capture requires macOS 14.4 or later.
- **Audio is missing.** Under **System Settings → Privacy & Security**, grant ThreeStrands **Microphone** and **System Audio Recording** permissions.
- **Transcription is waiting.** Download the Whisper model selected under **Settings → Meeting Recording → Transcription & Vocabulary**. **Apple On-Device** needs no download.
- **Recording stopped.** ThreeStrands stops automatically at four hours or below 2 GB of free disk space.

See [Meeting Recording](meeting-recording.html) for the full workflow.

## Installation, Keychain, and Keyring Errors {#install-and-keyring}

- **macOS Keychain prompts.** After updating or while the login keychain is locked, macOS may ask to allow ThreeStrands access to its confidential information. Choose **Always Allow** (or unlock your login keychain) rather than deleting keychain entries while troubleshooting.
- **Linux keyring unavailable.** ThreeStrands requires a running, unlocked D-Bus Secret Service keyring (such as GNOME Keyring or KWallet with Secret Service enabled). Without one, saving passwords, OAuth tokens, or API keys fails.
- **Linux AppImage won’t launch.** Mark it executable (`chmod +x`) and install FUSE (`libfuse2` / `libfuse2t64`), or run it with `--appimage-extract-and-run`.
- **Windows SmartScreen warning.** Experimental Windows installers may be unsigned; verify the download came from the official GitHub Release before proceeding.
- **Closing the window vs quitting on macOS.** When **Record Meetings** is enabled, closing the window keeps ThreeStrands running in the menu bar instead of quitting. Use **ThreeStrands → Quit ThreeStrands** (<kbd>⌘Q</kbd>) to restart cleanly.
- **`mailto:` links don’t open in ThreeStrands.** Set default apps from an installed copy (on macOS, inside **Applications**), and check that your browser hasn’t registered a webmail handler (like Gmail in Chrome) that overrides the system default.

## The App Reports a Problem {#the-app-reports-a-problem}

**Try Again** can recover a failed pane; changing conversation or mailbox may also recover it. Diagnostics can show rejected changes, unreadable messages, and local cache recovery. Read the explanation before dismissing it. For update errors, [check the installation guidance](getting-started.html#updates).

To inspect local logs for any issue (not only AI), open **Settings → Diagnostics** and click **Open Logs Folder**. You can also opt into **Save Local Crash Reports** and use **Copy Reports** to review redacted reports before sharing.

If these checks do not resolve the problem, [report it with version, platform, steps, and a redacted error](get-help.html#report-a-problem).

---
title: Troubleshooting
nav: Troubleshooting
summary: Check mail, sending, drafts, calendar, and sync problems before removing data.
reviewed: 0.220.5
---

## Mail Stopped Arriving {#mail-stopped-arriving}

1. Confirm which account is selected and whether the computer is online. ThreeStrands polls while running and catches up on launch or resume; it cannot poll while closed or suspended.
2. Check the inbox's last-check status and **Settings → Diagnostics → Sync Health** (expand **Technical details** for the sync state, cursor, and pending changes). On a new install, allow time for the initial sync; by default ThreeStrands caches the most recent **90 Days** of mail locally ([retention](privacy.html#keep-mail-on-this-device)).
3. Note that ThreeStrands does not currently send OS desktop notifications for incoming mail—unread counts appear on the app icon badge.
4. If authentication needs attention, reconnect in **Settings → Mail Accounts**. For Bridge, keep Bridge running and recheck its current credentials and certificate.
5. After fixing the cause, use **Try Again** for rejected changes in Diagnostics. **Dismiss** clears a reported problem; it does not make the server apply it.

Expect last-successful-sync status to update after a successful connection. If the provider's own app also cannot find new mail, investigate the provider connection. [Get help](get-help.html) with persistent errors instead of deleting the local database.

## Google Sign-In Fails {#google-sign-in-fails}

- **Google setup missing.** Re-import the organization’s Desktop OAuth JSON or join code on this computer, or use **Change Google Sign-in Setup…** to select the replacement your administrator provided. [Change a Gmail OAuth client](mail-accounts.html#change-a-gmail-oauth-client).
- **Google says the app is internal, access is blocked, or you chose the wrong account.** Sign in with the Workspace address the app was set up for. For an existing connection, use the same mailbox or calendar account. If that account is blocked, ask your administrator to check the project’s **Internal** audience and Workspace app access controls. If Google shows an “App is not verified” warning, confirm the project was not created as **External**. [Google Workspace setup](google-workspace.html#create-an-internal-oauth-app).
- **Browser sign-in hangs on “Waiting for Google…”.** Make sure you complete consent in the browser tab and didn’t pick the wrong Google account in a multi-account browser session. Check that VPNs or firewalls allow the local loopback callback (`http://127.0.0.1`).
- **Personal Gmail asks for an OAuth client.** Click **Use Personal Gmail** (or go back to **Add Account** and choose **Personal Gmail**). Google requires 2-Step Verification and may restrict app passwords for your account. If the mailbox is already connected through Gmail OAuth, [review the switch to IMAP](mail-accounts.html#switch-gmail-to-imap) before proceeding.
- **Calendar asks for a client or needs to reconnect.** Open **Settings → Calendar Accounts**. Select the built-in client when available, or use a client supplied by your organization that has the Google Calendar API enabled. [Calendar connection options](calendar.html#connect-google-calendar).

## A Message Is Missing {#a-message-is-missing}

Check the account selection and **Clear Filters**, review **Settings → Muted Senders → Blocked Senders** (in case a sender was blocked via **Mark Spam**), then search all mail rather than only Inbox. Archived mail is still searchable. Include `in:trash`, `in:spam`, or `in:anywhere` when appropriate. Older mail may have left the local cache, so stay online for server search results. See [Search](search.html).

If an attachment is missing from Files, find its source email first. File stars do not keep a separate offline copy. Mail-retention cleanup leaves server mail alone.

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

In **Settings → Calendar Accounts**, distinguish **Calendars shown in the sidebar** from **Calendars used for availability**. Check **Settings → Availability → Profiles** for timezone, Drive Time Buffer (under **Shared Settings**), and available hours, and **Account Defaults** and **Meeting Types** for which profile applies. Check the date range and morning/afternoon filters in Find Times.

**Availability unknown** or **Calendar check details** means not every calendar could be checked; it does not mean a guest is free. Reconnect the named account or review access permissions before relying on the times. See [Calendar](calendar.html).

## Sync Is Not Reaching Another Computer {#sync-is-not-reaching-another-computer}

Both computers (or an [Android device](android.html) syncing over HTTPS with S3-compatible storage) need encrypted sync enabled, a reachable connector for the same group, and completed device approval. Check each device's connector and approval status in **Settings → Replicated Sync**. Join the existing group rather than creating a separate one. If a device missed a **Protocol 4** sync upgrade, check whether Replicated Sync asks to reset and rejoin the group.

Mail accounts still require separate sign-in, and drafts use provider Drafts instead of replicated sync. Appearance and file stars stay local. Use [Where Your Data Goes](settings-and-sync.html#where-your-data-goes) to check whether the item should synchronize at all. Preserve local data and the recovery phrase while investigating; never publish the phrase or storage credentials.

## Email Is Difficult to Read {#email-is-difficult-to-read}

Try **Email Zoom**, **Minimum Email Font Size**, and **Email Text Colors** in **Settings → Appearance**. Images are controlled separately under **Settings → Privacy**. Small text baked into an image will not change with a font setting. See [Appearance and Accessibility](appearance.html).

## AI Is Unavailable or Failing {#ai-is-unavailable-or-failing}

In **Settings → AI Features → Providers**, confirm the key is saved for your provider. Then, in **Settings & Models**, confirm the provider, model name, **Show AI In** choices, and your daily spending limit and model prices before clicking **Test Connection**. Usage or account limits at the provider can stop requests. A provider subscription and an API billing account may be different products; check the account associated with your API key.

For a custom endpoint, verify its URL and compatible model. Keep keys out of reports. See [AI Assistance](ai.html).

### Inspect AI Diagnostics {#ai-diagnostics}

For failed requests or hidden suggestions from **Brief**, **Suggestions**, or **Ask About This Conversation**, open **Settings → Diagnostics → AI Diagnostics** on the affected computer. Recent entries show the rejection reason, feature, provider, and model. Expand **Request details** for the request reference. **Refresh AI Diagnostics** reloads the list; **Clear AI Diagnostics** removes its entries. Saved suggestions may predate these diagnostics.

The latest 100 entries stay on this device for seven days. They are not synced or included in settings exports. If you need more detail to reproduce a scheduling problem, enable **Capture Detailed AI Diagnostics**, then repeat the action. For 15 minutes, it also keeps rejected date, time, duration, and timezone values. These values may contain private information; message bodies and evidence excerpts are never captured. Capture stops on restart, but captured entries remain until cleared or seven days pass.

Under **Application Logs**, choose **Open Logs Folder** to find logs from this computer. Review and redact logs and diagnostic values before sharing them. When [reporting a problem](get-help.html#report-a-problem), include the relevant rejection reason, provider, model, and request reference after checking them for private information.

## Meeting Recording Is Unavailable or Missing Audio {#meeting-recording}

Meeting recording requires macOS, and system audio capture requires macOS 14.4 or later. If system audio or voice is missing, open **System Settings → Privacy & Security** and grant ThreeStrands both **Microphone** and **System Audio Recording** permissions. A recording waits for a transcription model until you download the Whisper model chosen in **Settings → Meeting Recording → Transcription & Vocabulary**; **Apple On-Device** needs no download. Recording stops automatically at 4 hours or when free disk space drops below 2 GB. See [Meeting Recording](meeting-recording.html).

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

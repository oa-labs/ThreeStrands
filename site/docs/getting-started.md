---
title: Getting Started
nav: Getting Started
summary: Install ThreeStrands and connect Google Workspace Gmail, personal Gmail with an app password, Outlook.com / Microsoft 365, IMAP, or Google or Microsoft Calendar.
reviewed: next
---

## Install the App {#install-the-app}

Download the latest desktop release from [GitHub Releases](https://github.com/oa-labs/ThreeStrands/releases/latest):

- **macOS (10.15 Catalina or later)** — a signed and notarized `.dmg` for Apple Silicon (`aarch64`) or Intel (`x64`).
- **Windows (experimental, x86-64)** — an `.exe` installer, when included in the release. It installs per-machine (prompts for administrator approval), downloads WebView2 if missing, and unsigned experimental builds can trigger a Windows SmartScreen warning.
- **Linux (experimental, x86-64)** — `.deb`, `.rpm`, and `.AppImage` packages. AppImages need `chmod +x` and FUSE (`libfuse2` / `libfuse2t64`, or `--appimage-extract-and-run`). Linux requires an unlocked D-Bus Secret Service keyring (such as GNOME Keyring or KWallet) to save credentials.
- **Android (Notes & Tasks companion)** — currently built from source rather than published on GitHub Releases (see [ThreeStrands for Android](android.html)).

> **Tip** Pick the installer from the release assets. Updater archives such as `.app.tar.gz` and manifests such as `latest.json` are for the updater.

On macOS, open the DMG, move ThreeStrands to **Applications**, and approve the standard download prompt on first launch. macOS is tested regularly. If an Intel installer is absent, the release notes link to the latest one. A failed experimental build can leave Windows or Linux installers out of a release. See [Compatibility](compatibility.html).

ThreeStrands stores your mail cache in a local database on your computer. Sign-in tokens and passwords go to your operating system's credential store, never to a plain file.

## Connect Gmail {#connect-gmail}

Choose **Work Gmail**, **Personal Gmail**, or **IMAP Account** from **Welcome to ThreeStrands** or **Settings → Mail Accounts → Add Account**. **Outlook.com / Microsoft 365** is available from **Settings → Mail Accounts → Add Account**.

The welcome screen also offers **Google Calendar**, **Import Settings**, **Sync from Another Device**, and **Try Sample Inbox**. Use the sample inbox to explore before connecting real mail.

### Google Workspace Gmail {#google-workspace-gmail}

If you manage your own Google Workspace domain, you can complete the short Google Cloud setup yourself using the [Google Workspace setup guide](google-workspace.html). Otherwise, ask your organization’s IT administrator for its setup file or join code.

1. Choose **Work Gmail** and use the Desktop OAuth JSON file or `TSORG1-` organization join code supplied by your organization. You can also select a client you already imported.
2. Choose **Import Setup File…** and select the file, or choose **Use a Join Code…**, paste the code, and click **Continue**. Review the client and click **Save Setup**.
3. Select the client and choose **Sign in with Google**. Sign in with your work or school mailbox in the browser and allow access. Mail starts syncing when you finish.

> **Note** If the code includes team updates, choose **Enable Team Updates**. If ThreeStrands asks for a Google setup file, get it from your administrator.

If you already connected this mailbox through Google sign-in on an earlier version, [change its OAuth client in place](mail-accounts.html#change-a-gmail-oauth-client). Set up and authorize the account on each computer where you use it.

### Gmail with an app password {#gmail-with-an-app-password}

Personal `@gmail.com` accounts use an app password with IMAP/SMTP. ThreeStrands has no central server to host a verified public Google OAuth app.

1. Enable IMAP in Gmail settings. Turn on Google 2-Step Verification and [create an app password](https://support.google.com/accounts/answer/185833). Advanced Protection and some organization policies can block app passwords.
2. Choose **Personal Gmail** on the welcome screen or under **Add Account**. Enter your Gmail address and the 16-character app password. Spaces are ignored.
3. Click **Test and Save**. ThreeStrands fills in the server settings and confirms clear Gmail mailbox mappings. Review any mapping marked as a guess.

- **Already using Gmail OAuth or generic IMAP?** [Review how to switch the existing connection](mail-accounts.html#switch-gmail-to-imap).
- **Replacing a revoked password?** Choose **Reconnect** when prompted, or use **Advanced settings → Edit server settings…**.
- **Using Gmail over IMAP?** Mail stays on the server, drafts use the mapped Drafts mailbox, and [search can reach All Mail](search.html#local-results-and-older-mail). Add aliases under **IMAP Sending Addresses** and import signatures via HTML.

## Connect an IMAP Account {#connect-an-imap-account}

Choose **IMAP Account** to connect another provider that supports IMAP/SMTP with a password or app password.

1. Enter your **Email Address** and click **Find Settings Automatically**, or choose a quick preset (**Fastmail**, **iCloud**, or **Proton Mail Bridge**).
2. Otherwise, expand **Server Settings** and fill in **Incoming Mail (IMAP)** and **Outgoing Mail (SMTP)**: host, port, and security. **STARTTLS** defaults to ports 143 and 587, and **Implicit TLS** to 993 and 465.
3. Enter the **Password**. Many providers want an app password here rather than your normal sign-in password.
4. Click **Test and Save**. Both servers must connect before the account is added.
5. In **Map Your Mailboxes**, confirm **Sent**, **Archive**, **Drafts**, **Trash**, **Junk / Spam**, **All Mail (Aggregate)**, and **Label Storage** (or **Label Container Mailbox**) as applicable. Mappings marked *best guess — please check* are worth a second look.

Common providers:

- **Fastmail** — requires an app password (`imap.fastmail.com:993` Implicit TLS / `smtp.fastmail.com:465` Implicit TLS).
- **iCloud Mail** — requires an Apple Account app-specific password from `account.apple.com` (`imap.mail.me.com:993` Implicit TLS / `smtp.mail.me.com:587` STARTTLS).
- **Yahoo Mail** — requires a Yahoo app password where your account allows generating one.

### Outlook.com and Microsoft 365 {#outlook-and-microsoft-365}

Outlook.com and Microsoft 365 mail connects over IMAP/SMTP with Microsoft OAuth2, because Microsoft blocks basic password IMAP sign-in on most accounts.

1. Choose **Outlook.com / Microsoft 365** from **Settings → Mail Accounts → Add Account**.
2. Pick **Built-in Microsoft Sign-In** when available in your build, or add an organization Microsoft Entra client (an app registration) and select it.
3. Sign in in the browser and allow access. ThreeStrands never sees your password.
4. Confirm the mailbox mapping when prompted.

### Proton Mail Bridge {#proton-mail-bridge}

Proton Mail needs the local Bridge application and its own credentials. Follow [Connect Proton Mail Bridge](proton-bridge.html) for server settings, certificate checks, and recovery.

## Connect a Calendar {#connect-google-calendar}

Choose **Connect Calendar** for [Google Calendar](calendar.html#connect-google-calendar) (also offered on the welcome screen), or **Connect Microsoft Calendar** for [Microsoft Calendar (Outlook.com / Microsoft 365)](calendar.html#connect-microsoft-calendar) in **Settings → Calendar Accounts**. [Google Calendar has its own sign-in](calendar.html#connect-google-calendar), including built-in sign-in for personal `@gmail.com` accounts without an app password or Google Cloud setup. Microsoft Calendar connects separately via Microsoft Graph.

> **Tip** With a calendar-only setup, ThreeStrands opens in **Today**, and you can add tasks and goals under your calendar account. Connect mail later in **Settings → Mail Accounts**.

## Make Your Accounts Recognizable {#make-your-accounts-recognizable}

In **Settings → Mail Accounts**, each account has:

- **Account Nickname** — a short name such as *Work* or *Personal*, used on account icons.
- **Sender Name** — the name recipients see in the From line.
- **A color** — click the account's avatar to change it.
- **Order** — with two or more accounts, move them up or down. <kbd>⌘/Ctrl + 1</kbd> through <kbd>⌘/Ctrl + 9</kbd> switch accounts in this order, and <kbd>⌘/Ctrl + 0</kbd> shows all accounts together.

## App Profiles {#app-profiles}

Use **Settings → App Profiles** to keep mail, calendar, settings, AI configuration, local databases, and credentials separate on the same computer. Profiles share downloaded transcription models.

- **Create** a profile in the default location or a folder you choose. Rename it or choose **Set Default** for startup.
- **Switch** profiles or open them side by side. Each profile lists its mail and calendar accounts, whether it's open, and when it was last used.
- **Launch from a terminal** with `--profile <name>` or `--profile-dir <path>`. Use `threestrands --help` for options, or `threestrands profiles` (with `--json` for scripts) to list profiles.

On macOS, the binary is at `/Applications/ThreeStrands.app/Contents/MacOS/threestrands`. The installer does not add it to `$PATH`.

## Settings Worth a Look {#settings-worth-a-look}

- **Appearance** — theme, accent color, and font size. **Email Zoom** enlarges email text, images, and spacing together, and **Email Text Colors** lightens or darkens hard-to-read sender text just enough to read, or replaces it with your theme's colors. Press <kbd>⌘/Ctrl + d</kbd> to switch between light and dark mode from anywhere. Appearance settings stay on each computer.
- **Availability** — under **Profiles**, your available hours with gaps for breaks and default meeting length, plus your timezone and **Drive Time Buffer** (reserved around events with a location) under **Shared Settings**. Add profiles to keep different hours for each part of your life, then choose one for each mail account in **Account Defaults** and for lunch, breakfast, dinner, or coffee invitations in **Meeting Types**. See [Use Different Hours for Each Account](calendar.html#availability-profiles).
- **Signatures** — formatted sign-offs with logos, Gmail import, and separate defaults for new messages and replies.
- **Reading & Triage** — choose whether opening a conversation marks it read **Immediately**, **After a Delay**, or **Never**, whether archiving, moving to Trash, or snoozing also marks it read, what opens after you archive, and **Show Total Inbox Count in Account Rail**. See [Mark as Read](triage.html#mark-as-read).
- **Downloads** — choose the default folder where saved attachments and exports are written.
- **Muted Senders** — review senders whose new mail is marked read and archived automatically, as well as **Blocked Senders** blocked via **Mark Spam**.
- **Privacy** — remote images are blocked by default; turn on **Load Remote Images Automatically** here, or click **Load images** on a single message. You can also choose how long to keep mail on this device.
- **Meeting Recording** (macOS) — record system and microphone audio, transcribe on-device, and summarize into notes ([Meeting Recording](meeting-recording.html)).
- **Default Apps** — open email links and `.ics` invitations in ThreeStrands.

## Updates {#updates}

ThreeStrands checks GitHub Releases for updates. Choose **What's new** for release notes, then **Install and restart** or **Download**.

- **Check manually** with **Check for Updates…** in the command palette (<kbd>⌘/Ctrl + k</kbd>), in **Settings → Diagnostics → About & Support**, or in the **ThreeStrands** menu on macOS.
- **Update in place** with the macOS app, Windows installer, or Linux AppImage. On macOS, you may need to move the app into **Applications** first. Linux `.deb` or `.rpm` installs need a replacement package.
- **Recover from an install error** by saving the error message and downloading the current installer from Releases. Keep your local data.

> **Tip** Finish urgent unsent work before installing an update that restarts the app.

## After Connecting {#after-connecting}

Let the initial sync run. Locally available mail and server search are different: older messages may need an online search. New installations keep a 90-day local cache by default; [retention cleanup leaves server mail alone](privacy.html#keep-mail-on-this-device).

Next: [your first ten minutes](first-steps.html), or [troubleshoot a connection](troubleshooting.html#mail-stopped-arriving).

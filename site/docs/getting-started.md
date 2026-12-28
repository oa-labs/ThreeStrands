---
title: Getting Started
nav: Getting Started
summary: Install ThreeStrands and connect Google Workspace Gmail, personal Gmail with an app password, IMAP, or Google Calendar.
reviewed: 0.220.5
---

## Install the App {#install-the-app}

Download the latest desktop release from [GitHub Releases](https://github.com/oa-labs/ThreeStrands/releases/latest):

- **macOS (10.15 Catalina or later)** — a signed and notarized `.dmg` for Apple Silicon (`aarch64`) or Intel (`x64`).
- **Windows (experimental, x86-64)** — an `.exe` installer, when included in the release. It installs per-machine (prompts for administrator approval), downloads WebView2 if missing, and unsigned experimental builds can trigger a Windows SmartScreen warning.
- **Linux (experimental, x86-64)** — `.deb`, `.rpm`, and `.AppImage` packages. AppImages need `chmod +x` and FUSE (`libfuse2` / `libfuse2t64`, or `--appimage-extract-and-run`). Linux requires an unlocked D-Bus Secret Service keyring (such as GNOME Keyring or KWallet) to save credentials.
- **Android (Notes & Tasks companion)** — currently built from source rather than published on GitHub Releases (see [ThreeStrands for Android](android.html)).

macOS is the platform used and tested regularly. If a release ever lacks the Intel Mac installer, its notes link to the latest release that has one. Experimental Windows and Linux installers may be absent when a release build fails. Choose the installer (`.dmg`, `.exe`, `.deb`, `.rpm`, or `.AppImage`), not an updater archive (`.app.tar.gz`) or manifest (`latest.json`). On macOS, open the DMG, move ThreeStrands to **Applications**, and approve the standard “downloaded from the internet” prompt on first launch. See [Compatibility](compatibility.html).

ThreeStrands stores your mail cache in a local database on your computer. Sign-in tokens and passwords go to your operating system's credential store, never to a plain file.

## Connect Gmail {#connect-gmail}

On first launch, **Welcome to ThreeStrands** offers **Work Gmail**, **Personal Gmail**, **IMAP Account**, and **Google Calendar**, plus **Import Settings**, **Sync from Another Device**, and **Try Sample Inbox** to look around before connecting real mail. Later, open **Settings → Mail Accounts → Add Account** to see the same **Work Gmail**, **Personal Gmail**, and **IMAP Account** options.

### Google Workspace Gmail {#google-workspace-gmail}

If you manage your own Google Workspace domain, you can complete the short Google Cloud setup yourself using the [Google Workspace setup guide](google-workspace.html). Otherwise, ask your organization’s IT administrator for its setup file or join code.

1. Choose **Work Gmail**. Your organization supplies a Google Cloud Desktop OAuth JSON file or a `TSORG1-` organization join code.
2. Choose **Import Setup File…** and select the file, or choose **Use a Join Code…**, paste the code, and click **Continue**. Review the client and click **Save Setup**. If the code includes team updates, choose **Enable Team Updates**. (A team-updates code may not include an inline client yet; if prompted, ask your administrator for a Google setup file.) You can also select a client you already imported.
3. Select your organization’s client and choose **Sign in with Google**. In the browser, sign in with your work or school mailbox and allow access. Mail starts syncing after you finish.

If you already connected this mailbox through Google sign-in on an earlier version, [change its OAuth client in place](mail-accounts.html#change-a-gmail-oauth-client). Set up and authorize the account on each computer where you use it.

### Gmail with an app password {#gmail-with-an-app-password}

Personal `@gmail.com` accounts use an app password over IMAP/SMTP because ThreeStrands has no central server to host a verified public Google OAuth app.

Choose **Personal Gmail** in the welcome screen or **Add Account**. Enter your Gmail address and the 16-character app password from Google (spaces are ignored), and click **Test and Save**. ThreeStrands fills in Gmail’s incoming and outgoing server settings and auto-confirms unambiguous Gmail mailbox mappings; if discovery reports a name guess, review the mapping before finishing. If the mailbox is already connected through Google sign-in or generic IMAP, [review how to switch the existing account](mail-accounts.html#switch-gmail-to-imap).

Google requires 2-Step Verification to create an app password, and IMAP must be enabled in Gmail settings. Some Google accounts, including accounts with Advanced Protection or certain work or school policies, may lack that option. [Create or manage a Google app password](https://support.google.com/accounts/answer/185833).

To replace a revoked app password, click **Reconnect** when prompted or open **Advanced settings → Edit server settings…** for the account to update the app password proactively. Mail in Gmail stays on the server. Drafts sync through the mapped Drafts mailbox, and search can reach All Mail, including archived messages ([search coverage](search.html#local-results-and-older-mail)). Compared with Workspace Gmail OAuth, add any extra sending aliases under **IMAP Sending Addresses** and import signatures via HTML instead of Gmail API import.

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
- **Outlook.com, Hotmail, and Microsoft 365** — Microsoft blocks basic password IMAP/SMTP sign-in on most accounts, so these are not supported yet.

### Proton Mail Bridge {#proton-mail-bridge}

Proton Mail needs the local Bridge application and its own credentials. Follow [Connect Proton Mail Bridge](proton-bridge.html) for server settings, certificate checks, and recovery.

## Connect Google Calendar {#connect-google-calendar}

Open **Settings → Calendar Accounts → Connect Calendar**. Calendar uses its own Google sign-in and works on its own or alongside any mail account. **Personal `@gmail.com` accounts work directly with ThreeStrands’ built-in Google Calendar sign-in—no app password or Google Cloud setup needed.** See [Connect Google Calendar](calendar.html#connect-google-calendar) for the built-in and Workspace options.

You can also start with only Google Calendar: the welcome screen offers **Google Calendar** alongside the mail providers. A calendar-only setup opens in **Today**. Without a mail account, you can still add tasks and goals; they belong to your calendar account. Add mail later from **Settings → Mail Accounts**.

## Make Your Accounts Recognizable {#make-your-accounts-recognizable}

In **Settings → Mail Accounts**, each account has:

- **Account Nickname** — a short name such as *Work* or *Personal*, used on account icons.
- **Sender Name** — the name recipients see in the From line.
- **A color** — click the account's avatar to change it.
- **Order** — with two or more accounts, move them up or down. <kbd>⌘/Ctrl + 1</kbd> through <kbd>⌘/Ctrl + 9</kbd> switch accounts in this order, and <kbd>⌘/Ctrl + 0</kbd> shows all accounts together.

## App Profiles {#app-profiles}

**Settings → App Profiles** keeps isolated profiles on this computer. Each profile has its own mail, calendar, settings, AI configuration, local database, and keychain storage, while sharing downloaded transcription models. Create a profile in the default location or a chosen folder, rename it, and choose a default startup profile with **Set Default**. Switch profiles, or open several side by side. Each profile shows whether it is open, when it was last used, and its mail and calendar accounts.

From the command line, launch a specific profile with `--profile <name>` or `--profile-dir <path>`. On macOS, the binary lives inside the app bundle at `/Applications/ThreeStrands.app/Contents/MacOS/threestrands` (it is not added to `$PATH` automatically). Run `threestrands --help` to see every command-line option, and `threestrands profiles` (add `--json` for scripts) to list your profiles.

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

The app checks GitHub Releases automatically and offers newer versions when available—choose **Install and restart** (or **Download**, and **What's new** to read release notes). To check manually on any platform, run **Check for Updates…** from the command palette (<kbd>⌘/Ctrl + k</kbd>) or **Settings → Diagnostics → About & Support** (or use **ThreeStrands → Check for Updates…** on macOS). macOS `.app`, Windows `.exe`, and Linux `.AppImage` installs can update in place; macOS copies outside Applications may ask you to move the app there first. Package-based Linux installs (`.deb` and `.rpm`) require downloading a replacement package. Updates can restart the app; resolve urgent unsent work first. If installation fails, keep the error and download the current installer from Releases instead of deleting local data.

## After Connecting {#after-connecting}

Let the initial sync run. Locally available mail and server search are different: older messages may need an online search. New installations keep a 90-day local cache by default; [retention cleanup leaves server mail alone](privacy.html#keep-mail-on-this-device).

Next: [your first ten minutes](first-steps.html), or [troubleshoot a connection](troubleshooting.html#mail-stopped-arriving).

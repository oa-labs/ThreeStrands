---
title: Privacy and Local Storage
nav: Privacy and Local Storage
summary: Understand cached mail, remote images, meeting recordings, Mac Contacts, credentials, and what leaves your computer.
reviewed: next
---

## Keep Mail on This Device {#keep-mail-on-this-device}

1. Open **Settings → Privacy → Keep Mail on This Device For**.
2. Choose **30 Days**, **90 Days**, **1 Year**, or **Forever**. New installations default to **90 Days**; existing choices are preserved.

When local cleanup runs:

- Conversations whose newest message is older than the chosen period are removed from the local cache, including Trash.
- Starred conversations are kept unless they are in Trash.
- Mail stays on the server.

Use [server search](search.html#local-results-and-older-mail) to find older mail online. **Files** lists locally synced attachments. A star doesn't keep a separate offline copy.

> **Note** The mail-retention setting is not a promise to erase every kind of application data, exported file, or completed-send history.

## Remote Images {#remote-images}

Remote images are blocked by default. To load them:

- Choose **Load images** for a message, or
- Enable **Settings → Privacy → Load Remote Images Automatically**.

Loading images makes network requests to retrieve sender-hosted content through the app's native fetch path, refusing redirects to local or private network addresses. Embedded inline (`data:`) images display locally without making network requests.

> **Warning** Do not treat loading images or a familiar sender indicator as proof that mail is safe.

## Meeting Recording {#meeting-recording}

On macOS, **Record Meetings** (**Settings → Meeting Recording → Recording & Menu Bar**) is off by default. Turning it on asks for:

- **Microphone** access (**System Settings → Privacy & Security → Microphone**)
- **System Audio** capture on **macOS 14.4 or later**. Earlier versions record the microphone only. Screen Recording permission is unnecessary.

Recordings and transcripts have separate retention and sharing controls.

- Recordings stay strictly on your Mac in `~/Library/Application Support/app.threestrands.mail/recordings/` with owner-only permissions. Audio files and recording settings never sync across devices and are excluded from settings exports, except **Summary Instructions**, which sync.
- Transcription runs on your Mac unless you turn on **Cloud Transcription** (off by default). When you use it, the microphone and system audio tracks and your Custom Vocabulary go to the AI provider you chose. **Summarize** sends the transcript to your AI provider, plus your notes about the meeting only when you check **Include My Notes**.
- **Keep Audio** defaults to **7 Days** (choices: **7 Days**, **30 Days**, **Until Deleted**, **Until Transcribed**). Use **Delete All Audio** or **Delete All Recordings** under **Recordings on This Mac** to remove files manually.
- **Remind Me to Tell Participants** stays on by default; ThreeStrands never posts to meeting chats or calendar invitations. See [Meeting Recording](meeting-recording.html).

## Credentials and Local Data {#credentials-and-local-data}

Mail cache and search data live on this computer. ThreeStrands saves these in the operating system's credential store:

- Sign-in tokens
- Imported Google OAuth client secrets
- Mail passwords
- AI API keys

Protect your computer with your operating system's device protection. Keep any Google OAuth JSON files and organization join codes private, including QR images of the codes.

These features have different storage and sharing behavior.

- **Mail and calendar** connect to their providers.
- **Updates** check GitHub Releases periodically without sending account or mail data.
- **Local speech models** download from Hugging Face on macOS when you choose to install them.
- **Your AI provider:** optional [AI](ai.html#what-is-shared) sends selected context to your chosen AI provider, including reviewed sources for **Prepare Agenda…** (respecting each note's **Exclude from AI** setting) and candidate emails for **Inbox Assistants**.
- **Mac Contacts (macOS):** optional read-only **Mac Contacts** reads selected Apple Contacts address books — names, email addresses, phone numbers, companies, and job titles — managed in **System Settings → Privacy & Security → Contacts**. ThreeStrands never edits Apple Contacts, and the connection and downloaded entries stay on that Mac while saved profiles follow your sync and export choices.
- **Sync and exports.** [Encrypted sync](sync.html) uses your chosen storage. [Settings export](settings-and-sync.html) creates a password-encrypted file. Contact CSV and vCard exports are unencrypted.

## Remove Everything From This Computer {#remove-everything}

Uninstalling ThreeStrands removes the app, but not your mail, settings, or saved sign-ins. To remove all of it:

1. **Remove your accounts.** In **Settings → Mail Accounts** and **Settings → Calendar Accounts**, remove each account:
   - Removing a mail account deletes everything ThreeStrands kept for it on this computer, including its mail, drafts, Outbox, attachments you opened, and older backup copies of your mail.
   - With [Replicated Sync](sync.html), **Disconnect this device** leaves your other computers connected. **Remove on all devices** removes the account everywhere.
   - A Google grant may stay active if another device or a linked Gmail or Calendar connection still uses it.
2. **Quit ThreeStrands and uninstall it.**
3. **Delete its folders** and **its saved sign-ins**, listed below for your system.
4. **Check Google and Microsoft access.** If you no longer use ThreeStrands on any computer, open your [Google Account permissions](https://myaccount.google.com/permissions) and remove any remaining grants for it. An organization-managed app may appear under the name your administrator chose. If you connected with a Google app password, you can revoke that password in your Google Account as well. Disconnecting a Microsoft mail or calendar account removes local tokens without revoking the grant at Microsoft — users can revoke access in [Microsoft account app permissions](https://account.live.com/consent/Manage) (personal Outlook.com) or [Microsoft My Apps](https://myapplications.microsoft.com/) (Microsoft 365 work/school).
5. **Delete synced data.** If you used Replicated Sync and no computer uses it any more, delete the ThreeStrands files in the storage location you chose.

Exported files, such as settings exports and contact CSV or vCard files, stay wherever you saved them.

### macOS {#remove-everything-macos}

In Finder, choose **Go → Go to Folder**, and delete each of these folders that exists:

- `~/Library/Application Support/app.threestrands.mail`: mail, contacts, notes, meeting recordings (`recordings/`), backups, and attachments
- `~/Library/Logs/app.threestrands.mail`: logs
- `~/Library/WebKit/app.threestrands.mail`, `~/Library/Caches/app.threestrands.mail`, and `~/Library/HTTPStorages/app.threestrands.mail`: window settings and crash reports

Then open **Keychain Access**, search for `threestrands`, and delete every item it finds.

### Windows {#remove-everything-windows}

When you uninstall, check **Delete the application data**. Then paste each of these into File Explorer's address bar, and delete the folder if it is still there:

- `%APPDATA%\app.threestrands.mail`: mail, contacts, notes, backups, and attachments
- `%LOCALAPPDATA%\app.threestrands.mail`: logs, window settings, and crash reports

Then open **Credential Manager**, choose **Windows Credentials**, and remove every generic credential whose name contains `app.threestrands`, such as `you@gmail.com.app.threestrands.mail`.

### Linux {#remove-everything-linux}

Delete `~/.local/share/app.threestrands.mail`, which holds mail, contacts, notes, backups, attachments, logs, and window settings. If you set `XDG_DATA_HOME`, the folder is under that directory instead. If you made the AppImage your default mail app, also delete `~/.local/share/applications/app.threestrands.mail.desktop`.

Then open your keyring app, such as **Passwords and Keys**, search for `threestrands`, and delete every item it finds. Sign-ins are stored with Secret Service, labeled like `keyring:you@gmail.com@app.threestrands.mail`.

## Sender and Attachment Checks {#sender-and-attachment-checks}

Local checks flag suspicious addresses, display-name mismatches, new senders (including newsletters and bulk mail), links, and attachments.

- **Trusting a sender** remembers their link destinations for one year from your last confirmation and adds newly confirmed sites as you trust later messages.
- **Mark Spam** also blocks the sender. The block is forgotten after six months of silence; review or unblock under **Settings → Muted Senders → Blocked Senders**.
- **Shortcut or launcher attachments** ask for confirmation before opening: `.webloc`, `.inetloc`, `.fileloc` on macOS; `.rdp`, `.searchConnector-ms`, `.theme`, `.website` on Windows.
- **Exported notes** apply OS quarantine or download marks to exported attachments.

> **Note** A known sender is not a promise that every message is safe. Read [Trust and Attachment Warnings](triage.html#trust-and-attachment-warnings) before confirming a new sending address.

## Sender Signature Lookups {#sender-signature-lookups}

When you open a message someone else sent, choose when ThreeStrands checks the sender's signature in **Settings → Privacy → Verify Sender Signatures**:

- **Automatically for People You Know** (the default) — checks only senders you've written to or saved as a contact, and only signatures from their own domain.
- **Automatically for Everyone** — checks every sender.
- **Only When I Ask** — never checks on its own.

**Check Sender Signatures** in a message's Sender checks, and **Unsubscribe**, always check. The choice stays on this device; it is not exported or synced.

- **DKIM and DMARC:** the app looks up the signing domain's public key and email policy through your operating system's DNS resolver. The lookup carries domain names, never message content, but whoever runs your resolver can see which domains are checked. A sender chooses the name that is looked up, so one who makes it unique to you could learn that you opened the message, even with remote images blocked. The result is saved, so reopening a message doesn't check it again.
- **S/MIME:** automatic checks never contact the network. When you explicitly check a signed message, or choose **Unsubscribe**, macOS and Windows may contact its certificate authority, or another address named in the certificate, which reveals your IP address to it. Linux does not check for revocation.

- ThreeStrands keeps the S/MIME certificates of senders whose signed mail was trusted on this computer. They are never exported or synced.
- On Linux, a signing certificate you import is kept, with its private key, in your operating system's credential store.

## Post-Quantum Security {#post-quantum-security}

ThreeStrands uses hybrid post-quantum cryptography—combining a classical algorithm with a NIST-standardized post-quantum algorithm so protection holds as long as either stays unbroken—wherever it controls both ends or the client handshake:

- **Outbound TLS connections:** prefers hybrid `X25519MLKEM768` key exchange when the server supports it, falling back to `P-384` (and classical suites for legacy servers).
- **Encrypted sync:** protects sync keys with hybrid `X25519` + `ML-KEM-768` key wrapping and signs synced data, device heads, invitations, and membership changes with hybrid `Ed25519` + `ML-DSA-65` signatures.
- **Organization update channels:** new live organization update channels sign update files with hybrid `Ed25519` + `ML-DSA-65` signatures. Existing channels and static setup codes continue to work.

> **Note** Email standards such as DKIM and S/MIME, how your mail provider stores messages on its servers, and automatic app update signatures depend on external standards, your provider, or upstream updater tooling.

## Diagnostics and Reports {#diagnostics-and-reports}

Open **Settings → Diagnostics** for sync health and local crash-report controls:

- **Save Local Crash Reports** is **off by default**. When enabled, reports stay saved on this computer — nothing is sent automatically — with up to 20 reports kept locally.
- A report includes the error message, stack trace, app version, and browser engine. Email addresses, URLs, quoted strings, and message headers (`Subject`, `To`, `Cc`, `Bcc`, `From`) are redacted automatically.
- Use **Copy Reports** to inspect or paste them when reporting an issue, or **Clear N local reports** to remove them.

> **Warning** Review any error or report before sharing it publicly: account details and message identifiers may still identify private activity.

See [Get Help](get-help.html) and the [Privacy Policy](../privacy.html) for more detail.

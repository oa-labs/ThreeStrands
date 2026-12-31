---
title: Sync Across Computers
nav: Sync Across Computers
summary: Set up encrypted sync, pair another computer or Android phone, and understand what stays local.
reviewed: 0.221.2
---

## Before You Start {#before-you-start}

Replicated Sync shares application data through storage you choose. It does not:

- Sign in to mail accounts for you
- Copy your mailbox
- Make another computer take over scheduled delivery

For a one-time settings move, use [Settings Transfer](settings-and-sync.html).

Use the same current app version on your computers, then choose storage.
- **Shared folder:** choose this for the simplest setup if you already use a folder-sync service.
- **S3-compatible storage** (such as Amazon S3, Backblaze B2, or Akamai Cloud Object Storage): needs a service you can configure and reach.

> **Note** Everything is encrypted on your computer before it reaches your storage. Keys use hybrid post-quantum key wrapping (`X25519` + `ML-KEM-768`), and synced data and group membership use hybrid post-quantum signatures (`Ed25519` + `ML-DSA-65`), protecting stored data and group trust against future quantum computers.

## Set Up the First Computer {#set-up-the-first-computer}

1. Open **Settings → Replicated Sync** and enable replicated sync.
2. **Add a connector**: a **Shared folder** or **S3 storage**.
3. For a shared folder, choose a folder your existing service synchronizes. For S3, enter the connection settings for your storage.
4. If no group exists, choose **Create a new sync group**. If a group already exists, join it instead of creating a separate group.
5. Store the 24-word recovery phrase securely.

> **Warning** It is shown only once. Never put it in an issue report or send it to support.

## Add Another Computer {#add-another-computer}

Install ThreeStrands on the new computer, open **Settings → Replicated Sync**, turn on **Enable replicated sync**, and choose one of three ways to join:

- **Join with a code from another device (fastest):**
  1. On an existing synced computer, open **Devices → Add a device**, pick which connectors and credentials to include, and click **Create join code**.
  2. On the new computer, paste the code under **Join with a code from another device**. For a shared folder, select that computer's copy of the folder. For S3, enter credentials if the code omitted them. Click **Join sync group**.
  3. The inviting computer admits the new device automatically on its next sync (no fingerprint check). Other devices show a notice with **Not you? Revoke…**.
  - Join codes are single-use and masked by default (**Show** / **Hide**). They grant access to your full sync history and any included storage credentials, which do not expire when the code expires.
  - Cancel an unused code under **Join Codes → Cancel…** to rotate keys.
  - If the code expires before the inviting computer finishes adding the new one, **Settings → Replicated Sync** says so. Open **Advanced → Leave this sync group…** and join again with a new code, the recovery phrase, or device approval. An interrupted join leaves no partial connector settings behind.
- **Ask another device to approve this one:**
  1. Add the same connector on the new computer first, then click **Ask another device to approve this one**.
  2. On an existing computer under **Devices waiting to join**, click **Review…**, compare the fingerprint codes on both screens, and click **Codes match — approve**.
  3. On the new computer, click **Check for approval** and **Confirm — fingerprints match**.
- **Join with the recovery phrase:** add the same connector on the new computer first, then enter your 24-word recovery phrase and click **Join with recovery phrase**.

After joining:

1. Check the sync status.
2. Use **Settings → Mail Accounts → On Your Other Devices → Set Up Here** for accounts you want connected.
3. Sign in separately to mail and calendar providers.

If tasks, notes, or contacts do not arrive, check [sync troubleshooting](troubleshooting.html#sync-is-not-reaching-another-computer) before creating another group.

### Update from an older sync format {#update-from-older-sync-format}

When an upgrade changes the sync format, as with the moves to hybrid post-quantum key wrapping and hybrid post-quantum signatures, each device leaves the earlier group automatically and keeps its local data and connectors.

1. Update each device.
2. Create a new sync group on one computer and save its 24-word recovery phrase.
3. If the connector still holds the older group's files, use **Delete files and disconnect** to remove them.
4. Join the new group from your other devices.

## Pair an Android Phone {#pair-an-android-phone}

ThreeStrands for Android syncs **Daily Notes**, **Notes**, and **Tasks** over an **HTTPS S3** connector:

1. On desktop under **Settings → Replicated Sync → Devices → Add a device**, select **only your HTTPS S3 connector** and create a join code.
2. On Android, open **Settings → Sync settings**, paste the code, tap **Review Join Code**, enter S3 credentials if omitted, and tap **Join Sync Group**.
3. Sync once more on desktop so it admits the phone, then reopen Android or tap **Sync Now**. On desktop, choose **All accounts** in **Tasks** to view standalone tasks created on the phone.

See [ThreeStrands for Android](android.html) for backup export and disconnect options.

## What Syncs {#what-syncs}

Encrypted sync carries:

- Tasks, including manual task board card order, and goals
- Notes, including Daily Notes, attached pictures/files, and each note's **Exclude from AI** setting
- Saved contacts, including phone numbers, and groups
- Snippets, signatures and their defaults, and Writing Profile
- Muted and blocked senders and sender-trust confirmations
- Conversation snooze schedules, Split Inboxes, account details, and portable preferences

These stay on each computer: appearance, **Meeting Recording** settings and audio (macOS), **Inbox Assistants**, **Mac Contacts** downloaded entries, file stars, and searches. Drafts travel through the mail provider's Drafts mailbox instead.

- **Conflicting edits:** concurrent edits to the same note appear under **Resolve Conflicts** in **Settings → Replicated Sync** with **Open Note**, so you can compare versions in **Notes**.
- **Switch to Gmail via IMAP…** changes one device at a time and keeps shared tasks, goals, snoozes, and Split Inboxes.
- **IMAP label and folder renames/deletions** run from the account's designated **IMAP Editing Device** (**Settings → Mail Accounts → ⋯ → IMAP Editing Device…**).

Scheduled mail stays owned by its original computer. Other devices see a read-only summary, not the body, recipients, or attachments, and never take over delivery. Compare all mechanisms in [Where Your Data Goes](settings-and-sync.html#where-your-data-goes).

- Snooze schedules share account, conversation, and message references and the return time; they do not carry email content. A connected installation can return due conversations after receiving the schedule.
- Make sure all devices are updated to the same current release before syncing snoozes, notes, or newer entity types.

## Revoke or Leave {#revoke-or-leave}

- **Revoke a device:** use the device controls in **Settings → Replicated Sync** to revoke a device you no longer want participating. Revocation does not erase copies a device already received.
- **Leave the group:** leave from this computer. Leaving a group does not delete mail at your provider.
- **Disconnect a connector:** **Delete sync files and disconnect** (**Delete remote files and disconnect** for S3) asks for a separate confirmation before deleting anything, and the connector's card shows progress until it finishes.

> **Warning** Deleting connector files does not erase copies on other devices, other connectors, or storage-provider version history. A shared sync folder is not a complete backup of your computer.

## Recover Access {#recover-access}

- Keep a working device available while replacing a computer. Use it to approve the new device, or use the recovery phrase.
- **Lost the phrase, still have a device?** Use the add-device flow before retiring that device.
- **No authorized device or phrase remains:** do not expect support to decrypt the existing group. Preserve remaining local data and [ask for help](get-help.html) before deleting connector storage or starting over.

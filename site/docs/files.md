---
title: Find an Attachment
nav: Files
summary: Browse attachments from synced mail and files in your notes, filter by source, and return to the original conversation or note.
reviewed: 0.212.0
---

## Open Files {#open-files}

Click **Files** in the sidebar or press <kbd>6</kbd>. Files lists attachments from mail on this device, including archived conversations, and the pictures and files in your [notes](notes.html#write). It is not a separate cloud drive or a complete index of every file on your mail server.

<ts-shot scene="files" alt="Files lists attachments with filters, a preview, and a link to the source conversation."></ts-shot>

## Find a File {#find-a-file}

1. Press <kbd>/</kbd> and search by filename, sender, or note title.
2. Narrow the list with **All** / **Starred**, or by sender, file type, direction, account, or date. Use **Include Invitations** (under **All**, **Calendar**, or **Starred**) when you want `.ics` calendar invitations shown alongside regular attachments.
3. Select a result to see its details, clickable sender, and source conversation or note.
4. Open or save the file, or follow the source conversation to read its context.

A file from a note shows the note's name where a mail attachment shows its sender. **Source note** opens the note.

- Notes' files stay visible even when you filter by a single mail account.
- Choosing a sender, a direction, or the Calendar type shows mail only.
- A file another device added to a note shows its offline or pending status until sync brings it.

- If a file is missing, [search for the email](search.html) first. Older mail may need an online server search before its attachments appear locally.
- **Mark Spam** removes that email's files from Files and blocks the sender. **Undo** restores the files and unblocks the sender.

Shortcuts in Files: <kbd>/</kbd> searches, <kbd>j</kbd>/<kbd>k</kbd> or <kbd>↑</kbd>/<kbd>↓</kbd> moves through files, <kbd>Enter</kbd> or <kbd>o</kbd> opens the file, <kbd>⌘/Ctrl + Shift + s</kbd> saves a copy, <kbd>s</kbd> stars or unstars, and <kbd>\\</kbd> toggles the detail pane.

## Preview and Open Safely {#preview-and-open-safely}

- On macOS and Windows, a selected safe file can show a preview above its details. Click the preview to open it.
- Linux does not have this preview backend.
- A missing preview can also mean the file's type or size is unsupported.
- Risky attachments, such as programs, macro-enabled Office files, disk images, attached web pages, and disguised filenames, are never previewed. Opening them shows a warning and its reason.

> **Note** A preview, or absence of a warning, is not a guarantee that a file is safe.

## Star Files You Return To {#star-files-you-return-to}

Star a file to find it again quickly.

- Stars stay on this computer and are not transferred or replicated.
- Starring a file does not keep an offline copy or prevent the source mail from leaving the local cache. See [Privacy and Local Storage](privacy.html#keep-mail-on-this-device).

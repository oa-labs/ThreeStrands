---
title: Write Notes
nav: Notes
summary: Keep a note for each day and notes of your own, written in Markdown, linked to your mail, meetings, and contacts, and synced between your devices.
reviewed: 0.218.0
---

## Open Notes {#open-notes}

Click **Notes** in the sidebar or press <kbd>4</kbd>. Notes reopens the note you had open last. The list starts with **Today**, followed by your most recently changed notes.

- **Switch notes** with <kbd>j</kbd>/<kbd>k</kbd> or <kbd>↓</kbd>/<kbd>↑</kbd>, even when the list lacks focus. While you write, the arrow keys move the cursor.
- **Star a note** from the list, the open note, or with <kbd>s</kbd> when a note is focused. Once a note is starred, use <kbd>Tab</kbd> and <kbd>Shift + Tab</kbd> to switch between **All Notes** and **Starred**.
- **Refresh** by pulling down on the list.
- **Resize the panes** by dragging the right edge of the list or the left edge of the side panel. Drag the side panel past its edge or press <kbd>\\</kbd> to hide it. Press <kbd>\\</kbd> again to show it.

> **Tip** In **Today**, <kbd>Tab</kbd> toggles the Daily Note beside the Planning Inbox. Use **Open in Notes** to edit it in the Notes workspace.

## Daily Notes {#daily-notes}

Every day has its own note. Pick a day in the side panel's calendar to open it; a dot marks each day you've written in.

<ts-shot scene="notes" alt="Today's daily note with meetings, a checklist, and a linked conversation, beside a calendar of days with notes and the day's events."></ts-shot>

- **Change days** with the arrows beside the date, or press <kbd>-</kbd> and <kbd>=</kbd> as in **Calendar**. Press <kbd>t</kbd> to open today's note.
- **Add a meeting** from the day's **Agenda** with **Add Note**. **Prepare** opens [meeting preparation](#meeting-notes) beside the note.

ThreeStrands creates a Daily Note when you first write in it.

## Write {#write}

To write in an existing note, click in it or select it and press <kbd>Enter</kbd>. For a new note, press <kbd>Shift</kbd>+<kbd>N</kbd> or click **New Note** and give it a unique title.

- **Return to the list** with <kbd>Esc</kbd>.
- **Page through a note** while reading with <kbd>Space</kbd> and <kbd>Shift</kbd>+<kbd>Space</kbd>.
- **Write in Markdown.** `**bold**` turns bold, `# ` starts a heading, and `- ` starts a list. Links open in your browser. ThreeStrands never loads internet pictures or previews in notes.

Markdown formatting uses the same keyboard shortcuts as email.

| Format | Shortcut |
| --- | --- |
| Bold or italics | <kbd>⌘/Ctrl + b</kbd>, <kbd>⌘/Ctrl + i</kbd> |
| Link | <kbd>⌘/Ctrl + k</kbd> |
| Strikethrough | <kbd>⌘/Ctrl + Shift + x</kbd> |
| Fixed-width | <kbd>⌘/Ctrl + Shift + m</kbd> |
| Numbered or bulleted list | <kbd>⌘/Ctrl + Shift + 7</kbd>, <kbd>⌘/Ctrl + Shift + 8</kbd> |
| Quote | <kbd>⌘/Ctrl + Shift + 9</kbd> |
| Code block | <kbd>⌘/Ctrl + Shift + 0</kbd> |
| Indent or outdent a list item | <kbd>Tab</kbd>, <kbd>Shift + Tab</kbd>, or <kbd>⌘/Ctrl + ]</kbd>, <kbd>⌘/Ctrl + [</kbd> |
| Clear formatting | <kbd>⌘/Ctrl + \\</kbd> |
| Normal text | <kbd>⌘/Ctrl + 0</kbd> |

Select text to see its formatting shortcuts at the bottom of the note. Press the same shortcut again to remove the format. Notes stores plain Markdown, which has no equivalent for email's underline or text color formatting.

- **Copy the whole note** with **Copy Note** in the header or the command palette (<kbd>⌘/Ctrl + k</kbd>). Apps that accept formatting get formatted text. Plain-text apps get Markdown.
- **Paste formatted text** to keep headings, paragraphs, lists, bold, and italics. Press <kbd>⌘/Ctrl + Shift + v</kbd> to paste as plain text.
- **Attach a picture or file** by pasting or dragging it into the note. Click a picture or file label to open it in its usual app. **Files** lists note attachments next to mail attachments. The limit is 20 MB per file.
- [Create tasks and checklists while you write](#note-tasks-and-checklists).

> **Note** Removing a file from the text leaves it attached to the note until you delete the note from Trash.

ThreeStrands saves shortly after you stop typing and again when you leave the note or close the app. Unsaved text stays on this device if the app closes unexpectedly.

## Create Tasks and Checklists {#note-tasks-and-checklists}

Type `- ( ) Sample todo in a note` on its own line. It gets a round checkbox and appears in **Tasks** after the note saves.

- **Create a task from the editor menu** by typing `/` and choosing **Task**.
- **Keep a checklist in the note** with `- [ ] Pack lunch`, or choose **Checklist** from the slash menu.
- **Convert an existing checklist item** from its menu under **Checklists and tasks** in the note's side panel. Choose **Convert to Task**.

> **Tip** Check off a task in Notes or Tasks and it updates in both places. In Markdown, `- (x) Sample todo in a note` marks it complete.

## Link Notes {#link-notes}

Type `[[` and pick a note from the list, or enter a title for a note you plan to create.

- `[[Title|other words]]` displays “other words” and opens the note titled “Title.”
- `[[2026-11-09]]` opens the Daily Note for that date.
- Clicking a link whose note is missing creates the note.

When you rename a note, ThreeStrands updates incoming links as soon as you leave the title. It keeps the old link in a trashed note, a note that would become too long to sync, or one waiting for you to resolve a conflict between devices. The rename notice names those notes.

## Link Mail, Contacts, Tasks, and Events {#link-mail-contacts-tasks-and-events}

Type `@` at the start of a word to link an existing contact, conversation, or task. Search by name, address, subject, or participant. An email address you type stays plain text.

- **Link an event** from the note's side panel. Click **+** beside **Links**, or **Add link** if the list is empty. In **Link to…**, you can also find a contact, conversation, or task.
- **Start a note from a task** with **Add Note** in the task's details. To [create a task directly in a note](#note-tasks-and-checklists), use the task syntax.
- **Return from a contact** with <kbd>Escape</kbd>. Notes keeps your search.

### Add part of an email to a note {#add-email-to-note}

1. In **Mail**, press <kbd>w</kbd> or choose **Add to Note…** from the conversation's **⋯** menu. Select text first to quote it. Without a selection, ThreeStrands adds a link to the conversation, and you can include the message text.
2. Pick an upcoming meeting's note, today's note, a recent note, or a new one. Select any attachments or images to copy. Images loaded from the web stay in the email.
3. Click **Add to Note**. The notice offers **Open Note** and **Undo**.

The linked conversation, task, event, or contact lists the note under **Notes** in its side panel. Contact details also list notes that mention the person.

## Meeting Notes {#meeting-notes}

In **Calendar** or the daily note's **Agenda**, click **Add Note** on an event to add a linked entry under **Meetings** in that day's note.

1. Review **Meeting name** and **Attendees**. Your own addresses are left out.
2. To write in a separate note too, check **Create backlinked note**. ThreeStrands tells you whether it will link an existing note or create a new one for that occurrence. Change the date format under **Settings → Notes → Meeting note titles**.
3. Click **Add to Daily Note**. The notice offers **Open Note** and **Undo**.

Meeting entries link the event and attendee contacts. They stay in time order with any notes nested beneath them.

- **Open a meeting's note.** If the event already has one, its calendar details offer **Open Note**. The meeting note icon in **Today** opens the existing note or adds the entry to the Daily Note and jumps to it.
- **Prepare for a meeting.** Click **Prepare** in **Agenda** or **Prepare Meeting** on its event link under **Links**. Preparation shows previous and related notes, conversations, open promises, files, and commitments. Use **Close Preparation** or <kbd>Escape</kbd> to return to note details.
- **Find notes from earlier meetings.** Calendar event details show associated notes and **Series notes** for recurring meetings, newest first.
- **Capture decisions and actions.** After the meeting, [Review Follow-through](calendar.html#follow-through) adds a dated entry linked to the event. Its tasks appear in **Tasks**.

## Note Details {#note-details}

<ts-shot scene="notes-linked" alt="A project note with a checklist and a linked conversation, beside its Links, Checklists and tasks, and Backlinks from two daily notes and a meeting note."></ts-shot>

- **Links** lists the conversations, tasks, and events the note links to; choose one to open it.
- **Checklists and tasks** puts unfinished items first. Check one off here, or use its menu to read its full text or convert it between a checklist and a Task.
- **Backlinks** lists the notes that link to this one, each with the line the link is on.
- **Unlinked** lists links in this note to notes that don't exist yet; choose one to create it.
- **People** lists the contacts the note links to, and links whose title is the name of a saved contact; choose one to open them in Contacts.
- **Exclude from AI** stops the note's text from being used by AI features on this device or synced devices.

## Cleanup formatting {#cleanup-formatting}

1. Click the broom in the note header to preview repairs to imported formatting, such as bullets that start with `\-`.
2. Compare each passage before and after. Click **Show Markdown** to see the source.
3. Click **Apply Cleanup** to save.

> **Note** With AI **Writing** enabled, **Suggest Formatting with AI** sends the open note's text to your configured provider to suggest headings, bullets, lists, and quotes. You can preview the suggestion before applying it. Local cleanup also works for notes marked **Exclude from AI**.

## Markdown Syntax {#markdown-syntax}

Choose how much Markdown to display in **Settings → Notes → Markdown Syntax**. The setting applies to this device.

- **Hide** shows the formatting.
- **Hybrid** shows Markdown characters around the cursor while you write.
- **Show** keeps all Markdown characters visible.

## Trash {#trash}

Press <kbd>#</kbd> in the list or click the trash button beside the title to move a note to **Trash**. Open **Trash** at the bottom of the list to read trashed notes or choose **Restore** to edit one again.

> **Warning** **Delete Permanently** removes the note from every device after you confirm.

## Import Your Notes {#import-your-notes}

- **One file.** Click **Import Note** beside **New Note**, then choose a `.md` or `.markdown` file. It opens as a new regular note. The title comes from the front matter's `title:`, a leading heading, or the file name, in that order. ThreeStrands numbers the title if it's already taken.
- **A folder.** Open **Settings → Notes → Import Markdown Folder…** and choose a folder such as a Reflect export. Review the counts for notes, Daily Notes, and files and check anything ThreeStrands couldn't import. Click **Import Notes** to write the notes.

Files named by date in a `daily` folder become Daily Notes. Other files become regular notes. Links between imported notes keep working. Picture and file links inside the import folder come with the notes. Links outside it and internet pictures stay as links.

> **Note** Import keeps existing notes. Folder import skips notes you already have. If a file can't be read or is too long to sync, ThreeStrands reports it and keeps the current note open.

## Export Your Notes {#export-your-notes}

1. Open **Settings → Notes → Export to Markdown Folder…**.
2. Choose an empty folder. To update a previous export, choose its folder again and confirm. ThreeStrands replaces the files it previously wrote and keeps other files. It refuses folders that hold other content and have no previous export.

The export includes every note outside Trash, with linked pictures and files in `attachments`. Daily Notes use their date as the filename under `daily`. Other notes use their title under `notes`. The Markdown opens in apps such as Obsidian and Reflect. ThreeStrands uses the first few lines to match exported files to your notes later.

**Settings → Notes** also shows how much cross-device sync space your notes and attachments use.

## Publish a Note {#publish-a-note}

1. In **Settings → Notes → Publishing**, click **Set Up Publishing**. Enter your S3 API endpoint, region, bucket, and a dedicated folder. ThreeStrands saves the access key in this device's credential store. It needs permission to write and delete objects in that folder.
2. Set **Public Folder URL** to the HTTPS address readers use. For example, if your host serves the bucket root, `published-notes/page.html` might open at `https://notes.example.com/published-notes/page.html`. You can serve a private bucket through [CloudFront](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-restricting-access-to-s3.html) or an R2 publishing bucket through a [custom domain](https://developers.cloudflare.com/r2/buckets/public-buckets/).
3. Click **Publish Note** (the globe in the note header). Review the sharing details and select the files readers can download. Private note and app links appear as text. Images appear as descriptions and selected image files are available as downloads. Hidden YAML metadata stays private.
4. Click **Publish**, then **Copy Public Link** or **Open Public Link**.

- **Update the public note.** Reopen **Publish Note** and choose **Update Published Copy**. The link stays the same, and you choose the files to include each time.
- **Take it down.** Click **Unpublish** to remove the public page and downloads from storage. You can also remove the public copy from **Settings → Notes → Publishing** on the publishing device, even after deleting the original note.

> **Warning** Copies readers saved and versions your storage provider retains can persist after you unpublish. Configure the public host to honor `Cache-Control: no-store` so updates and removals take effect promptly.

## Share a File as a Link {#share-a-file-as-a-link}

Click **Copy Share Link** beside **Save** on a received attachment. ThreeStrands uploads the file to your storage and copies a link. Anyone with the link can download the original file until it expires. The storage host serves it as a download.

### Set up a private folder for shared files {#private-folder-for-shared-files}

Set up an S3-compatible destination in [Settings → Notes → Publishing](#publish-a-note). Use a long-lived key that can read, write, and delete objects only in the publishing folder and its sibling for shared files. For example, beside `published-notes/`, ThreeStrands uses `published-notes-shared-files/`. Stored filenames are random and reveal nothing about the file.

> **Warning** Keep the shared-files folder private. A file uploaded under a public publishing folder could stay accessible at its plain address. Keep the entire bucket from becoming public through a custom domain or an `r2.dev` address as well.

Before the first share and after changes to the destination or credentials, ThreeStrands uploads a test file. It checks that the file needs a signed link and that the link serves it as an attachment. The check only covers public addresses ThreeStrands can infer from your settings. If the check fails, the file stays unshared.

ThreeStrands refuses programs, scripts, installers, disk images, and files that contain a program or script. **Copy Share Link** explains why it is disabled, and the file is checked again at sharing time. Office files with macros, ZIP archives, and HTML or SVG files are accepted as downloads.

### Manage shared links {#manage-shared-links}

- **Choose an expiry.** A link lasts **three days** by default. The confirmation offers **1 day** and **7 days**. Choosing one issues a new link to the same copy. Earlier links keep their own expiry.
- **Copy a link again.** In **Settings → Notes → Publishing → Shared Links**, see the file's size and expiry. **Copy Link** uses the copy's current expiry.
- **Revoke a link.** **Stop Sharing** deletes the stored file immediately and revokes every link to it. Expired links stop working immediately. ThreeStrands deletes their files on its hourly cleanup when online, and keeps **Expired** and **Stopped** entries for 30 days.
- **Change the storage destination.** Confirm in Settings to delete all shared copies from the old destination before saving the new one. If any deletion fails, Settings keeps the old destination and reports how many copies to retry.

> **Tip** Set a storage lifecycle rule to delete objects in `<prefix>-shared-files/` after eight days. It can clean up copies this device couldn't delete. Shared links and their controls are available only on the device that shared them.

## Find a Note {#find-a-note}

Press <kbd>/</kbd> and type to search note titles and text. Press <kbd>Enter</kbd> to move to the results or <kbd>Esc</kbd> to clear the search and return to the list. Notes keeps your query and open note when you switch views.

- **Search the current tab.** Results follow **All Notes** or **Starred**.
- **Search Trash.** Click **Include Trash** to include trashed notes. Searching from **Trash** shows only trashed notes.
- **Search from anywhere.** In the command palette (<kbd>⌘/Ctrl + k</kbd>), matching notes appear below commands. Choose one to open it in **Notes**.

## Notes on Your Other Devices {#notes-on-your-other-devices}

With [cross-device sync](sync.html) on, notes are encrypted and sent to your other devices.

> **Note** Update every device first. An earlier version stops receiving changes once you write a note.

- **Text limits.** A note can hold about 96 KB of text, and all notes together about 3.5 MB. ThreeStrands warns you and keeps your text if a note is too long.
- **File limits.** Up to 2,000 pictures and files travel separately. They use space in your shared folder or bucket and are removed when you delete their note from Trash. Other devices download them after syncing.

### Resolve changes from another device {#resolve-note-changes}

- **Another device edited the note while you typed.** Saving pauses. Choose **Keep My Version** or **Use Other Version**. If the other device trashed the note, use **Restore and Keep My Text**. If it deleted the note, save your text in a new note.
- **Both devices changed a note before syncing.** The note names the other device and stays read-only until you choose. The note list marks it as waiting for a choice, and **Compare** shows the lines that differ. **Keep This Version** or **Use Other Version** settles the conflict on every device. **Keep Both** saves the other version as a new note.

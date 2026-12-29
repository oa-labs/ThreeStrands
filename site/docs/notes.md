---
title: Write Notes
nav: Notes
summary: Keep a note for each day and notes of your own, written in Markdown, linked to your mail, meetings, and contacts, and synced between your devices.
reviewed: 0.218.0
---

## Open Notes {#open-notes}

Click **Notes** in the sidebar or press <kbd>4</kbd>. The list on the left starts with **Today**, then the notes you changed most recently. Notes reopens the note you had open last. Pull down on the list to refresh it.

Star a note from the list, from the open note, or by pressing <kbd>s</kbd> when a note is focused. Once a note is starred, **All Notes** and **Starred** tabs appear above the list; press <kbd>Tab</kbd> or <kbd>Shift + Tab</kbd> to switch between them. In **Today**, press <kbd>Tab</kbd> to toggle the inline Daily Note beside your Planning Inbox, or click **Open in Notes** to edit it here.

Press <kbd>j</kbd> and <kbd>k</kbd>, or <kbd>↓</kbd> and <kbd>↑</kbd>, to switch notes, even when the list doesn't have focus. While you're writing, the arrow keys move the cursor instead. Drag the right edge of the list to make it wider or narrower. The side panel on the right resizes from its left edge; drag it past that edge or press <kbd>\\</kbd> to hide it, and press <kbd>\\</kbd> again to bring it back.

## Daily Notes {#daily-notes}

Every day has its own note. Pick a day in the side panel's calendar to open it; a dot marks each day you've written in.

<ts-shot scene="notes" alt="Today's daily note with meetings, a checklist, and a linked conversation, beside a calendar of days with notes and the day's events."></ts-shot>

Use the arrows beside the date, or press <kbd>-</kbd> and <kbd>=</kbd> as in **Calendar**, to step to the previous or next day, and press <kbd>t</kbd> for today's note. **Agenda** lists the day's events: **Add Note** on one adds the meeting to the note you're reading, and **Prepare** opens meeting preparation beside it (see [Meeting Notes](#meeting-notes)).

A day's note is created when you first write in it, so looking at a day leaves nothing behind.

## Write {#write}

Select a note and press <kbd>Enter</kbd>, or click in it, to write. Press <kbd>Esc</kbd> to go back to the list. While reading, <kbd>Space</kbd> and <kbd>Shift</kbd>+<kbd>Space</kbd> page through the open note, as they do for a message.

Notes are written in Markdown and formatted as you type: `**bold**` turns bold, `# ` starts a heading, and `- ` starts a list. Links open in your browser. Notes never load pictures or previews from the internet.

The Markdown formats use the same keyboard shortcuts as email:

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

Select text to format it; the shortcuts for the selection appear at the bottom of the note, as in the email composer. Press the same formatting shortcut again to remove the format. Notes stores plain Markdown, so email's underline and text color formats are unavailable.

To copy a whole note, use **Copy Note** in the note's header or **Copy Note** in the command palette (<kbd>⌘/Ctrl + k</kbd>). Apps that accept formatting get the formatted note, and plain-text apps get its Markdown.

Pasting formatted text, such as from Google Docs, an email, or a web page, keeps its headings, paragraphs, lists, bold, and italics. Press <kbd>⌘/Ctrl + Shift + v</kbd> to paste as plain text instead.

You can also [create tasks and checklists while you write](#note-tasks-and-checklists).

Paste or drag a picture or file into a note to add it. Pictures show in the note, and other files show as a small label with their size; click either to open it in its usual app. **Files** lists them too, beside your mail attachments. A note can hold files up to 20 MB each. A file stays with its note until you delete the note from Trash, even if you remove it from the text.

To make a note of your own, press <kbd>Shift</kbd>+<kbd>N</kbd> or click **New Note** and give it a title. Each title can be used once.

ThreeStrands saves a note a moment after you stop typing, and again when you leave it or close the app. Text you haven't saved yet stays on this device, so it's still there if the app closes unexpectedly.

## Create Tasks and Checklists {#note-tasks-and-checklists}

To create a task from a note, type `- ( ) Sample todo in a note` on its own line, or type `/` and choose **Task**. The task has a round checkbox in the note and appears in **Tasks** after the note saves. Checking it off in either place checks it off in both. In Markdown, `- (x) Sample todo in a note` marks it complete.

For a checklist that stays in the note, type `- [ ] Pack lunch` on its own line, or type `/` and choose **Checklist**. To send an existing checklist item to Tasks, open its menu under **Checklists and tasks** in the note's side panel and choose **Convert to Task**.

## Link Notes {#link-notes}

Type `[[` to link to another note: pick one from the list, or keep typing a title that doesn't exist yet. `[[Title|other words]]` shows the other words but still links to Title, and `[[2026-11-09]]` links to that day's note. Click a link to open its note; a link to a note that doesn't exist yet creates it.

When you rename a note, ThreeStrands changes the links to it in your other notes as soon as you leave the title. A note in Trash keeps its old links. So does a note that would become too long to sync, or one that was changed on two devices and is waiting for you to choose a version; ThreeStrands names those notes when it renames.

## Link Mail, Contacts, Tasks, and Events {#link-mail-contacts-tasks-and-events}

Type `@` at the start of a word to find a contact, an email conversation, or a task by name, address, subject, or participant, and link it. A contact link opens the contact's record, a conversation link opens the email, and a task link opens the task. An email address you type stays plain text. After opening a contact from a note, press <kbd>Escape</kbd> to return to the note with your search kept.

To start a note about a task, click **Add Note** in the task's details. You can also [create a task directly in a note](#note-tasks-and-checklists). To link a calendar event too, click the **+** beside **Links** in the side panel, or **Add link** when the note has no links yet. **Link to…** lets you choose a contact, conversation, task, or event and scroll or search through the list.

While reading a conversation in **Mail**, press <kbd>w</kbd> or choose **Add to Note…** from the conversation's **⋯** menu to add part of an email to a note. Select a passage first to quote it; otherwise the note gets a link to the conversation, and you can include the message's text. Choose the note (an upcoming meeting's note, today's note, a recent note, or a new one), tick any attachments or images to copy in, and press **Add to Note**. The notice offers **Open Note** and **Undo**. Images that an email loads from the web are not copied. A conversation, task, event, or contact that a note links to lists that note under **Notes** in its side panel, and a contact's details list the notes that mention them.

## Meeting Notes {#meeting-notes}

Click **Add Note** on a calendar event in **Calendar**, or on the day's events beside a daily note, to write a line about the meeting under **Meetings** in that day's note, such as "3:00 pm met with Dana for Monthly Review". The line links the event and each attendee's contact. Before adding it, you can change the **Meeting name** and the **Attendees**; your own addresses are left out.

On **Today**, each meeting’s note icon opens its existing note directly. If it has none, it adds the entry to the meeting’s daily note and opens that note at the meeting’s link. In **Agenda**, click **Prepare** beside a meeting (or use **Prepare Meeting** on the event link in **Links**) to show previous notes, related notes, conversations, open promises, files, and commitments beside the editor. **Close Preparation** or <kbd>Escape</kbd> returns to note details.

Lines are kept in time order, with any notes nested under a meeting staying with it.

Check **Create backlinked note** to also link a note named after the meeting for that day, such as "Operations Team Meeting - December 15th, 2026" — each occurrence gets its own note, and the date format is yours to choose in **Settings → Notes → Meeting note titles**. ThreeStrands says whether it will link an existing note or create a new one. Click **Add to Daily Note** to add the line; the message that follows offers **Open Note** and **Undo**.

When a meeting already has a note, its details offer **Open Note** instead of **Add Note**, and the calendar's note actions open that note rather than adding the meeting again. An event's details in **Calendar** list the notes about that meeting, and, for a recurring meeting, the notes from every other meeting in the series under **Series notes**, newest first.

After a meeting, **Review Follow-through** adds its decisions and actions to its note as one dated "Follow-through" item linking the meeting. Its tasks are ordinary note tasks that appear in **Tasks**. See [Follow Through After a Meeting](calendar.html#follow-through).

## Note Details {#note-details}

<ts-shot scene="notes-linked" alt="A project note with a checklist and a linked conversation, beside its Links, Checklists and tasks, and Backlinks from two daily notes and a meeting note."></ts-shot>

- **Links** lists the conversations, tasks, and events the note links to; choose one to open it.
- **Checklists and tasks** puts unfinished items first. Check one off here, or use its menu to read its full text or convert it between a checklist and a Task.
- **Backlinks** lists the notes that link to this one, each with the line the link is on.
- **Unlinked** lists links in this note to notes that don't exist yet; choose one to create it.
- **People** lists the contacts the note links to, and links whose title is the name of a saved contact; choose one to open them in Contacts.
- **Exclude from AI** stops the note's text from being used by AI features on this device or synced devices.

## Cleanup formatting {#cleanup-formatting}

Click the broom in the note header to preview repairs to imported bullets, such as lines starting with `\-`. The preview shows each changed passage before and after, side by side, as it will look; click **Show Markdown** to see the source. Click **Apply Cleanup** to save the preview.

If **Writing** is enabled in AI settings, **Suggest Formatting with AI** sends the open note’s text to your configured provider to suggest headings, bullets, numbered lists, and quotes. You can preview the suggestion before applying it. Notes marked **Exclude from AI** can still use local cleanup.

## Markdown Syntax {#markdown-syntax}

**Settings → Notes → Markdown Syntax** chooses how much of the Markdown you see. **Hide** shows only the formatting. **Hybrid** shows the Markdown characters around the cursor while you write. **Show** keeps them visible all the time. The choice applies to this device.

## Trash {#trash}

Press <kbd>#</kbd> in the list, or click the trash button beside the title, to move a note to Trash. **Trash** at the bottom of the list shows notes you've moved there. A note in Trash can be read but not changed; **Restore** brings it back, and **Delete Permanently** removes it from every device after you confirm.

## Import Your Notes {#import-your-notes}

To add one Markdown file, click **Import Note** beside **New Note**. Choose a `.md` or `.markdown` file; ThreeStrands adds it and opens it for writing. The title comes from `title:` in its front matter, then a leading heading, then the file name. If that title is already taken, a number is added. Each import makes a new regular note, leaving existing notes and daily notes as they are.

Linked pictures and files inside the Markdown file's folder come with it. Links outside that folder and pictures on the internet stay as links. If the note is too large or cannot be read, ThreeStrands shows the reason and leaves the current note open.

**Settings → Notes → Import Markdown Folder…** adds the notes in a folder you choose, such as your Reflect folder or an earlier export from ThreeStrands. First ThreeStrands reads the folder and tells you how many notes, daily notes, and files it found, and lists anything it can't import and why. Nothing changes until you click **Import Notes**.

Files named by date in a `daily` folder become daily notes, and every other Markdown file becomes a note, titled by its first heading. Links between your notes keep working, and pictures and files the notes link to come along. Notes you already have are skipped, so importing the same folder again adds nothing and never replaces your notes. A note too long to sync is listed rather than cut short.

## Export Your Notes {#export-your-notes}

**Settings → Notes → Export to Markdown Folder…** writes every note outside Trash to a folder you choose, as Markdown files that other apps such as Obsidian and Reflect can open. Daily notes go in a `daily` folder, named by date, the rest in `notes`, named by title, and their pictures and files in `attachments`, linked from the notes so they still open. Each file starts with a few lines naming the note, so a future version of ThreeStrands can match the files back to your notes.

Choose an empty folder. To update an export, choose the same folder again: ThreeStrands asks first, then replaces the files the last export wrote and leaves anything else in the folder alone. A folder that holds other files is refused.

Settings → Notes also shows how much of the space set aside for notes in cross-device sync they use, and how much their files take.

## Publish a Note {#publish-a-note}

In **Settings → Notes → Publishing**, click **Set Up Publishing** and enter the
S3 API endpoint, region, bucket, and a dedicated folder for public copies. Use an
access key that can write and delete objects in that folder. ThreeStrands saves
the key in this device’s credential store.

**Public Folder URL** is the HTTPS address where readers can reach that folder.
For example, if the public host serves the bucket root, a file at
`published-notes/page.html` in the bucket should open at
`https://notes.example.com/published-notes/page.html`. You can serve a private
Amazon S3 bucket through [CloudFront](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-restricting-access-to-s3.html)
or an R2 publishing bucket through a [custom domain](https://developers.cloudflare.com/r2/buckets/public-buckets/).

Click **Publish Note** (the globe in the note header), review the sharing details,
and select any files you want readers to download. Private note and app links appear
as text. Images in the note appear as their descriptions, and selected image
files are available as downloads. Hidden YAML metadata stays private.

Click **Publish**, then **Copy Public Link** or **Open Public Link**. To share
later edits, reopen **Publish Note** and choose **Update Published Copy**. The
link stays the same. Choose which files to include each time.

**Unpublish** removes the public page and its downloads from storage. You can
also remove public copies from **Settings → Notes → Publishing** on the device
that published them, even after deleting the original note. Configure your
public host to honor `Cache-Control: no-store` so changes and removals take effect
promptly. Copies readers saved and versions the storage provider retains can
persist.

## Share a File as a Link {#share-a-file-as-a-link}

Next to **Save** on a file attached to a received email, click **Copy Share Link**
(the link button). ThreeStrands uploads the file to your own storage and copies a
link to the clipboard in one step. Anyone with the link can download the file
under its original name until the link expires; the file is never shown inline
on the storage host. A new link lasts **three days** by default. The notice
that follows says when it expires and offers **1 day** and **7 days** instead:
picking one issues a fresh link for the same stored copy, without uploading the
file again. A link copied earlier keeps its own expiry. The notice also offers
**Stop Sharing**, which deletes the stored copy at once so every link to it
stops working.

Sharing uses the same publishing destination as [publishing a
note](#publish-a-note): set up an S3-compatible destination in
**Settings → Notes → Publishing** first. Temporary credentials are also
refused: use a long-lived access key that can read, write, and delete objects
only in the publishing folder and the shared-files folder below.

Shared files are stored in a sibling folder of the publishing folder:
`<prefix>-shared-files/`, such as `published-notes-shared-files/` beside
`published-notes/`. The object name is random and reveals nothing about the
file. Keep this folder **private**: published notes are public, so a shared
file under that folder could be downloaded permanently at its plain address.
ThreeStrands checks this before the first share to a destination, and again
whenever the destination or its credentials change, by uploading a small test
file and confirming that nobody can fetch it without a signed link and that a
signed link downloads it as an attachment. If the check fails, the file isn't
shared, and shared files are never made public as a fallback. Don't make the
whole bucket public, including through a custom domain or an `r2.dev` address:
the check only covers the public addresses it can work out from your settings.

Programs, scripts, installers, disk images, and files whose contents are a
program or script can't be shared: the **Copy Share Link** button is disabled
and says why, and the check runs again when the file is shared. Office files
with macros, ZIP archives, and HTML or SVG files can be shared; they are served
as downloads, never rendered by the storage host.

**Settings → Notes → Publishing** lists every shared file under **Shared
Links**, with its size and expiry. **Copy Link** copies a fresh link that lasts
until the copy's current expiry. **Stop Sharing** deletes the stored copy at
once, and every link to it stops working. When a link expires, ThreeStrands
deletes the stored copy the next time it runs its hourly cleanup; a copy can
stay in the bucket a little longer while this device is offline, but the link
has already stopped working. Deleted copies stay in the list as **Expired** or
**Stopped** for 30 days. Changing the publishing destination stops every
shared file automatically: Settings asks you to confirm, then deletes each
stored copy from the old storage before saving the new destination. If a
copy can't be deleted, the destination stays unchanged and the message says
how many copies couldn't be deleted, so you can try again.

As a backstop, add a storage lifecycle rule to the bucket that deletes objects
in `<prefix>-shared-files/` after 8 days. ThreeStrands doesn't need the rule
to work; it only covers copies this device couldn't delete itself. Shared
links and their list stay on this device: they aren't synced, and another
device can't see or stop them.

## Find a Note {#find-a-note}

Press <kbd>/</kbd> and type to search titles and note text. Search follows the active tab (**All Notes** or **Starred**) and leaves out notes in Trash unless you click the trash-can **Include Trash** toggle; while you're in **Trash**, it searches only trashed notes. Press <kbd>Enter</kbd> to go to the results and keep your search, or <kbd>Esc</kbd> to clear it and go back to the list. Notes keeps your search and the open note when you switch to another view.

The command palette (<kbd>⌘/Ctrl + k</kbd>) finds notes too: matching notes are listed below the commands, and choosing one opens it in **Notes**.

## Notes on Your Other Devices {#notes-on-your-other-devices}

With [cross-device sync](sync.html) on, notes travel to your other devices, encrypted like the rest of your synced data. Update every device first: an earlier version stops receiving changes once you write a note.

A note can hold about 96 KB of text, and all your notes together about 3.5 MB, so there's room for everything else that syncs. If a note is too long, ThreeStrands says so and keeps your text.

Pictures and files travel separately, so they don't count toward that space; your notes can hold up to 2,000 of them. Another device downloads them after it syncs, and a picture appears in the note once it arrives. Files take space in your sync storage, such as your shared folder or bucket, and leave it when you delete their note from Trash.

If a note changes on another device while you're typing, ThreeStrands stops saving and asks which version to keep: **Keep My Version** or **Use Other Version**. If the note was moved to Trash there, **Restore and Keep My Text** brings it back with your text. If it was deleted there, you can keep your text as a new note.

If two devices change the same note before they sync, the note says so, names the other device, and stays read-only until you choose. **Compare** shows the lines that differ. **Keep This Version** or **Use Other Version** settles it on every device, and **Keep Both** saves the other version as a new note. The note list marks notes waiting for a choice.

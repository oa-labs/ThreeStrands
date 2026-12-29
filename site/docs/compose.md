---
title: Writing Mail
nav: Writing Mail
summary: Write with rich text and snippets, keep context beside your draft, catch mistakes before you send, and undo or schedule delivery.
reviewed: 0.220.5
---

## Start a Message {#start-a-message}

Press <kbd>c</kbd> for a new message, or <kbd>r</kbd>, <kbd>a</kbd>, or <kbd>f</kbd> to reply, reply all, or forward.

- **Jump between fields:** click the **To** label, or press <kbd>⌘/Ctrl + Shift + o</kbd>, <kbd>⌘/Ctrl + Shift + c</kbd>, or <kbd>⌘/Ctrl + Shift + b</kbd> to move between **To**, **Cc**, and **Bcc**.
- **Move badges:** drag a recipient badge between **To**, **Cc**, and **Bcc**. Dragging a selected badge moves every selected badge.
- **Select badges:** click them, press <kbd>←</kbd> from the start of a field (<kbd>Shift</kbd> extends the selection), or press <kbd>⌘/Ctrl + a</kbd> to select every badge in the field. Then cut or copy them and paste into another field, or press <kbd>Delete</kbd> to remove them.
- **Choose the sending account:** new messages start from the account whose mailbox you are viewing. In **All accounts**, ThreeStrands remembers the last account you used. Use **From** to switch accounts or choose an alias for the current account.
- Gmail uses its default address for new messages and the addressed alias for replies. IMAP accounts with multiple sending addresses follow their **Default From address** ([sending addresses](mail-accounts.html#gmail-sending-addresses)).

In a reply, click **···** below your message to show the quoted text. You can edit it like the rest of your message.

In a forward:

- The original message appears below a **Forwarded message** bar.
- Click **Edit** on that bar to trim the message or add notes inside it. Editing simplifies some formatting and removes images loaded from the web.
- **Restore Original** brings back the message as you received it.

Drafts save automatically, a few seconds after you stop typing:

- On Gmail accounts, to your Gmail **Drafts**.
- On IMAP accounts, including Proton Mail Bridge, to the account's Drafts mailbox.

You can finish them in your mail provider's apps or in ThreeStrands on another computer, attachments included.

- Drafts you write in another app appear in **Drafts** here within a minute. On Gmail, a reply you started elsewhere shows at the end of its conversation with **Resume Draft**.
- If a draft changes both here and somewhere else before either is saved, the composer asks which version to keep.
- An IMAP account without a Drafts mailbox keeps its drafts on this computer.
- Press <kbd>Escape</kbd> to close the composer and keep the draft in **Drafts** (<kbd>g</kbd> then <kbd>d</kbd>). Closing an empty or untouched reply or forward discards the draft.

<ts-shot scene="reply" alt="Replying to a conversation, with recipient history and related tasks in the panel beside the draft."></ts-shot>

## Check Something While You Write {#check-something-while-you-write}

While writing, you can check your calendar or another email without losing your draft:

1. Press <kbd>⌘/Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> to show your calendar beside the draft. Press it again to hide it.
2. To look at another email, open it from the mail list. Your draft is saved, and **Return to Draft** appears above the conversation you are reading.
3. Click **Return to Draft**, or press <kbd>g</kbd> then <kbd>c</kbd> from anywhere, to continue where you left off.

ThreeStrands offers back the last draft you left without sending. Older ones stay in **Drafts**.

## Recipient Suggestions {#suggestions-for-people-you-email-together}

After you add someone, recipient suggestions put people you often email
alongside the To and Cc recipients first (marked **Often emailed with**, ahead
of pinned contacts). Focus an empty recipient field to see suggestions, or type
to search. A suggestion adds a person only when you choose it. Bcc recipients
do not influence these recommendations, and Bcc history is excluded. The ranking
uses cached sent-mail headers on this device; suggestions can differ between
devices with different cached history.

## Formatting {#formatting}

Formatting uses keyboard shortcuts:

| Format | Shortcut |
| --- | --- |
| Bold, italics, underline | <kbd>⌘/Ctrl + b</kbd>, <kbd>⌘/Ctrl + i</kbd>, <kbd>⌘/Ctrl + u</kbd> |
| Link | <kbd>⌘/Ctrl + k</kbd> |
| Text color (inside message body; jumps to Cc in header) | <kbd>⌘/Ctrl + Shift + c</kbd> |
| Strikethrough | <kbd>⌘/Ctrl + Shift + x</kbd> |
| Fixed-width | <kbd>⌘/Ctrl + Shift + m</kbd> |
| Numbered or bulleted list | <kbd>⌘/Ctrl + Shift + 7</kbd>, <kbd>⌘/Ctrl + Shift + 8</kbd> |
| Quote | <kbd>⌘/Ctrl + Shift + 9</kbd> |
| Code Block | <kbd>⌘/Ctrl + Shift + 0</kbd> |
| Indent or outdent a list item | <kbd>Tab</kbd>, <kbd>Shift + Tab</kbd>, or <kbd>⌘/Ctrl + ]</kbd>, <kbd>⌘/Ctrl + [</kbd> |
| Clear formatting | <kbd>⌘/Ctrl + \\</kbd> |
| Normal text | <kbd>⌘/Ctrl + 0</kbd> |

Press <kbd>⌘/Ctrl + Shift + v</kbd> to paste without formatting, in messages and signatures alike. Ordinary paste keeps the formatting.

- Typing `* ` starts a bulleted list. Typing `1. ` starts a numbered one.
- Typing ```` ``` ```` on its own line and pressing <kbd>Enter</kbd> starts a code block. It keeps its spacing and line breaks and arrives in a fixed-width font. Press <kbd>Enter</kbd> on an empty last line to continue writing normally.
- Paste an image to place it inline.
- Pasting a table keeps it as a formatted table, with bold text and column alignment kept. This works for Markdown tables, tables copied from a web page or chat, and tab-separated rows from a spreadsheet.

## Snippets {#snippets}

Snippets are reusable passages of text. Press <kbd>⌘/Ctrl + ;</kbd> in the message body to **Insert Snippet**. Type to find one, or type a new name to create it. Write `{first_name}` in a snippet to insert the first recipient's first name. Manage snippets in **Settings → Snippets**.

## Signatures {#signatures}

1. Open **Settings → Signatures** and choose **Add Signature**.
2. Paste an existing signature or write one in the visual editor. Use the toolbar for formatting, fonts, and colors. Click a logo to edit its size and description.
3. **More → Import…** imports pasted HTML or a file. Hosted HTTPS images keep their URLs by default. **Load Images** shows them while editing.

**Import from Gmail…** brings in a signature from an account signed in with Google. It isn't available on app-password Gmail or generic IMAP.

1. Preview it and give it a name.
2. Optionally make it the default for new messages.
3. **Image Options → Embed Remote Images** embeds small hosted images when you prefer that to keeping their URLs.

- Edit the **Plain Text** alternative separately, or choose **Regenerate from Signature** to rebuild it from the visual version.
- In **Default Signatures**, choose **Edit…** for an account (or **More (`⋯`) → Signature Defaults…**) and set separate defaults for **New Messages** and **Replies and Forwards**, including **No Signature**.
- Sending addresses can use the account defaults or their own choices.

<ts-shot scene="signatures" alt="The visual signature editor with formatted contact details, a formatting toolbar, and a separate plain-text alternative."></ts-shot>

While composing, use the compact signature picker below the message to switch or remove a signature. Replies with no signature hide the picker. Your signature’s hosted images appear automatically while composing.

## Sign a Message {#sign-a-message}

You can sign outgoing mail with an S/MIME certificate.

- **macOS and Windows:** ThreeStrands uses the certificates in your Keychain or Windows certificate store.
- **Linux:** import a `.p12` or `.pfx` file instead.
- Set one up per sending address, or sign from an address by default, under **Settings → Mail Accounts → Sending Addresses…** (see [Signing certificates](mail-accounts.html#signing-certificates)).
- To sign just one message, turn **Sign** on in the composer footer before sending.

> **Note** People who receive signed mail may reply with encrypted mail, which ThreeStrands can't open yet.

## Attachments {#attachments}

Click the paperclip (**Attach Files**) or press <kbd>⌘/Ctrl + Shift + a</kbd> to add files. Attachments can total up to 18 MB per message.

## Before You Send {#before-you-send}

The panel beside your draft shows recipient history, shared files, related tasks, upcoming meetings, and free times. Press <kbd>⌘/Ctrl + Shift + P</kbd> (or <kbd>F6</kbd>) to move between the draft and the panel, and <kbd>Tab</kbd> / <kbd>Shift + Tab</kbd> inside fields and controls.

Its **Before you send** section checks your draft on this computer and suggests fixes. It never blocks sending:

- The message says *attached*, but nothing is attached.
- There's no subject.
- An address looks like a typo of someone you've emailed before.
- It's your first email to someone, or the thread includes people outside your organization.
- You usually write to these people from a different account.
- Members of a group are visible in To or Cc, with an option to move them to Bcc.

With [AI assistance](ai.html) turned on:

- Click **Review** below your message to get feedback from **Draft Review** right away, using the writing profile you set for that account. Individual **Apply Edit** actions and **Undo Last Edit** are included.
- Add a goal and click **Review Again** if you want it to aim at something specific.
- **Draft Reply** (<kbd>⌘/Ctrl + j</kbd>) sits beside it in a reply, with intent choices matched to your Writing Profile.

When you start a draft via **Write Email** from a task or check-in, the header shows a **Completes:** chip and enables **Done by email**. Sending finishes contact check-ins automatically or shows a **Mark Done** notice on tasks.

## Send, Undo, and Send Later {#send-undo-and-send-later}

- **Send** with <kbd>⌘/Ctrl + Enter</kbd>. You have ten seconds to click **Undo Send**.
- **Send & Archive** in **Send options** sends and archives the conversation. Its shortcut is <kbd>⌘/Ctrl + Shift + Enter</kbd>.
- **Send Later…** in **Send options**, or <kbd>⌘/Ctrl + Shift + l</kbd>. Choose the date, time, and timezone, then **Send Later**.

> **Note** Scheduled mail is sent from the computer where you scheduled it. Keep ThreeStrands running there, and the computer awake and online. If the time passes while it's off, ThreeStrands asks you to confirm before sending.

## Sent and Edit as New {#sent-and-edit-as-new}

Open **Sent** from the folder menu, or press <kbd>g</kbd> then <kbd>s</kbd>, to find conversations you have sent messages in, including messages sent from other devices or webmail.

On a message you sent:

- Click **Edit as New** beside **Forward**, or press <kbd>Shift + c</kbd>. A fresh message keeps the subject, text, and attachments but clears the recipients, so you can send the same note to someone else.
- Forwarding a message keeps the forwarded copy in its original conversation.

## Outbox {#outbox}

The **Outbox** (<kbd>g</kbd> then <kbd>o</kbd>) holds mail that has not finished sending:

- the undo window (**Undo Send**),
- scheduled sends, and
- messages that failed or need a delivery check.

Finished sends move to **Sent**. Select an item to read it with its delivery status and actions above the message. From there you can click **Reschedule**, **Return to draft**, **Restore Draft**, **Send now**, or **Edit as New**.

If ThreeStrands can't confirm that a message was delivered, it offers **Check Sent Mail** rather than sending it again.

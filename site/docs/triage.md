---
title: Reading and Triage
nav: Reading and Triage
summary: Work through your inbox from the keyboard — archive what's done, label and filter the rest, and split high-volume mail into its own tabs.
reviewed: 0.218.0
---

## The Triage Loop {#the-triage-loop}

Single-letter shortcuts work whenever you're reading and no text field has focus.

1. Move through conversations with <kbd>j</kbd> and <kbd>k</kbd>.
2. Press <kbd>e</kbd> to archive a conversation once it's done.
3. Reply with <kbd>r</kbd>, reply all with <kbd>a</kbd>, or forward with <kbd>f</kbd>.
4. Turn anything that needs follow-up into a task with <kbd>d</kbd> (see [Tasks and Goals](tasks-and-goals.html)).
5. Save a passage or message into your notes with <kbd>w</kbd> (**Add to Note…**).

Archiving shows a *Conversation archived* notice with **Undo**.

- Press <kbd>Shift + e</kbd> (**Mark Not Done**) to bring a conversation back to the inbox.
- When [Inbox Assistants](inbox-assistants.html) are enabled, matched threads also show an assistant banner in the conversation side panel.

Reopen a long email you were partway through, such as a newsletter, and it picks up where you left off. Your place is kept on this computer for two days, and the email opens at the top again once you've read to the end or a new reply arrives.

## Everyday Actions {#everyday-actions}

| Action | Shortcut |
| --- | --- |
| Archive | <kbd>e</kbd> |
| Mark Not Done | <kbd>Shift + e</kbd> |
| Trash | <kbd>#</kbd> |
| Mark Spam / Not spam | <kbd>!</kbd> |
| Toggle Read | <kbd>u</kbd> |
| Toggle Star | <kbd>s</kbd> |
| Manage Labels | <kbd>l</kbd> |
| Add to Note… | <kbd>w</kbd> |
| Undo Last Action | <kbd>z</kbd> |

**Mark Spam** also blocks the sender, so their new mail goes straight to Spam. Undo or **Not spam** (<kbd>!</kbd> in **Spam**) unblocks them again. A blocked sender who sends nothing for six months is forgotten. Review or unblock senders in **Settings → Muted Senders**, under **Blocked Senders**.

The [keyboard shortcut reference](keyboard-shortcuts.html) lists everything else.

## Snooze {#snooze}

Press <kbd>h</kbd> or click **Snooze** to put a conversation aside, then choose when it returns:

- **Later Today** (<kbd>l</kbd>) — omitted late in the evening
- **Tomorrow** (<kbd>t</kbd>)
- **Next Week** (<kbd>w</kbd>)
- **Next Month** (<kbd>m</kbd>)
- **Pick Date & Time** (<kbd>p</kbd>)

Times use your computer's timezone. Checked conversations can be snoozed together; the confirmation offers **Undo**.

Snoozing also removes mail from Inbox in your other mail apps:

- Gmail and label-based IMAP archive the conversation, keeping it in All Mail.
- Other IMAP accounts move its inbox messages into the account's Archive folder.
- Mail remains available in All Mail or Archive and search.
- Read/unread status is preserved by default (see **Settings → Reading & Triage**).

To manage snoozed mail:

1. Open **Snoozed** from the folder menu, or press <kbd>g</kbd> then <kbd>z</kbd>. Return times appear beside each conversation, earliest first.
2. Select one and choose **Reschedule Snooze** or **Return to Inbox**. Returning a batch also offers Undo.

A pending return is cancelled when you archive, trash, or mark spam in ThreeStrands, or when trash or spam is observed at the provider. A new incoming reply ends the snooze when ThreeStrands receives it; your own sent mail does not.

Returns need a running, connected ThreeStrands:

- If the app was closed or offline, overdue mail returns automatically after reconnecting. No confirmation is needed.
- With encrypted sync enabled, another connected installation can handle the return after receiving the schedule. Without it, use the computer where you snoozed the conversation.
- Other email clients see archived mail — not a ThreeStrands return time or their own native Snoozed entry.
- IMAP keeps active snoozed conversations within reach even outside its usual archive sync window. When restoring on another computer or after rebuilding the provider cache, it can locate mail by Message-ID references.
- If the server cannot locate it, the return stays pending and the sync error explains why. A missing cache entry does not mean the email was deleted.

## Batch Actions {#batch-actions}

Press <kbd>x</kbd> to select the current conversation, or use the checkboxes. A toolbar shows how many are selected and offers these actions for all of them at once:

- Archive, Trash, Mark Spam, Mark Read or Unread, Star or Unstar, Labels, and Snooze
- Contextual actions such as **Not Spam** in Spam, **Restore** in Trash, **Return to Inbox** in Snoozed, and **Unstar** in Starred

## Filters {#filters}

Open **Filters** above the list to narrow the current mailbox. Each filter has a shortcut:

- **Unread** — <kbd>Shift + u</kbd>
- **Starred** — <kbd>Shift + s</kbd>
- **Important** — <kbd>Shift + i</kbd>
- **No Reply** — <kbd>Shift + r</kbd>, conversations you haven't replied to yet
- **Has attachments** — conversations with files, with or without search text

## Split Inboxes {#split-inboxes}

<ts-shot scene="split-inbox" alt="An inbox with Split Inbox tabs for newsletters and a client."></ts-shot>

Split Inboxes move high-volume mail into its own tab, so the main inbox stays focused on people.

1. Click the **Add split inbox** icon beside the conversation count, or open **Settings → Split Inboxes**.
2. Give it a name, choose the account, and pick **Match By**: **Sending Domain**, **Label**, or **Address Contains**.
3. Click **Add Split Inbox**.

Press <kbd>Tab</kbd> and <kbd>Shift + Tab</kbd> to move between tabs. Each routing split belongs to one account, so its tab appears when that account is in focus. Deleting a split never deletes mail.

Starred conversations also appear in an automatic **Starred** tab, including read and archived mail, so follow-ups stay easy to find. The tab hides while nothing is starred; turn off **Show Starred inbox automatically** in **Settings → Split Inboxes** to remove it.

**Settings → Split Inboxes → Add Saved Search** adds a reusable search to the same tab bar.

- Saved searches can belong to one account or **All accounts**, and can include archived mail.
- They show matching mail without routing it out of Main.
- Use the same settings section to rename, edit, reorder, and delete saved views.
- Saved searches and their tab positions stay on this computer. Existing routing splits retain their settings-transfer and sync behavior.

## Search {#search}

Press <kbd>/</kbd> in Mail to search local messages and, when online, older mail on the server. See [Search Your Mail](search.html) for operators, examples, Trash and Spam searches, and suggestions.

## Moving Around {#moving-around}

- Pull down at the top of the mail list to check the server for new mail in the selected account, or every account in **All accounts**.
- <kbd>0</kbd> opens Today, and <kbd>1</kbd>–<kbd>7</kbd> switch between Mail, Calendar, Tasks, Notes, Contacts, Files, and Agents.
- <kbd>\\</kbd> hides the side panel beside the conversation, and brings it back. You can also drag its left edge to resize it, or past that edge to hide it.
- <kbd>g</kbd> then <kbd>i</kbd>, <kbd>a</kbd>, <kbd>t</kbd>, <kbd>d</kbd>, <kbd>o</kbd>, or <kbd>s</kbd> goes to Inbox, All Mail, Trash, Drafts, Outbox, or Sent.
- <kbd>Escape</kbd> goes back after you jump from one conversation to another, for example from a task or a contact, and returns to Today after you open an email or event from it.

## Today {#today}

[Plan your day with Today](today.html): a Planning Inbox of tasks, starred emails, promises, and contacts beside the day's agenda or daily note. Press <kbd>0</kbd> to open it.

## Inbox Zero {#inbox-zero}

An empty inbox shows **Inbox zero** and when that account was last checked, or whether it needs reconnecting or could not be checked. The side panel links to **Today** for your agenda, tasks, and Keep in Touch reminders. If filters hid every conversation, use **Clear Filters** to bring them back.

<ts-shot scene="inbox-zero" alt="Inbox zero with a shortcut to Today."></ts-shot>

## Newsletter Controls {#newsletter-controls}

Newsletters and bulk mail show the sender’s **Recent emails** beside the message.

- Open the **Sender actions** menu (**⋯**) in its heading to **Archive N conversations in Inbox**, **Mute…** or **Unmute**, create a **New Split…**, or **Unsubscribe**.
- The section notes when the sender is already **Muted** or **Sorted into** a split. **Show more emails** sits on its own row below the list.
- **Archive** clears that sender’s existing inbox conversations, with **Undo**.
- **Mute** marks new mail read and archives it as it arrives. It can also archive existing inbox mail.
- Manage or unmute senders in **Settings → Muted Senders**. Muted senders are shared through encrypted sync when enabled; update all your devices to use them.

<ts-shot scene="newsletter" alt="A newsletter with its sender’s recent emails and unsubscribe, archive, mute, and split controls."></ts-shot>

## Unsubscribe {#unsubscribe}

Press <kbd>⌘/Ctrl + u</kbd> or use the reader's unsubscribe button. ThreeStrands asks before it:

- sends a one-click request,
- starts an unsubscribe email, or
- opens the sender's page.

It sends a one-click request only when the message's unsubscribe headers are verified. Otherwise it opens the web link or starts an email for you to send.

If a message’s unsubscribe header has no usable option, ThreeStrands looks for an unsubscribe link in the message itself and names the website it will open before you confirm.

## Trust and Attachment Warnings {#trust-and-attachment-warnings}

ThreeStrands checks each message for common email tricks and shows what it finds beside the sender's name. The checks run on your computer. Verifying the sender's signature also needs [lookups on the network](privacy.html#sender-signature-lookups).

- A small gray shield marks a **Known sender**: someone you write to or have saved as a contact, whose email is verified as coming from them. It is not a promise that every message is safe.
- An amber **Be careful** warning names what looks wrong, such as a familiar name used by a new address (**Name doesn't match the sender**), a **New sender** writing unexpectedly, a lookalike domain, a subject line that disguises words with look-alike letters, a misleading link, or a risky attachment from someone you have not written to.

- Hover over the shield or warning to see every finding and the sender details, or click it to keep them open.
- Sender warnings appear above the message itself, along with **Mark Spam** or **Not spam** actions in the banner. Familiar-name and name-sender mismatch warnings list both the sending and previously seen addresses; the warning beside the sender’s name does not repeat those details.
- For newsletters and other bulk mail with nothing to warn about, the side panel shows a **Sender checks** section with the same details.

If a warning is about mail you expected, such as a colleague writing from a new address:

1. Review the stated scope.
2. Choose **Trust this sender** in the warning banner above the message (or **Trust this address for this account** in the warning's details).

ThreeStrands remembers that sending address and its verified link destinations across verified mail from that sender over up to a year for this mail account, including a Reply-To address when shown, so matching verified mail gets a quieter assessment. Specific link or security warnings and changes in how the mail is delivered still warn. Confirmations sync to your other devices for the same mail account. Choose **Forget confirmation** in the side panel's **Sender checks** section to undo one.

- Choose **Show link** to find the link in the message.
- **Details** expands the sender checks, the sites links open, and tracking images.
- ThreeStrands verifies the sender's DKIM signature itself, so a sender is marked as verified without relying on what a mail server claims.
- If a message was not checked automatically, **Check Sender Signatures** in its Sender checks runs the check when you ask. See [Sender Signature Lookups](privacy.html#sender-signature-lookups) for the **Settings → Privacy** choice that controls automatic checks.
- Links in folded quoted history are left out of these warnings.
- Remote images remain blocked until you allow them, subject to your privacy settings.

<ts-shot scene="trust" alt="The warning's details explain a misleading link and offer a Show link action."></ts-shot>

Risky attachments, including programs, macro-enabled Office files, disk images, attached web pages, and disguised filenames such as invoice.pdf.exe, show a warning and reason before opening.

> **Warning** Risky attachments are never previewed.

## Signed Mail {#signed-mail}

Messages signed with S/MIME show in the Trust section whether the signature and the sender's certificate check out, with **View certificate** for the details.

- An invalid signature is flagged at the top of the message.
- Messages signed with S/MIME in the opaque format show their content instead of a `.p7m` attachment. The `smime.p7s` signature file no longer appears among a signed message's attachments.
- When you confirm a delivery on a message with a trusted S/MIME signature, the confirmation also applies to that sender's future messages, as it does for mail that passes DMARC.
- Checking a signature may need [lookups on the network](privacy.html#sender-signature-lookups).

## Files {#files}

[Find an attachment in Files](files.html), including filters, local stars, and safe previews on macOS and Windows.

## Mark as Read {#mark-as-read}

Open **Settings → Reading & Triage** and choose **Mark Read After Opening**:

- **Immediately** marks a conversation read as soon as you open it.
- **After a Delay** waits the number of seconds you choose, up to 60. If you move to another conversation sooner, the first one stays unread.
- **Never** leaves conversations unread until you mark them read with <kbd>u</kbd>.

Turn on **Mark Read When Archiving**, **Mark Read When Moving to Trash**, or **Mark Read When Snoozing** to mark conversations read as you handle them, including bulk actions and conversations you have not opened. These options are off by default, and Undo restores each conversation's earlier read status.

## What Opens Next {#what-opens-next}

**After Archiving or Moving to Trash** chooses what replaces the conversation you just handled. Marking spam follows the same choice.

- **Open Next Older** (the default) — the conversation below it in the list
- **Open Next Newer** — the one above
- **Return to List**

Turn on **Return Snoozed Conversations as Unread** to have snoozed conversations come back to the Inbox marked unread, even if you had read them before snoozing.

These preferences travel with encrypted settings transfer and portable preference sync.

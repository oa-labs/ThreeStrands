---
title: Search Your Mail
nav: Search
summary: Find messages locally and on the server with examples, operators, and search suggestions.
reviewed: 0.212.0
---

## Start a Search {#start-a-search}

Press <kbd>/</kbd> to search your mail.

- Search covers all mail, including archived conversations. Local results are ranked by relevance, biased toward recent messages.
- When you stop typing, ThreeStrands also asks the server for older mail.
- Results still in your inbox are marked **Inbox**. Click the **Search Only the Inbox** icon toggle beside the search box to search just your inbox.
- Trash and Spam are left out unless you add `in:trash`, `in:spam`, or `in:anywhere`. You can also scope directly with `in:inbox`, `in:sent`, or `in:archive`.

Narrow results with operators:

- `from:`, `to:`, `subject:`, `label:`, `in:`, and `has:attachment`
- `before:` and `after:` with dates in YYYY/MM/DD form
- `is:unread` and `is:starred`
- `to:` also finds mail where the person was on Cc or Bcc.
- Put a minus in front of a term to leave it out (`invoice -from:billing@example.com`). Use `OR` or braces for either-or (`from:ana OR from:bo`, or `{from:ana from:bo}`).

As you type, suggestions appear below the search box:

- Operator names.
- People from your contacts after `from:` or `to:`. Choosing someone with more than one address searches all of them.
- Your labels after `label:` or `in:`.
- Dates like **Past month** after `after:` or `before:`.

Use the arrow keys and <kbd>Enter</kbd>, or click, to choose one. <kbd>Escape</kbd> closes the suggestions. A second <kbd>Escape</kbd> clears the search.

Click the empty search box to see up to five **Recent searches**. They stay on this computer. A search enters history when you submit it with Enter, choose a recent search, save a named search, or open a search result. Moving focus away from the box does not add unfinished typing.

Your active mail search stays in place when you visit Contacts or another view. Return to Mail to continue searching; the search box regains focus. Click **Close Search** to clear the search and return to your inbox.


## Save a Search {#save-a-search}

1. Enter a mail search, then choose **Save Search** beside the search box.
2. Give it a name and choose **All accounts** or one connected account.
3. Check **Inbox Only** if you want the view limited to Inbox, along with any active quick filters (**Unread**, **Starred**, **Important**, and **No Reply**).

Saving does not change your current search or move mail.

<ts-shot scene="saved-search" alt="A saved Launch search open as a tab beside the Notifications and Newsletters split inboxes, listing launch conversations."></ts-shot>

- Each saved search gets a tab beside your Split Inboxes. Choose the tab to run the search against current mail, under its account scope — or **All accounts** for a merged view.
- Returning to **Main** clears the saved view’s search and quick filters.
- **All accounts** includes accounts you connect later.
- A search for a disconnected account stays listed in Settings. Reconnect the account, or edit the view’s scope, to use it again.

Choose **Saved Searches** beside the search box, or open **Settings → Split Inboxes**, to create, rename, edit, reorder, or delete saved-search views. Editing includes the query, account scope, Inbox Only, and quick filters.

- Typing in an open view changes the current search without rewriting its saved definition. Select its tab again to restore the saved criteria.
- Existing saved searches appear in the shared tab catalog automatically.

- Saved searches show matching mail without routing it out of **Main**.
- Saved searches and their positions among routing splits stay on this computer. They are not included in settings exports or cross-device sync.
- Local results and server coverage follow the same rules as an ordinary search.

## Search Examples {#search-examples}

| Find | Search |
| --- | --- |
| Invoices from one person | `invoice from:ana@example.com` |
| Mail you sent to someone, including Cc or Bcc | `to:bo@example.com` |
| Messages with files | `has:attachment` |
| Mail after a date | `after:2026/10/01` |
| Either of two senders | `{from:ana@example.com from:bo@example.com}` |
| Exclude a sender | `invoice -from:billing@example.com` |
| Look in Trash | `in:trash` |
| Include Trash and Spam | `in:anywhere` |

## Operator Reference {#operator-reference}

| Operator | Meaning |
| --- | --- |
| `from:` / `to:` | Sender or recipient; `to:` includes Cc and Bcc |
| `subject:` | Words in the subject |
| `before:` / `after:` | Date in YYYY/MM/DD form |
| `is:unread` / `is:starred` | Unread or starred mail |
| `label:` / `in:` | Label or mailbox (such as `in:inbox`, `in:sent`, `in:archive`, `in:trash`) |
| `has:attachment` | Mail with an attachment |
| `-term` | Leave out a term or operator |
| `OR` / `{ ... }` | Either alternative |

## Local Results and Older Mail {#local-results-and-older-mail}

- Local results are available offline for cached mail.
- Server results need a connection and valid account sign-in.

> **Note** A local search is not proof that older mail is absent from the server. [Retention](privacy.html#keep-mail-on-this-device) limits the cache, not the mail kept by your provider.

- IMAP server searches include All Mail and user folders, so mail stored outside your Inbox can be found too.
- Searches that reach a time, folder, or result limit show partial coverage and note any unsynced folders. Narrow the query or name a folder to search more precisely.
- If an IMAP server does not support exclusions (`-`) or `OR` queries directly, ThreeStrands falls back to local evaluation on cached mail.
- Supported label-based servers can also evaluate their native search syntax.

Search follows the current workspace:

- **Files:** filenames and senders
- **Contacts:** contacts
- **Notes:** [your notes](notes.html#find-a-note)

Return to **Mail** to use mail operators. If you still cannot find something, use [missing-message troubleshooting](troubleshooting.html#a-message-is-missing).

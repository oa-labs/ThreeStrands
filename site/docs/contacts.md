---
title: Contacts
nav: Contacts
summary: Keep profiles, groups, and Keep in Touch reminders for the people you write to, and bring your address book in or out with CSV or vCard.
reviewed: 0.220.5
---

## The Address Book {#the-address-book}

Press <kbd>5</kbd> for Contacts. ThreeStrands builds a record of who you correspond with from your mail. Save someone as a contact to add details, and press <kbd>Tab</kbd> to switch between **All Contacts**, **Keep in Touch**, and **Groups**.

<ts-shot scene="contacts" alt="A contact profile with addresses, notes, correspondence history, and shared files."></ts-shot>

Click **New Contact** to add someone in a short dialog. A profile can hold several email addresses, phone numbers, a role and company, location, birthday, links, notes (**About**), and a photo. Click the heart to make someone a favorite; favorites appear first. You can search contacts by name, email address, company, or phone digits, click a phone number card to copy or dial it, and convert between saved contacts and auto-discovered correspondence records cleanly.

A profile reads as plain text until you edit it, so typing a shortcut while browsing can't change it. Press <kbd>Enter</kbd>, click a field, or click the **Edit Contact** button to start editing. Press <kbd>⌘/Ctrl + Enter</kbd> or click **Save Contact** to save, and <kbd>Escape</kbd> to stop editing. If you switch to another contact with unsaved changes, ThreeStrands asks whether to **Discard** them or **Keep Editing**. If you leave Contacts, your edit waits for you to come back. **New Contact** and **New Group** are unavailable until you save or discard the edit.

On a contact profile, **Enhance With AI** (when AI is enabled) can summarize recent mail with that person into contact details and notes. In a conversation's side panel, **Upcoming meetings** shows scheduled events with the people on the thread alongside recent emails and shared files.

While composing or inviting, once someone is added, suggestions put people you email together first, marked **Often emailed with**, ahead of pinned contacts. Use **Select** to pick several contacts for bulk **Keep in Touch…**, **Add to Group…**, or **Merge…** actions. Contacts supports keyboard shortcuts including <kbd>j</kbd>/<kbd>k</kbd> or arrow keys to move through the list, <kbd>Tab</kbd>/<kbd>Shift + Tab</kbd> across tabs, <kbd>/</kbd> to search, <kbd>Shift + n</kbd> for a new contact, <kbd>Shift + g</kbd> for a new group, <kbd>Enter</kbd> to edit the selected contact, <kbd>⌘/Ctrl + Enter</kbd> to save, <kbd>\\</kbd> to toggle the detail pane, and <kbd>Escape</kbd> to return to the previous item.

The conversation side panel's recent emails and shared files follow the message you are reading or the recipients you are writing to.

A contact's details list, under **Notes**, the notes that mention them, such as a [meeting line](notes.html#meeting-notes) or an `@` link. Choose one to open it in **Notes**.

## Mac Contacts {#mac-contacts}

On macOS, open **Contacts → Manage Contacts… → Mac Contacts…**, choose **Allow Mac Contacts…**, grant access, then choose which address books to use. None are selected automatically. Sources may include iCloud, Google, and other accounts already configured in Apple Contacts; ThreeStrands does not ask for additional Google authorization.

Selected contacts contribute names, email addresses, phone numbers, companies, and job titles to Contacts and recipient suggestions. Photos, birthdays, and Apple lists are not connected in this version. **Never suggest this address** still controls autocomplete.

Apple Contacts stays read-only. Changes you save in ThreeStrands create independent local profiles; refreshing cannot overwrite their details, notes, groups, or reminders. Saved profiles follow your existing export and encrypted sync settings. Source-only contacts and the connection settings stay on this Mac.

Use **Refresh now** to update immediately; automatic refresh runs every two minutes while the app is running. **Disconnect Mac Contacts** removes downloaded entries and connection settings while keeping profiles you saved. Revoking permission in **System Settings → Privacy & Security → Contacts** clears downloaded entries on the next connection status check or automatic refresh.

## Groups {#groups}

Click **New Group** to name a group in a short dialog, then **Add Members**. Use **Rename…** on a group to change its name. Give a group its own color and icon when you create it, or with **Edit…** on the group; they show on the group in **Contacts** and in recipient suggestions, and sync to your other devices. **Email Group** starts a new message to everyone in the group. Typing a group's name in To or Cc also offers the whole group, which expands into individual recipients.

When you choose **Add Members**, existing members and your pending selections
help prioritize people you often email together. Recommendations use cached
sent-mail history across accounts on this device, and never select or save a
member for you. Different devices may suggest different people; learned
relationships are excluded from encrypted sync.

### Recent Emails {#group-recent-emails}

Select a group to see **Recent Emails** in its side panel. It lists conversations with any current member from mail cached on this computer, including sent messages. The list follows your selected mail account; choose all accounts to see conversations across accounts. Changing group membership updates the history.

Click a conversation to open it and see who else took part, then return to the group and use **Add Members** for anyone you want to include. Expand the list to see more of the loaded conversations, or choose **Load older emails** when available. Contacts remembers your selected person separately in **All Contacts** and **Keep in Touch**, and your selected group in **Groups**, when you return from Mail.

## Keep in Touch {#keep-in-touch}

Set a **Keep in Touch** frequency on a profile, from weekly to yearly or a custom number of days. Email in either direction counts as being in touch. The Keep in Touch view groups people as Overdue, Due Today, This Week, and Later, and shows upcoming birthdays.

Use **Mark Contacted** when you've talked another way, or **Snooze** a reminder for a while. Sending an email to someone due for a check-in also marks their check-in complete. The Contacts icon in the sidebar shows how many people are due. Due reminders also appear in **Today** (<kbd>0</kbd>) beside your tasks and agenda; click a person to open their profile.

## Merge Duplicates {#merge-duplicates}

Click **Select**, choose two or more contacts, and choose **Merge…**. Pick the profile to keep; addresses, phone numbers, notes, links, favorites, and groups are combined.

## Import and Export {#import-and-export}

Open **Manage Contacts…**:

- **Import CSV or vCard…** shows a preview first. Records that share an email address with an existing contact are skipped.
- **Export CSV or vCard…** writes an unencrypted file of your saved profiles. Photos, groups, and Keep in Touch settings aren't included.
- **Manage recipient suggestions…** stops an address from being suggested when you write, on this computer only.

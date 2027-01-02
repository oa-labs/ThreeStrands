---
title: Manage Mail Accounts
nav: Mail Accounts
summary: Connect, recognize, reconnect, and remove accounts without confusing local setup with other devices.
reviewed: next
---

## Connect an Account {#connect-an-account}

Start in Getting Started and choose the connection that matches your mail:

- [**Google Workspace Gmail**](getting-started.html#google-workspace-gmail) — connect with your organization’s OAuth client.
- [**Personal Gmail with an app password**](getting-started.html#gmail-with-an-app-password)
- [**Outlook.com / Microsoft 365**](getting-started.html#outlook-and-microsoft-365) — IMAP/SMTP with Microsoft OAuth2.
- [**Another IMAP account**](getting-started.html#connect-an-imap-account)
- **Proton Mail** needs [Bridge](proton-bridge.html).
- **Calendar** connects separately under [**Settings → Calendar Accounts**](calendar.html#connect-google-calendar). Google Calendar and Microsoft Calendar each have their own connection there.

Archiving and labels depend on your server:

- **Label-based archiving:** archived mail stays in All Mail and keeps its other labels. Setup does not require a separate Archive mailbox for those accounts.
- **Other IMAP accounts:** use their chosen Archive mailbox.
- **Native label support** (including Gmail via IMAP): **Manage Labels** lets you create, rename, and delete labels and apply or remove them without configuring a label folder container. Enter a full nested path to create a nested label.
- **Folder-based IMAP servers:** **Manage Folders…** lets you create folders and map keyword labels.

## Gmail Sending Addresses {#gmail-sending-addresses}

These steps apply to Workspace Gmail connected with OAuth. For **Gmail with an app password**, use [IMAP Sending Addresses](#imap-sending-addresses).

Add and verify each alias in Gmail's **Settings → Accounts → Send mail as**. ThreeStrands discovers aliases when it syncs. To update immediately after changing them in Gmail:

1. Open **More actions (`⋯`) → Aliases…** (or **Sending Addresses…**) in **Settings → Mail Accounts**.
2. Click **Refresh from Gmail**.

- **Only a primary address?** Open **More actions (`⋯`) → Aliases…** to find the instructions and refresh control.
- **Accounts with aliases** show the full list, including the default address and any Reply-To destination.
- **Custom Reply-To on the primary address** stays visible even when the alias controls are collapsed.
- ThreeStrands reads these settings using your existing Gmail connection; it does not create or verify aliases for you.

Choose an address in the composer's **From** menu:

- New messages use Gmail's default address.
- Replies choose the matching address in the original message's recipients or delivery headers.
- Each address can have its own defaults in **Settings → Signatures**.
- Primary-account sender names still use your ThreeStrands settings; alias names and Reply-To destinations come from Gmail.

Delivery checks behave differently in these cases:

- **Offline:** previously discovered addresses work offline, and drafts preserve the selected address across restarts and server-draft sync.
- **Removed from Gmail:** an address removed from Gmail stays visible as unavailable in an existing draft so you can choose another.
- **Before delivery:** ThreeStrands checks that an alias is still verified. An unreachable Gmail connection keeps the message queued, and a removed alias stops delivery so you can return it to Drafts and choose a current address.
- **Scheduled messages** wait for alias verification too.

Each computer refreshes its own verified sending addresses. The cache stays out of settings exports and encrypted sync. A Gmail plus-address appears only if it's a verified Send mail as address.

## IMAP Sending Addresses {#imap-sending-addresses}

1. Under **Settings → Mail Accounts**, open **More actions (`⋯`) → Sending Addresses…** to add any additional addresses your mail server lets you send from.
2. Choose the **Default From address** for new messages and optionally set a **Reply-To** for each address.

- A reply uses a matching sending address from the original message when one is available. The default applies when there is no match.
- Expand **Advanced settings** on the account card to choose **Save sent messages**, or use **Edit server settings…** to update credentials or ports.
- **If a connection drops during a send:** **Check Sent Mail** can confirm submission when your mail server saves its own copy and ThreeStrands finds a unique match. A missing copy leaves delivery uncertain.

## Signing Certificates {#signing-certificates}

Each sending address can sign outgoing mail with an S/MIME certificate. Under **Settings → Mail Accounts**, open **More actions (`⋯`) → Sending Addresses…**. The **Signing** section shows the certificate found for each address — who it names, who issued it, and when it expires — or **No signing certificate for this address.**

- **macOS and Windows:** ThreeStrands uses the certificates in your Keychain or Windows certificate store; there is nothing to import.
- **Linux:** click **Import Certificate…**, choose a `.p12` or `.pfx` file, enter the file's password, and click **Import**. **Remove Certificate** removes a certificate you imported on Linux.
- **Sign by Default:** turn this on to sign mail from that address without touching the per-message **Sign** control in the composer (see [Sign a Message](compose.html#sign-a-message)).
- **Several certificates match:** pin one with the **Signing Certificate** picker; **Automatic** uses the certificate expiring last.

> **Note** People who receive signed mail may reply with encrypted mail, which ThreeStrands can't open yet.

## Switch and Recognize Accounts {#switch-and-recognize-accounts}

- **Recognize an account:** in **Settings → Mail Accounts**, set an **Account Nickname**, **Sender Name**, and avatar color.
- **More actions (`⋯`) menu:** **Signature Defaults…**, **Aliases…** (on Workspace Gmail), **Sending Addresses…** (on IMAP), **Change Google Sign-in Setup…**, **Change Microsoft Entra client…**, **Switch to Gmail via IMAP…**, **IMAP Editing Device…** (with Replicated Sync), and **Disconnect…**.
- **Reorder accounts:** use the **Reorder accounts** arrows to move an account up or down.
- **Switch accounts:** choosing an account in the sidebar switches to that account while keeping your current view open. Click the selected account again to open Mail; the combined view shows all accounts.
- **Keyboard shortcuts:** <kbd>⌘/Ctrl + 1</kbd> through <kbd>⌘/Ctrl + 9</kbd> follow the account order, and <kbd>⌘/Ctrl + 0</kbd> shows all accounts.

## Organizations {#organizations}

- **Join with a code:** open **Settings → Organizations** and choose **Enter Join Code…** if your administrator gave you a code.
- **Group mailboxes on this device:** choose **Add Local Organization…** to group mailboxes and give them a shared logo on this device.
- **For administrators:** the **For Organization Administrators** section covers team updates and Google sign-in setup.
- **Link mailboxes:** in **Mail Account Links**, choose an organization for each work mailbox you want to link. Gmail and IMAP accounts both work. A linked mailbox shows the organization’s logo in the sidebar and **Mail Accounts** when a logo is available.

To add a logo, use **Choose Logo…** to upload a PNG up to 128 KB and 512 × 512 pixels. The organization and its mailbox links are stored on this computer. To share a logo with teammates, [set up team updates](google-workspace.html#live-organization-channels) and save an update after changing or removing the logo.

## Reconnect an Account {#reconnect-an-account}

If an account needs attention, open **Settings → Mail Accounts** and click **Reconnect**, then:

- **Workspace Gmail:** sign in with the mailbox already connected here.
- **Outlook.com / Microsoft 365:** reconnect via Microsoft sign-in. Use **More actions (`⋯`) → Change Microsoft Entra client…** to switch Entra clients.
- **Gmail with an app password or another IMAP account:** review the password and server settings. You can also change an IMAP password under **Advanced settings → Edit server settings…**.
- **After reconnecting:** review missed scheduled sends in **Outbox** and check Sent before retrying an uncertain delivery.

### Change a Gmail OAuth client {#change-a-gmail-oauth-client}

If you originally connected Workspace Gmail through ThreeStrands’ public Gmail sign-in, or your administrator gave you a replacement client:

1. Open **Settings → Mail Accounts → ⋯ → Change Google Sign-in Setup…** for the existing account.
2. Import or select the organization’s client, click **Sign in with Google**, and choose the same mailbox in the browser.
3. Repeat on each computer that uses the account.

The update keeps local mail, drafts, and queued sends.

### Switch an existing Gmail account to IMAP {#switch-gmail-to-imap}

> **Warning** **Before switching**, check that drafts you want to keep appear in Gmail and save anything you need from local drafts and **Outbox**. Review scheduled sends and pending mail changes. Switching clears these items from the account on this computer. Mail stored in Gmail stays there, and other computers keep their connections.

1. For an existing Gmail OAuth account or a Gmail address set up as generic IMAP, open **Settings → Mail Accounts → ⋯ → Switch to Gmail via IMAP…**.
2. Enter a [Google app password](getting-started.html#gmail-with-an-app-password), choose **Test Connection**, and review the changes before you confirm **Switch to Gmail via IMAP**.
3. Choose a Gmail label for each Split Inbox that needs one and check any task links flagged for review.

## Accounts on Other Devices {#accounts-on-other-devices}

Accounts imported or learned through encrypted sync do not transfer credentials. To use one here:

- Under **On Your Other Devices**, choose **Set Up Here** for the accounts you want on this computer and authenticate them.
- **Workspace Gmail:** select or import the organization client on this computer and sign in again.
- **IMAP accounts synced across devices:** pick which device handles mailbox edits under **More actions (`⋯`) → IMAP Editing Device…** (or in [Sync](sync.html)).

## Remove an Account {#remove-an-account}

Send or copy anything you still need from **Drafts** and **Outbox** before disconnecting an account.

> **Warning** Opening **More actions (`⋯`) → Disconnect…** and removing it deletes everything ThreeStrands kept for the account on this computer, including its mail, drafts, messages waiting in the **Outbox**, attachments you opened, and older backup copies of your mail; it does not delete the mailbox at your provider.

With [Replicated Sync](sync.html):

- **Disconnect this device** keeps your drafts and Outbox here for when you set the account up again.
- **Remove on all devices** clears the same from every synced computer.

To remove all ThreeStrands data from a computer, see [Remove Everything From This Computer](privacy.html#remove-everything).

- Removal is not a substitute for deleting mail at the provider or erasing exported files.
- For problems receiving mail, [start with Diagnostics](troubleshooting.html#mail-stopped-arriving) instead of removing the account first.

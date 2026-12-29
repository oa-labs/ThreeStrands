---
title: Connect Proton Mail Bridge
nav: Proton Mail Bridge
summary: Use the local Bridge servers and review their certificates before connecting.
reviewed: 0.220.5
---

## Before You Start {#before-you-start}

Run Proton Mail Bridge on the same computer as ThreeStrands and sign in to Bridge. Use the local IMAP and SMTP credentials it provides. Use the Bridge preset or enter settings manually, since automatic discovery can't find Bridge.

## Enter Bridge Settings {#enter-bridge-settings}

1. Open your account's mailbox details in Bridge.
2. In **Settings → Mail Accounts**, choose **Add Account → IMAP Account**, then click the **Proton Mail Bridge** quick preset (or expand **Server Settings** to enter details manually).
3. Choose Bridge's security modes first so custom local ports stay intact. Then copy these values from Bridge:
   - Host (usually `127.0.0.1`)
   - IMAP (`1143`) and SMTP (`1025`) ports
   - Username and Bridge password
4. Check each certificate before trusting it:
   1. Click **Check IMAP Certificate** and review the certificate against the local server you intended to connect to. Use **Trust This IMAP Certificate for This Server** only after checking it.
   2. Repeat the SMTP certificate check for the outgoing server.
5. Choose **Test and Save**. Then, under **Map Your Mailboxes**, verify:
   - **Sent**, **Archive**, **Drafts**, **Trash**, **Junk / Spam**, **All Mail (Aggregate)**
   - **Label Storage** (or **Label Container Mailbox**)

To configure extra aliases, see [IMAP Sending Addresses](mail-accounts.html#imap-sending-addresses).

## If the Certificate Changes {#if-the-certificate-changes}

The account pauses until you review the new certificate:

1. Review **Outbox**. Queued messages can go out as soon as trust is restored.
2. In **Settings → Mail Accounts**, click **Reconnect** or choose **Advanced settings → Edit server settings…**. Leave the password blank to keep the saved Bridge password.
3. Confirm that Bridge is running and the certificate is for the intended local server before trusting it.

## If Connection Fails {#if-connection-fails}

- Keep Bridge running.
- Recheck its displayed credentials and security modes, including both server ports.
- Use [mail troubleshooting](troubleshooting.html#mail-stopped-arriving) for account and Diagnostics checks.

> **Warning** A normal Proton password will not work here. Do not disable certificate checks to bypass an unexplained change.

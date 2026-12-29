---
title: Connect Proton Mail Bridge
nav: Proton Mail Bridge
summary: Use the local Bridge servers and review their certificates before connecting.
reviewed: 0.220.5
---

## Before You Start {#before-you-start}

1. Run Proton Mail Bridge on the same computer as ThreeStrands and sign in there.
2. Use Bridge's local IMAP and SMTP credentials, not your Proton account password.

> **Note** Automatic server discovery cannot find Bridge, so enter its settings manually below.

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

1. Open **Settings → Mail Accounts** and click **Reconnect**, or expand **Advanced settings** and choose **Edit server settings…** to inspect and re-trust it. Leave the password field blank to keep the saved Bridge password.
2. Check that Bridge is running and that you are connecting to the intended local server before trusting a replacement.

Messages waiting to send can go out once trust is restored. Review **Outbox** first if they are no longer wanted.

## If Connection Fails {#if-connection-fails}

- Keep Bridge running.
- Recheck its displayed credentials and security modes, including both server ports.
- Use [mail troubleshooting](troubleshooting.html#mail-stopped-arriving) for account and Diagnostics checks.

> **Warning** A normal Proton password will not work here. Do not disable certificate checks to bypass an unexplained change.

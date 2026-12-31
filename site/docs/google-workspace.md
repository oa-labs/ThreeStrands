---
title: Set Up Google Workspace for ThreeStrands
nav: Google Workspace Setup
summary: Create an internal Desktop OAuth app for Workspace Gmail and distribute it to your team, with optional Workspace Calendar access.
reviewed: 0.221.2
---

Set this up once for your Google Workspace organization. Each teammate uses your organization’s OAuth client and signs in to their own mailbox in Google. If your administrator already gave you a file or join code, [connect your mailbox in Getting Started](getting-started.html#google-workspace-gmail).

## Create an Internal OAuth App for Gmail {#create-an-internal-oauth-app}

1. In Google Cloud, create or select a project owned by your Workspace organization. [Enable the Gmail API](https://developers.google.com/workspace/guides/enable-apis) in that project.
2. In **Google Auth Platform**, configure **Branding** with your app name and support information. Under **Audience**, choose **Internal**. If **Internal** is unavailable, check that the project belongs to the intended Workspace organization. [Google’s consent setup guide](https://developers.google.com/workspace/guides/configure-oauth-consent).
3. Under **Clients**, choose **Create client**, select **Desktop app**, and download the resulting JSON. [Google’s desktop client instructions](https://developers.google.com/workspace/guides/create-credentials#desktop-app).
4. If your organization restricts app access, review **Security → Access and data control → API controls** in the Google Admin console. Use the new OAuth client ID to find the app and apply the access policy for the users who should connect. [Google Workspace app access controls](https://knowledge.workspace.google.com/admin/apps/control-which-apps-access-google-workspace-data).
5. Test with a Workspace mailbox before distributing the client:
   1. Open **Settings → Mail Accounts → Add Account → Work Gmail**, import the JSON, and sign in with that mailbox.
   2. Confirm that mail syncs and that you can send and apply a label.

> **Warning** Avoid choosing **External** as the audience: an unverified External app triggers Google’s “App is not verified” warning and expires refresh tokens every 7 days in Testing mode.

> **Note** If sign-in hangs in the browser, ensure firewalls or VPNs allow the local loopback callback (`http://127.0.0.1`).

ThreeStrands requests these scopes. Each user authorizes their own mailbox. [Gmail API scopes](https://developers.google.com/workspace/gmail/api/auth/scopes).

- `openid` and `email` to identify the account
- `https://www.googleapis.com/auth/gmail.modify` to read, send, archive, and label mail

## Share the Client With Your Team {#share-the-client}

Choose how to share the client with your team:

- **Share the JSON file:** send the downloaded JSON through your organization's private distribution channel.
- **Share a code instead:**
  1. Choose **Import Google Setup File…** under **Settings → Organizations → For Organization Administrators**.
  2. Next to the setup, choose **Share Google Setup…** and share the code or its QR code privately.
  3. Teammates enter the code under **Enter Join Code…**.

Send teammates the [Workspace Gmail connection steps](getting-started.html#google-workspace-gmail). Employees import the client and authorize mail on each computer.

> **Warning** Keep the OAuth JSON, join code, and QR image private. Treat them as credentials.

An organization join code provides OAuth setup. A [Replicated Sync join code](sync.html#add-another-computer) adds a device to a sync group.

## Enable Google Calendar for Your Organization’s Client {#enable-google-calendar}

Use this option if your organization requires its own Calendar OAuth app:

1. Enable the **Google Calendar API** in the project for the chosen client.
2. Users connect Calendar and authorize these scopes:
   - `openid` and `email`
   - `https://www.googleapis.com/auth/calendar.readonly`
   - `https://www.googleapis.com/auth/calendar.events`

The Calendar connection has its own consent even when you use the same organization client for mail and calendar. [Calendar API scopes](https://developers.google.com/workspace/calendar/api/auth) · [Connect a Workspace calendar](calendar.html#connect-workspace-calendar).

## Share Team Updates {#live-organization-channels}

1. Open **Settings → Organizations**.
2. Start team updates:
   - On an existing organization's card, choose **Set Up Team Updates…**.
   - To start from scratch, choose **Set Up a New Team…** under **For Organization Administrators**.
3. Choose an optional PNG logo and select a shared folder, HTTPS URL, or S3-compatible bucket your teammates can read.
4. Under **Google Sign-in Setups to Share**, select a saved setup or choose **Import Google Setup for This Team…** to import the desktop app JSON. The selected setups appear by name on the organization's card.

> **Note** ThreeStrands signs the update file with a hybrid post-quantum signature (`Ed25519` + `ML-DSA-65`) for new team channels and enables encryption by default. Restrict access to your team and use read-only credentials for teammates where applicable.

To publish an update:

1. On the organization's card, choose **Prepare Update…** to choose or import a Google sign-in setup for an existing team. The saved update includes your selected Google setups and your organization's logo.
2. Save it:
   - **Shared folder:** use **Save to Shared Folder**.
   - **HTTPS or S3:** use **Save Update File…** and upload the file to the configured location. An HTTPS update URL must return the update file directly.

To share it with teammates:

1. Choose **Share Team Join Code…** and share it privately.
2. Teammates paste the code in **Enter Join Code…** and choose **Enable Team Updates**.
3. ThreeStrands checks for updates automatically; teammates can also select **Check for Updates**. They can then pick which mailboxes show the logo under [**Mail Account Links**](mail-accounts.html#organizations).

When a replacement client becomes available, each teammate uses **Change Google Sign-in Setup…** and signs in again with the same account. Verify mail and any affected Calendar connections before retiring the old client in Google Cloud. See [change a Gmail OAuth client](mail-accounts.html#change-a-gmail-oauth-client).

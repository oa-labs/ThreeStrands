# Microsoft Entra App Registration Setup

Developer reference for registering a public Microsoft Entra (Azure AD) app for ThreeStrands' Outlook.com / Microsoft 365 IMAP and SMTP OAuth2 (`OAUTHBEARER` / `XOAUTH2`) flow and Microsoft Graph Calendar sign-in.

Implementation lives in `src-tauri/crates/core/src/auth.rs` (`OAuthProvider::Microsoft`), `src-tauri/crates/core/src/provider/imap/{connection.rs, smtp.rs}`, `src-tauri/crates/core/src/calendar/microsoft/`, `src-tauri/src/commands/microsoft_oauth.rs`, `src-tauri/src/commands/calendar.rs`, `src/MicrosoftImapSetup.tsx`, `src/MicrosoftOAuthClientPicker.tsx`, and `src/CalendarAccountsSettings.tsx`. Architecture context is in [IMAP design](imap-design.md#microsoft-oauth2-xoauth2--oauthbearer).

## 1. Create the App Registration

In the **Microsoft Entra admin center** → **Identity** → **Applications** → **App registrations** → **New registration**:

| Field | Value |
| --- | --- |
| **Name** | e.g. `ThreeStrands` (or your org's internal name) |
| **Supported account types** | **Accounts in any organizational directory and personal Microsoft accounts** (for `common`, covering both M365 and Outlook.com) — or **Accounts in this organizational directory only** for a single-tenant org client |
| **Redirect URI** | Platform: **Mobile and desktop applications** · URI: `http://localhost/oauth/callback` |

Notes on the redirect URI:

- At runtime, ThreeStrands binds an ephemeral port on `127.0.0.1` (plus best-effort `::1`) and sends `http://localhost:<port>/oauth/callback`.
- Register `http://localhost/oauth/callback` (no port) under **Mobile and desktop applications**. Entra allows arbitrary ephemeral loopback ports for native desktop apps on `localhost`.
- Use `localhost`, **not** `127.0.0.1` (ThreeStrands sends `localhost` for Microsoft Entra).
- Do **not** create a client secret. ThreeStrands is a public PKCE (S256) client.
- Under **Authentication → Advanced settings**, leave **Allow public client flows** (ROPC / device-code flow) **Off**; authorization code + PKCE does not use it.

## 2. Configure Delegated API Permissions

Under **Manage → API permissions → Add a permission → Microsoft Graph → Delegated permissions**:

1. Under **OpenId permissions**:
   - `openid`
   - `email`
   - `profile`
   - `offline_access`
2. Search for and add:
   - `IMAP.AccessAsUser.All`
   - `SMTP.Send`
   - `Calendars.ReadWrite` (Microsoft Graph, for calendar accounts)

> **Note:** Look under **Microsoft Graph**, not **Office 365 Exchange Online**. In the Entra portal, **Office 365 Exchange Online** under *APIs my organization uses* only exposes daemon **Application** permissions (`IMAP.AccessAsApp`, `SMTP.SendAsApp`) and does not appear at all on tenants without an Exchange Online license.

At runtime, Entra v2.0 uses dynamic consent, so ThreeStrands still requests the full Exchange Online resource scope URLs on both authorization/token exchange and token refresh:

```text
openid email profile offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send
```

It never mixes Microsoft Graph mail scopes (`Mail.Read`, `Mail.Send`, etc.) into the same token request because Exchange Online IMAP/SMTP and Microsoft Graph are separate resources.

Calendar sign-in is a separate OAuth grant under the same app registration:

```text
openid email profile offline_access https://graph.microsoft.com/Calendars.ReadWrite
```

Mail (`outlook.office.com`) and Calendar (`graph.microsoft.com`) use separate tokens and keychain domains while reusing the same Entra client registration, and their resource scopes are never mixed in one token request. Connecting one never widens the other.

For single-tenant organizational registrations, click **Grant admin consent** if your tenant restricts user consent for Exchange Online permissions or for `Calendars.ReadWrite`.

## 3. Exchange Online Mailbox / Tenant Prerequisites

Even with a valid OAuth token, Exchange Online rejects IMAP or SMTP if the protocols are disabled:

- **IMAP** must be enabled on the mailbox (`Set-CASMailbox -Identity user@domain -ImapEnabled $true`).
- **Authenticated SMTP** must be enabled at the tenant or mailbox level (`Set-CASMailbox -Identity user@domain -SmtpClientAuthenticationDisabled $false`).

## 4. Publisher Domain Verification (`.well-known/microsoft-identity-association.json`)

For the multi-tenant built-in app registration (showing a verified publisher name on the consent screen), Microsoft requires hosting:

```text
https://<publisher-domain>/.well-known/microsoft-identity-association.json
```

In this repository:

- Source file: [`site/public/.well-known/microsoft-identity-association.json`](../site/public/.well-known/microsoft-identity-association.json)
- Build output: Vite copies `site/public/**` directly into `site/dist/.well-known/microsoft-identity-association.json`.
- Deployment: pushes to `master` touching `site/**` (or `.github/workflows/site.yml`) run [`.github/workflows/site.yml`](../.github/workflows/site.yml), which uploads `site/dist` via `actions/upload-pages-artifact@v5` with **`include-hidden-files: true`** (required because the action excludes dot-prefixed directories like `.well-known/` from its tar archive by default, while still excluding `.git` and `.github`) and deploys via `actions/deploy-pages@v5`. Because the workflow uses artifact-based Pages deployment rather than Jekyll, no `.nojekyll` file is needed.
- Automated check: `tests/site/site.spec.ts` verifies the built site serves `./.well-known/microsoft-identity-association.json` with HTTP `200`, `application/json`, and the expected `associatedApplications` payload.

### Apex vs. `www` Redirect Caveat

Microsoft Entra requires a **direct HTTP `200 OK`** response (no `301`/`302` redirect) with `Content-Type: application/json` at the exact publisher domain configured in Entra.

If GitHub Pages is configured with custom domain `www.threestrands.app`, the apex domain `threestrands.app` may return a `301` redirect to `www.threestrands.app`, causing Entra verification on `threestrands.app` to fail. Check before clicking **Verify and save domain** in Entra:

```sh
curl -i https://threestrands.app/.well-known/microsoft-identity-association.json
curl -i https://www.threestrands.app/.well-known/microsoft-identity-association.json
```

If `threestrands.app` redirects to `www.threestrands.app`, either set the publisher domain in Entra to `www.threestrands.app` or configure the apex domain to serve `200 OK` directly.

## 5. Wire the Client into ThreeStrands

### Option A: Runtime org client (Settings UI)

1. Open **Settings → Mail Accounts → Add Account → Outlook.com / Microsoft 365**.
2. Choose **Add Microsoft Entra Client…**.
3. Enter:
   - **Client ID:** Application (client) ID GUID from the Entra overview page.
   - **Tenant ID:** `common` (default, for multi-tenant + Outlook.com), `organizations`, `consumers`, a tenant GUID, or `<tenant>.onmicrosoft.com`.
   - **Display Name:** friendly label shown in ThreeStrands.
4. Click **Connect with Microsoft** to run the browser PKCE flow and verify both IMAP and SMTP over TLS before saving.

Accounts bound to a saved client can be switched to another client (or back to the built-in default) from the account's **More actions → Change Microsoft Entra client…** menu.

The saved Entra client (and the `THREESTRANDS_MICROSOFT_CLIENT_ID` built-in) is shared between **Settings → Mail Accounts** and **Settings → Calendar Accounts**: connect a Microsoft calendar from **Settings → Calendar Accounts → Connect Microsoft Calendar**, and switch its client from the calendar card's **More actions → Change Microsoft Entra Client…** menu. An organization client saved in either place appears in both.

### Option B: Build-time / local-dev built-in public client

Pass the public client ID (and optional tenant, defaulting to `common`) when building or running `pnpm tauri dev`:

```sh
THREESTRANDS_MICROSOFT_CLIENT_ID="<application-client-id-guid>" \
THREESTRANDS_MICROSOFT_TENANT_ID="common" \
pnpm tauri dev
```

No client secret is used or accepted.

### Default Endpoints

| Protocol | Host | Port | Security |
| --- | --- | --- | --- |
| IMAP | `outlook.office365.com` | `993` | Implicit TLS |
| SMTP | `smtp.office365.com` | `587` | STARTTLS |

Expand **Custom Server Settings** in the setup flow to override hosts, ports, security modes, or certificate pins (for sovereign clouds or local test servers).

## 6. Troubleshooting

| Symptom | Cause & fix |
| --- | --- |
| `AADSTS50011` (redirect URI mismatch) | Register `http://localhost/oauth/callback` under **Mobile and desktop applications** (not `127.0.0.1`, not **Web**, no hardcoded port). |
| `AADSTS7000218` (request body must contain `client_assertion` or `client_secret`) | The redirect URI was added under **Web** instead of **Mobile and desktop applications**. Move it to the desktop platform. |
| `AADSTS65001` / consent required | Missing **Grant admin consent** in a tenant that blocks user consent for `IMAP.AccessAsUser.All` / `SMTP.Send` / `Calendars.ReadWrite`. |
| SMTP `535 5.7.139` | Authenticated SMTP is disabled on the tenant or mailbox (`SmtpClientAuthenticationDisabled = $true`). Enable it in Exchange admin center or PowerShell. |
| Browser callback hangs or times out | Local firewall/VPN is blocking loopback connections to `http://localhost:<port>/oauth/callback` (`127.0.0.1` / `::1`). |
| Publisher verification fails despite file existing | `curl -i` shows a `301`/`302` redirect (e.g. apex → `www`), wrong `Content-Type`, or the push to `master` has not finished deploying `.github/workflows/site.yml`. |

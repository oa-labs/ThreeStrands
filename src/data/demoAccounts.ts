import type {
  Account,
  CalendarAccount,
  GoogleOAuthClientSummary,
  MicrosoftOAuthClientSummary,
  ImapAttachmentDownloadMode,
  ImapCertificateChanges,
  ImapConnectionSettings,
  ImapMailboxMapping,
  ImapSendingOptions,
  ManagedOrgChannelSummary,
  OrgSubscriptionSummary,
  OrganizationSummary,
  ParsedGoogleOAuthFile,
  SendingIdentity,
  SyncStatus,
} from "../domain";
import type { MailClient } from "./clientTypes";

type Sources = {
  /** Mail accounts shared with the rest of the demo client; setup actions replace the whole list. */
  accounts(): Account[];
  setAccounts(accounts: Account[]): void;
  calendarAccounts(): CalendarAccount[];
  googleOAuthClients(): GoogleOAuthClientSummary[];
  setGoogleOAuthClients(clients: GoogleOAuthClientSummary[]): void;
  microsoftOAuthClients(): MicrosoftOAuthClientSummary[];
  setMicrosoftOAuthClients(clients: MicrosoftOAuthClientSummary[]): void;
  listIdentities(account: string): Promise<SendingIdentity[]>;
};

/** Sync, mail accounts, organizations and IMAP setup for the browser demo. */
export function createDemoAccounts(sources: Sources): Pick<MailClient,
  | "sync" | "flushPending" | "syncStatus" | "mailSyncActivity" | "prioritizeAccount"
  | "retryFailedMutations" | "dismissSyncProblems" | "recoveryStatus" | "googleAuthStatus"
  | "listGoogleOAuthClients" | "pickGoogleOAuthClientFile" | "stageGoogleOAuthOrgCode"
  | "saveStagedGoogleOAuthClient" | "cancelStagedGoogleOAuthClient" | "renameGoogleOAuthClient"
  | "deleteGoogleOAuthClient" | "exportGoogleOAuthOrgCode" | "listMicrosoftOAuthClients"
  | "saveMicrosoftOAuthClient" | "renameMicrosoftOAuthClient" | "deleteMicrosoftOAuthClient"
  | "connectMicrosoftImapAccount" | "listOrganizations" | "addOrganization"
  | "removeOrganization" | "pickOrganizationLogo" | "chooseOrganizationLogo" | "removeOrganizationLogo"
  | "setMailAccountOrganization" | "listOrgSubscriptions" | "pollOrgSubscriptionNow"
  | "unsubscribeOrgChannel" | "listManagedOrgChannels" | "createManagedOrgChannel"
  | "publishManagedOrgChannel" | "exportManagedOrgJoinCode" | "deleteManagedOrgChannel"
  | "connectGoogle" | "disconnectGoogle" | "listAccounts" | "addAccount" | "removeAccount"
  | "discoverImapSettings" | "probeImapCertificate" | "probeSmtpCertificate" | "testAndSaveImapAccount"
  | "previewGmailImapSwitch" | "switchGmailToImap" | "discoverImapMailboxes"
  | "commitImapMailboxMapping" | "finishImapAccountSetup" | "refreshGmailAliases"
  | "getImapSendingOptions" | "setImapIdentities" | "setImapServerSavesSent"
  | "resetImapSentCopyDetection" | "getImapAttachmentDownloadMode" | "setImapAttachmentDownloadMode"
  | "getImapConnectionSettings" | "checkImapCertificateChanges"
  | "updateImapConnection" | "reconnectAccount" | "setAccountDisplayName" | "setAccountNickname"
  | "setAccountColor" | "reorderAccounts"> {
  const status: SyncStatus = {
    state: "idle",
    lastSuccessfulSync: null,
    cursor: "demo",
    pendingMutations: 0,
    failedMutations: [],
    quarantinedMessages: [],
    error: null,
  };
  let stagedGoogleOAuthClient: ParsedGoogleOAuthFile | null = null;
  let stagedOrganizationId: string | null = null;
  let organizations: OrganizationSummary[] = [];
  let orgSubscriptions: OrgSubscriptionSummary[] = [];
  let managedOrgChannels: ManagedOrgChannelSummary[] = [];
  const attachmentModes = new Map<string, ImapAttachmentDownloadMode>();

  return {
    async sync() {
      status.lastSuccessfulSync = new Date().toISOString();
      return { ...status };
    },
    async flushPending() {
      return { ...status };
    },
    async syncStatus() {
      return { ...status };
    },
    async mailSyncActivity() {
      return [];
    },
    async prioritizeAccount() {},
    async retryFailedMutations() {
      return { ...status };
    },
    async dismissSyncProblems() {
      return { ...status };
    },
    async recoveryStatus() {
      return null;
    },
    async googleAuthStatus() {
      return {
        configured: sources.googleOAuthClients().length > 0,
        connected: sources.accounts().some((account) => account.provider === "gmail"),
        calendarConnected: sources.calendarAccounts().some((account) => account.status === "connected"),
        gmailConfigured: sources.googleOAuthClients().length > 0,
        calendarConfigured: sources.googleOAuthClients().length > 0,
        bundledCalendar: false,
        envOverride: false,
        microsoftOAuthConfigured: sources.microsoftOAuthClients().length > 0,
        bundledMicrosoft: false,
      };
    },
    async listGoogleOAuthClients() {
      return sources.googleOAuthClients().map((client) => ({
        ...client,
        mailAccounts: sources.accounts()
          .filter((account) => account.provider === "gmail" && account.oauthClientId === client.clientId)
          .map((account) => account.email),
        calendarAccounts: sources.calendarAccounts()
          .filter((account) => (account.provider ?? "google") === "google" && account.oauthClientId === client.clientId)
          .map((account) => account.email),
      }));
    },
    async pickGoogleOAuthClientFile() {
      stagedOrganizationId = null;
      stagedGoogleOAuthClient = {
        clientId: `demo-${sources.googleOAuthClients().length + 1}.apps.googleusercontent.com`,
        suggestedName: `Workspace OAuth ${sources.googleOAuthClients().length + 1}`,
        projectId: `workspace-${sources.googleOAuthClients().length + 1}`,
        alreadyExists: false,
      };
      return structuredClone(stagedGoogleOAuthClient);
    },
    async stageGoogleOAuthOrgCode(code) {
      const compact = code.replace(/\s+/g, "");
      if (!compact.startsWith("TSORG1-") || compact.length <= "TSORG1-".length) {
        throw new Error("This isn't a ThreeStrands organization join code.");
      }
      stagedOrganizationId = crypto.randomUUID();
      stagedGoogleOAuthClient = {
        clientId: `demo-org-${sources.googleOAuthClients().length + 1}.apps.googleusercontent.com`,
        suggestedName: `Workspace Org ${sources.googleOAuthClients().length + 1}`,
        projectId: `workspace-org-${sources.googleOAuthClients().length + 1}`,
        alreadyExists: false,
      };
      return structuredClone(stagedGoogleOAuthClient);
    },
    async saveStagedGoogleOAuthClient(displayName) {
      if (!stagedGoogleOAuthClient) throw new Error("No OAuth JSON file is staged to save.");
      const trimmed = displayName.trim();
      if (!trimmed) throw new Error("Enter a name for this OAuth client.");
      const client: GoogleOAuthClientSummary = {
        clientId: stagedGoogleOAuthClient.clientId,
        displayName: trimmed,
        projectId: stagedGoogleOAuthClient.projectId,
        createdAt: new Date().toISOString(),
        secretAvailable: true,
        orgId: stagedOrganizationId,
        mailAccounts: [],
        calendarAccounts: [],
      };
      if (stagedOrganizationId) {
        organizations.push({
          orgId: stagedOrganizationId, orgName: trimmed, logoDataUrl: null,
          managesUpdates: false, receivesUpdates: false, mailAccounts: [],
        });
      }
      stagedGoogleOAuthClient = null;
      stagedOrganizationId = null;
      sources.setGoogleOAuthClients([...sources.googleOAuthClients().filter((item) => item.clientId !== client.clientId), client]);
      return structuredClone(client);
    },
    async cancelStagedGoogleOAuthClient() {
      stagedGoogleOAuthClient = null;
      stagedOrganizationId = null;
    },
    async renameGoogleOAuthClient(clientId, displayName) {
      const trimmed = displayName.trim();
      if (!trimmed) throw new Error("OAuth client display name cannot be empty");
      const target = sources.googleOAuthClients().find((item) => item.clientId === clientId);
      if (!target) throw new Error("Google OAuth client not found");
      target.displayName = trimmed;
      return structuredClone(target);
    },
    async deleteGoogleOAuthClient(clientId) {
      sources.setGoogleOAuthClients(sources.googleOAuthClients().filter((item) => item.clientId !== clientId));
    },
    async listMicrosoftOAuthClients() {
      return sources.microsoftOAuthClients().map((client) => ({
        ...client,
        mailAccounts: sources.accounts()
          .filter((account) => account.provider === "imap" && account.oauthClientId === client.clientId)
          .map((account) => account.email),
        calendarAccounts: sources.calendarAccounts()
          .filter((account) => account.provider === "microsoft" && account.oauthClientId === client.clientId)
          .map((account) => account.email),
      }));
    },
    async saveMicrosoftOAuthClient(clientId, tenantId, displayName) {
      if (!clientId.trim()) throw new Error("Enter a Microsoft Entra client ID.");
      if (!displayName.trim()) throw new Error("Enter a name for this Microsoft Entra client.");
      const client: MicrosoftOAuthClientSummary = {
        clientId: clientId.trim(),
        tenantId: tenantId.trim() || "common",
        displayName: displayName.trim(),
        createdAt: new Date().toISOString(),
        orgId: null,
        mailAccounts: [],
        calendarAccounts: [],
      };
      sources.setMicrosoftOAuthClients([...sources.microsoftOAuthClients().filter((item) => item.clientId !== client.clientId), client]);
      return structuredClone(client);
    },
    async renameMicrosoftOAuthClient(clientId, displayName) {
      const trimmed = displayName.trim();
      if (!trimmed) throw new Error("Microsoft Entra client display name cannot be empty");
      const target = sources.microsoftOAuthClients().find((item) => item.clientId === clientId);
      if (!target) throw new Error("Microsoft Entra client not found");
      target.displayName = trimmed;
      return structuredClone(target);
    },
    async deleteMicrosoftOAuthClient(clientId) {
      const inUse = [
        ...sources.accounts().filter((account) => account.oauthClientId === clientId).map((account) => account.email),
        ...sources.calendarAccounts()
          .filter((account) => account.provider === "microsoft" && account.oauthClientId === clientId)
          .map((account) => account.email),
      ];
      if (inUse.length > 0) throw new Error(`This Microsoft Entra client is still used by ${inUse.join(", ")}.`);
      sources.setMicrosoftOAuthClients(sources.microsoftOAuthClients().filter((item) => item.clientId !== clientId));
    },
    async connectMicrosoftImapAccount(request) {
      const palette = ["#00A4EF", "#6D4AFF", "#00ACC1", "#FF7043"];
      const email = request.expectedEmail?.trim() || `demo-microsoft-${sources.accounts().length + 1}@example.com`;
      const client = request.oauthClientId
        ? sources.microsoftOAuthClients().find((item) => item.clientId === request.oauthClientId)
        : undefined;
      const account: Account = {
        email,
        displayName: null,
        color: palette[sources.accounts().length % palette.length]!,
        status: "connected",
        provider: "imap",
        labelModel: "imapKeywords",
        sortOrder: sources.accounts().length,
        connectedAt: new Date().toISOString(),
        lastSyncedAt: null,
        onThisDevice: true,
        oauthClientId: request.oauthClientId ?? null,
        oauthClientName: client?.displayName ?? null,
        oauthClientMissing: false,
        imapAuthMethod: "microsoft_oauth",
      };
      sources.setAccounts([...sources.accounts().filter((item) => item.email !== email), account]);
      return structuredClone(account);
    },
    async exportGoogleOAuthOrgCode(clientId, orgName) {
      const target = sources.googleOAuthClients().find((item) => item.clientId === clientId);
      if (!target) throw new Error("Google OAuth client not found.");
      if (!target.secretAvailable) {
        throw new Error(
          "The OAuth client secret is missing on this device. Re-import its JSON file before exporting an organization join code.",
        );
      }
      const label = (orgName?.trim() || target.displayName).slice(0, 24);
      return `TSORG1-demo-${encodeURIComponent(label)}`;
    },
    async listOrganizations() {
      return structuredClone(organizations.map((org) => ({
        ...org,
        managesUpdates: managedOrgChannels.some((channel) => channel.orgId === org.orgId),
        receivesUpdates: orgSubscriptions.some((sub) => sub.orgId === org.orgId),
      })));
    },
    async addOrganization(name) {
      organizations.push({
        orgId: crypto.randomUUID(), orgName: name.trim(), logoDataUrl: null,
        managesUpdates: false, receivesUpdates: false, mailAccounts: [],
      });
    },
    async removeOrganization(orgId) {
      organizations = organizations.filter((org) => org.orgId !== orgId);
    },
    async pickOrganizationLogo() {
      return null;
    },
    async chooseOrganizationLogo() {
      return false;
    },
    async removeOrganizationLogo(orgId) {
      const org = organizations.find((item) => item.orgId === orgId);
      if (org) org.logoDataUrl = null;
    },
    async setMailAccountOrganization(email, orgId) {
      if (!sources.accounts().some((account) => account.email === email)) throw new Error("Mail account not found.");
      for (const org of organizations) {
        org.mailAccounts = org.mailAccounts.filter((accountEmail) => accountEmail !== email);
        if (org.orgId === orgId) org.mailAccounts.push(email);
      }
    },
    async listOrgSubscriptions() {
      return structuredClone(orgSubscriptions);
    },
    async pollOrgSubscriptionNow(orgId) {
      const target = orgSubscriptions.find((item) => item.orgId === orgId);
      if (!target) throw new Error("Organization subscription not found.");
      target.lastPolledAt = new Date().toISOString();
      target.lastError = null;
      return structuredClone(target);
    },
    async unsubscribeOrgChannel(orgId) {
      orgSubscriptions = orgSubscriptions.filter((item) => item.orgId !== orgId);
    },
    async listManagedOrgChannels() {
      return structuredClone(managedOrgChannels);
    },
    async createManagedOrgChannel(request) {
      const orgId = request.orgId ?? crypto.randomUUID();
      const organization = organizations.find((org) => org.orgId === orgId);
      const orgName = organization?.orgName ?? request.orgName.trim();
      const logoDataUrl = request.logoPngBase64 ? `data:image/png;base64,${request.logoPngBase64}` : null;
      if (!organization) {
        organizations.push({ orgId, orgName, logoDataUrl, managesUpdates: false, receivesUpdates: false, mailAccounts: [] });
      } else if (logoDataUrl) {
        organization.logoDataUrl = logoDataUrl;
      }
      const created: ManagedOrgChannelSummary = {
        orgId,
        orgName,
        verifyKeyHex: "11".repeat(32),
        hasReadKey: request.encrypted,
        sourceKind: request.sourceKind,
        sourceSummary:
          request.sourceKind === "https"
            ? `HTTPS · ${request.httpsUrl ?? "https://org.example/org.cbor"}`
            : request.sourceKind === "folder"
              ? `Folder · ${request.folderPath ?? "/tmp/org"}`
              : `S3 · ${request.s3Bucket ?? "org-bucket"}`,
        pollIntervalSecs: request.pollIntervalSecs ?? 3600,
        publishedRevision: 0,
        lastPublishedAt: null,
        clientIds: request.clientIds,
        createdAt: new Date().toISOString(),
      };
      managedOrgChannels = [...managedOrgChannels, created];
      return structuredClone(created);
    },
    async publishManagedOrgChannel(orgId, clientIds, rotateSigningKey) {
      const target = managedOrgChannels.find((item) => item.orgId === orgId);
      if (!target) throw new Error("Managed organization channel not found.");
      target.publishedRevision += 1;
      target.lastPublishedAt = new Date().toISOString();
      if (clientIds) target.clientIds = [...clientIds];
      if (rotateSigningKey) target.verifyKeyHex = "22".repeat(32);
      return { channel: structuredClone(target), outputPath: "/tmp/org-manifest.cbor" };
    },
    async exportManagedOrgJoinCode(orgId) {
      const target = managedOrgChannels.find((item) => item.orgId === orgId);
      if (!target) throw new Error("Managed organization channel not found.");
      return `TSORG1-live-${encodeURIComponent(target.orgId)}`;
    },
    async deleteManagedOrgChannel(orgId) {
      managedOrgChannels = managedOrgChannels.filter((item) => item.orgId !== orgId);
    },
    async connectGoogle() {
      status.lastSuccessfulSync = new Date().toISOString();
      return { ...status };
    },
    async disconnectGoogle() {},
    async listAccounts() {
      return structuredClone(sources.accounts());
    },
    async addAccount(provider, oauthClientId) {
      const palette = ["#4285F4", "#34A853", "#EA4335", "#FBBC05", "#9C27B0", "#00ACC1", "#FF7043", "#5C6BC0"];
      const client = oauthClientId
        ? sources.googleOAuthClients().find((item) => item.clientId === oauthClientId)
        : undefined;
      const account: Account = {
        email: `demo-${sources.accounts().length + 1}@example.com`,
        displayName: null,
        color: palette[sources.accounts().length % palette.length]!,
        status: "connected",
        provider,
        // Gmail has full labels; a bare demo IMAP account (added without the
        // setup flow that chooses label storage) has none.
        labelModel: provider === "gmail" ? "gmailLabels" : "imapNoUserLabels",
        sortOrder: sources.accounts().length,
        connectedAt: new Date().toISOString(),
        lastSyncedAt: null,
        onThisDevice: true,
        oauthClientId: oauthClientId ?? null,
        oauthClientName: client?.displayName ?? null,
        oauthClientMissing: false,
      };
      sources.setAccounts([...sources.accounts(), account]);
      return structuredClone(account);
    },
    async removeAccount(email) {
      sources.setAccounts(sources.accounts().filter((account) => account.email !== email));
      for (const org of organizations) org.mailAccounts = org.mailAccounts.filter((accountEmail) => accountEmail !== email);
    },
    async discoverImapSettings() {
      // The demo backend has no network; always fall through to manual setup.
      return null;
    },
    async probeImapCertificate(host) {
      // A plausible self-signed probe so the cert-trust UI can be exercised
      // in the demo without a real server.
      return {
        certificate: {
          subject: `CN=${host}`,
          issuer: `CN=${host}`,
          sha256Fingerprint:
            "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:" +
            "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99",
        },
        trustedByPlatform: false,
      };
    },
    async probeSmtpCertificate(host) {
      // A plausible self-signed probe so the cert-trust UI can be exercised
      // in the demo without a real server.
      return {
        certificate: {
          subject: `CN=${host}`,
          issuer: `CN=${host}`,
          sha256Fingerprint:
            "BB:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:" +
            "BB:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99",
        },
        trustedByPlatform: false,
      };
    },
    async testAndSaveImapAccount(request) {
      const palette = ["#6D4AFF", "#00ACC1", "#FF7043", "#5C6BC0"];
      const account: Account = {
        email: request.email,
        displayName: null,
        color: palette[sources.accounts().length % palette.length]!,
        status: "connected",
        provider: "imap",
        // Mirror the Rust `label_model_for`: the chosen label storage decides
        // which label actions the UI offers.
        labelModel:
          request.labelStorage === "folders"
            ? "imapLabelFolders"
            : request.labelStorage === "keywords"
              ? "imapKeywords"
              : "imapNoUserLabels",
        sortOrder: sources.accounts().length,
        connectedAt: new Date().toISOString(),
        lastSyncedAt: null,
        onThisDevice: true,
        imapAuthMethod: "password",
      };
      sources.setAccounts([...sources.accounts(), account]);
      return structuredClone(account);
    },
    async previewGmailImapSwitch(email, _password) {
      const account = sources.accounts().find((item) => item.email === email);
      if (account?.provider !== "gmail") throw new Error("This account is no longer set up with Gmail.");
      return { taskCount: 0, goalCount: 0, unverifiedTaskLinks: [], splitInboxes: [], labels: [] };
    },
    async switchGmailToImap(email, _password, _choices) {
      const account = sources.accounts().find((item) => item.email === email);
      if (account?.provider !== "gmail") throw new Error("This account is no longer set up with Gmail.");
      const converted = { ...account, provider: "imap", labelModel: "imapNativeLabels" } as const;
      sources.setAccounts(sources.accounts().map((item) => item.email === email ? converted : item));
      return structuredClone(converted);
    },
    async discoverImapMailboxes(_email): Promise<ImapMailboxMapping> {
      // The demo backend has no IMAP server; return a plausible primary-account
      // layout so the mapping screen can be exercised in browser preview. The
      // roles come from attributes, like the real primary account's LIST.
      return {
        proposals: [
          { role: "sent", mailbox: "Sent", source: "special_use" },
          { role: "archive", mailbox: "Archive", source: "special_use" },
          { role: "drafts", mailbox: "Drafts", source: "special_use" },
          { role: "trash", mailbox: "Trash", source: "special_use" },
          { role: "junk", mailbox: "Spam", source: "special_use" },
          { role: "all", mailbox: "All Mail", source: "special_use" },
        ],
        labelContainers: [
          { name: "Labels", delimiter: "/", specialUse: null },
          { name: "Projects", delimiter: "/", specialUse: null },
        ],
        selectable: [
          { name: "INBOX", delimiter: "/", specialUse: null },
          { name: "Sent", delimiter: "/", specialUse: "\\Sent" },
          { name: "Archive", delimiter: "/", specialUse: "\\Archive" },
          { name: "Drafts", delimiter: "/", specialUse: "\\Drafts" },
          { name: "Trash", delimiter: "/", specialUse: "\\Trash" },
          { name: "Spam", delimiter: "/", specialUse: "\\Junk" },
          { name: "All Mail", delimiter: "/", specialUse: "\\All" },
        ],
      };
    },
    async commitImapMailboxMapping(_commit): Promise<void> {
      // The demo has no settings row to persist into; accept and no-op so the
      // confirm step completes in browser preview.
    },
    async finishImapAccountSetup(_email): Promise<void> {},
    async refreshGmailAliases(account) { return sources.listIdentities(account); },
    async getImapSendingOptions(account): Promise<ImapSendingOptions> {
      // Browser preview has no real IMAP account: a single identity, no
      // override, detection not yet decided.
      return { identities: [{ address: account }], serverSavesSentOverride: false, sentCopyDetected: null };
    },
    async setImapIdentities(account, identities): Promise<SendingIdentity[]> {
      // Accept the submission in preview; the login stays first and the rest
      // echo back (no persistence).
      const rest = identities
        .filter((identity) => identity.address.trim().toLowerCase() !== account.toLowerCase())
        .map((identity) => ({ address: identity.address.trim(), displayName: identity.displayName?.trim() || undefined }));
      return [{ address: account }, ...rest];
    },
    async setImapServerSavesSent(): Promise<void> {},
    async resetImapSentCopyDetection(): Promise<void> {},
    async getImapAttachmentDownloadMode(account): Promise<ImapAttachmentDownloadMode> {
      return attachmentModes.get(account) ?? "automatic";
    },
    async setImapAttachmentDownloadMode(account, mode): Promise<void> {
      attachmentModes.set(account, mode);
    },
    async getImapConnectionSettings(account): Promise<ImapConnectionSettings> {
      // Browser preview has no real server; show a local Bridge-style setup.
      return {
        imapHost: "127.0.0.1", imapPort: 1143, imapSecurity: "start_tls", imapUsername: account,
        smtpHost: "127.0.0.1", smtpPort: 1025, smtpSecurity: "start_tls", smtpUsername: account,
        imapCertificatePinned: true, smtpCertificatePinned: true,
        authMethod: sources.accounts().find((candidate) => candidate.email === account)?.imapAuthMethod ?? "password",
      };
    },
    async checkImapCertificateChanges(): Promise<ImapCertificateChanges> {
      // The browser preview's local servers never rotate their certificates.
      return { imap: null, smtp: null };
    },
    async updateImapConnection(update) {
      const account = sources.accounts().find((candidate) => candidate.email === update.email);
      if (!account) throw new Error("Account not found");
      account.status = "connected";
      return structuredClone(account);
    },
    async reconnectAccount(email, oauthClientId) {
      const account = sources.accounts().find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      account.status = "connected";
      if (oauthClientId !== undefined) {
        const nextClientId = oauthClientId.trim() || null;
        account.oauthClientId = nextClientId;
        account.oauthClientName = nextClientId
          ? sources.googleOAuthClients().find((item) => item.clientId === nextClientId)?.displayName
            ?? sources.microsoftOAuthClients().find((item) => item.clientId === nextClientId)?.displayName
            ?? null
          : null;
        account.oauthClientMissing = false;
      }
      return structuredClone(account);
    },
    async setAccountDisplayName(email, displayName) {
      const account = sources.accounts().find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      const normalized = displayName?.trim() ?? null;
      if (normalized && (normalized.length > 200 || Array.from(normalized).some((character) => /[\u0000-\u001f\u007f]/.test(character)))) {
        throw new Error("Sender name must be 200 characters or fewer and cannot contain control characters");
      }
      account.displayName = normalized;
    },
    async setAccountNickname(email, nickname) {
      const account = sources.accounts().find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      const normalized = nickname?.trim() || null;
      if (normalized && (Array.from(normalized).length > 200 || /\p{Cc}/u.test(normalized))) {
        throw new Error("Account nickname must be 200 characters or fewer and cannot contain control characters");
      }
      account.nickname = normalized;
    },
    async setAccountColor(email, color) {
      const account = sources.accounts().find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      account.color = color;
    },
    async reorderAccounts(emails) {
      sources.setAccounts(emails
        .map((email, index) => {
          const account = sources.accounts().find((candidate) => candidate.email === email);
          return account ? { ...account, sortOrder: index } : null;
        })
        .filter((account): account is Account => account !== null));
    },
  };
}

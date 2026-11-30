import { Plus } from "lucide-react";
import { useState } from "react";
import { AccountMark } from "./AccountMark";
import type { Account } from "./domain";
import { GoogleOAuthClientsSection } from "./GoogleOAuthClientsSection";
import { ICON_SIZE } from "./iconSizes";
import { useSettingsOperation } from "./settingsOperations";
import type { GoogleOAuthClientsState, OrganizationSettingsState } from "./settingsPanelTypes";

export function OrganizationsSettings({
  accounts,
  settings,
  googleSetup,
}: {
  accounts: Account[];
  settings: OrganizationSettingsState;
  googleSetup?: GoogleOAuthClientsState;
}) {
  const { organizations } = settings;
  const { busy, error, setError, run } = useSettingsOperation();
  const [newName, setNewName] = useState<string | null>(null);
  const [removingOrgId, setRemovingOrgId] = useState<string | null>(null);
  const organizationByAccount = new Map(
    organizations.flatMap((org) => org.mailAccounts.map((email) => [email, org.orgId] as const)),
  );

  return (
    <section className="settings-section accounts-manager" aria-label="Organizations">
      <div className="accounts-manager-header">
        <div>
          <h3>Your Organizations</h3>
          <p className="settings-hint">Use a join code from your administrator or add an organization to group your work accounts.</p>
        </div>
        <button type="button" className="btn settings-add-account" disabled={busy}
          aria-expanded={newName !== null} onClick={() => {
            setError(null);
            setNewName(newName === null ? "" : null);
          }}
        >
          <Plus size={ICON_SIZE.md} />Add Organization…
        </button>
      </div>
      {newName !== null ? (
        <form className="oauth-client-picker" onSubmit={(event) => {
          event.preventDefault();
          if (!newName.trim()) return;
          run(async () => {
            await settings.add(newName);
            setNewName(null);
          });
        }}>
          <label className="oauth-client-name-field">
            <span>Organization Name</span>
            <input value={newName} autoFocus disabled={busy} maxLength={80} onChange={(event) => setNewName(event.target.value)} />
          </label>
          <div className="oauth-client-picker-actions">
            <button type="submit" className="btn btn-primary" disabled={busy || !newName.trim()}>Add Organization</button>
            <button type="button" className="btn" disabled={busy} onClick={() => {
              setError(null);
              setNewName(null);
            }}>Cancel</button>
          </div>
        </form>
      ) : null}
      {organizations.length > 0 ? (
        <ul className="oauth-clients-list">
          {organizations.map((org) => {
            const canEdit = org.managesUpdates || !org.receivesUpdates;
            const receiving = org.receivesUpdates && !org.managesUpdates;
            const calendarAccounts = new Set(googleSetup?.clients
              .filter((client) => client.orgId === org.orgId)
              .flatMap((client) => client.calendarAccounts));
            const linkedMail = org.mailAccounts.filter((email) => accounts.some((account) => account.email === email));
            return (
              <li key={org.orgId} className="oauth-client-row">
                <div className="organization-identity oauth-client-row-main">
                  <span className="account-card-avatar organization-avatar" aria-hidden="true">
                    <AccountMark name={org.orgName} logo={org.logoDataUrl} />
                  </span>
                  <div>
                    <strong>{org.orgName}</strong>
                    <div className="oauth-client-row-usage">
                      {org.managesUpdates ? "You manage team updates" : receiving ? "Receives team updates" : "Set up on this device"}
                    </div>
                    <div className="oauth-client-row-usage">
                      {linkedMail.length > 0 ? `Mail · ${linkedMail.join(", ")}` : "No linked mail accounts"}
                    </div>
                    {org.managesUpdates ? (
                      <div className="oauth-client-row-usage">Save a team update below to share logo changes.</div>
                    ) : null}
                    {calendarAccounts.size > 0 ? (
                      <div className="oauth-client-row-usage">Calendar · {[...calendarAccounts].join(", ")}</div>
                    ) : null}
                  </div>
                </div>
                {canEdit ? (
                  <div className="oauth-client-row-actions">
                    <button type="button" className="btn btn-sm" disabled={busy}
                      aria-label={`${org.logoDataUrl ? "Change" : "Choose"} logo for ${org.orgName}`}
                      title="Choose a PNG up to 128 KB and 512 × 512 pixels"
                      onClick={() => run(() => settings.chooseLogo(org.orgId))}
                    >{org.logoDataUrl ? "Change Logo…" : "Choose Logo…"}</button>
                    {org.logoDataUrl ? (
                      <button type="button" className="btn btn-sm" disabled={busy}
                        aria-label={`Remove logo for ${org.orgName}`}
                        onClick={() => run(() => settings.removeLogo(org.orgId))}
                      >Remove Logo</button>
                    ) : null}
                    {!org.managesUpdates && removingOrgId !== org.orgId ? (
                      <button type="button" className="btn btn-sm" disabled={busy}
                        aria-label={`Remove organization ${org.orgName}`}
                        onClick={() => setRemovingOrgId(org.orgId)}
                      >Remove…</button>
                    ) : null}
                  </div>
                ) : null}
                {canEdit && !org.managesUpdates && removingOrgId === org.orgId ? (
                  <div className="oauth-org-code-panel">
                    <p className="settings-hint">Remove {org.orgName} and its mail account links from this device?</p>
                    <div className="oauth-client-picker-actions">
                      <button type="button" className="btn btn-sm btn-danger" disabled={busy} onClick={() => run(async () => {
                        await settings.remove(org.orgId);
                        setRemovingOrgId(null);
                      })}>Remove Organization</button>
                      <button type="button" className="btn btn-sm" disabled={busy} onClick={() => setRemovingOrgId(null)}>Cancel</button>
                    </div>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
      {organizations.length > 0 && accounts.length > 0 ? (
        <div className="org-channels-subsection">
          <h4>Mail Account Links</h4>
          <p className="settings-hint">A linked mail account uses its organization’s logo in the sidebar and Mail Accounts.</p>
          {accounts.map((account) => (
            <label className="organization-account-link" key={account.email}>
              <span>{account.email}</span>
              <select
                aria-label={`Organization for ${account.email}`}
                disabled={busy}
                value={organizationByAccount.get(account.email) ?? ""}
                onChange={(event) => {
                  const orgId = event.target.value || null;
                  run(() => settings.setMailAccountOrganization(account.email, orgId));
                }}
              >
                <option value="">No organization</option>
                {organizations.map((org) => <option key={org.orgId} value={org.orgId}>{org.orgName}</option>)}
              </select>
            </label>
          ))}
        </div>
      ) : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      {googleSetup ? (
        <GoogleOAuthClientsSection
          organizations={organizations}
          clients={googleSetup.clients}
          subscriptions={googleSetup.subscriptions}
          managedChannels={googleSetup.managedChannels}
          onPickFile={googleSetup.pickFile}
          onStageOrgCode={googleSetup.stageOrgCode}
          onSaveStaged={googleSetup.saveStaged}
          onCancelStaged={googleSetup.cancelStaged}
          onRename={googleSetup.rename}
          onDelete={googleSetup.remove}
          onExportOrgCode={googleSetup.exportOrgCode}
          onPollSubscription={googleSetup.pollSubscription}
          onUnsubscribe={googleSetup.unsubscribe}
          onCreateManagedChannel={googleSetup.createManagedChannel}
          onPublishManagedChannel={googleSetup.publishManagedChannel}
          onExportManagedJoinCode={googleSetup.exportManagedJoinCode}
          onDeleteManagedChannel={googleSetup.deleteManagedChannel}
        />
      ) : null}
    </section>
  );
}

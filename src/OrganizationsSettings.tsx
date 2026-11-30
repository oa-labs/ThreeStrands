import { Plus } from "lucide-react";
import { useCallback, useId, useRef, useState } from "react";
import { AccountMark } from "./AccountMark";
import type { Account } from "./domain";
import { GoogleOAuthClientsSection } from "./GoogleOAuthClientsSection";
import { GoogleSetupImportForm, useGoogleSetupImport } from "./GoogleSetupImport";
import { ICON_SIZE } from "./iconSizes";
import { ManagedTeamUpdates, OrganizationSubscription, TeamSetupForm } from "./OrganizationTeamUpdates";
import { useSettingsOperation } from "./settingsOperations";
import { useTeamSetupDraft } from "./useTeamSetupDraft";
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
  const { busy, error, errorKey, setError, run, runFor } = useSettingsOperation();
  const [newName, setNewName] = useState<string | null>(null);
  const restoreAddFocus = useRef(false);
  const localHintId = useId();
  const firstAccountLink = useRef<HTMLSelectElement>(null);
  const addButton = useCallback((button: HTMLButtonElement | null) => {
    if (button && restoreAddFocus.current) {
      button.focus();
      restoreAddFocus.current = false;
    }
  }, []);
  const setupImport = useGoogleSetupImport(googleSetup);
  const createManagedChannel = googleSetup?.createManagedChannel;
  const localTeamSetup = useTeamSetupDraft(createManagedChannel, googleSetup?.pickOrganizationLogo);
  const teamSetup = googleSetup?.teamSetup ?? localTeamSetup;
  const [removingOrgId, setRemovingOrgId] = useState<string | null>(null);
  const organizationByAccount = new Map(
    organizations.flatMap((org) => org.mailAccounts.map((email) => [email, org.orgId] as const)),
  );

  return (
    <section className="settings-section accounts-manager organizations-settings" aria-label="Organizations">
      <div className="accounts-manager-header organizations-header">
        <div>
          <h3>Your Organizations</h3>
          {organizations.length === 0 ? <p className="settings-hint">No organizations added yet.</p> : null}
          {googleSetup ? <p className="settings-hint">Enter the join code your administrator gave you to set up your organization.</p> : null}
        </div>
        <div className="organization-entry-actions">
          {googleSetup ? (
            <button type="button" className={organizations.length === 0 ? "btn btn-primary" : "btn"}
              disabled={setupImport.busy || setupImport.flow?.step === "review"}
              aria-expanded={setupImport.flow?.source === "code"}
              onClick={setupImport.openCode}
            >Enter Join Code…</button>
          ) : null}
          {newName === null ? (
            <button ref={addButton} type="button" className="btn" disabled={busy} aria-describedby={localHintId} onClick={() => setNewName("")}>
              <Plus size={ICON_SIZE.md} />Add Local Organization…
            </button>
          ) : null}
        </div>
        <p id={localHintId} className="settings-hint">
          A local organization lets you group connected mail accounts and give them a common logo on this device.
        </p>
      </div>
      {newName !== null ? (
        <form className="oauth-client-picker oauth-client-stage" onSubmit={(event) => {
          event.preventDefault();
          if (!newName.trim()) return;
          runFor("add", async () => {
            await settings.add(newName);
            setNewName(null);
          });
        }}>
          <label className="oauth-client-name-field">
            <span>Organization Name</span>
            <input value={newName} autoFocus disabled={busy} maxLength={80} onChange={(event) => setNewName(event.target.value)} />
          </label>
          <div className="oauth-client-picker-actions">
            <button type="submit" className="btn btn-primary" disabled={busy || !newName.trim()}>Add Local Organization</button>
            <button type="button" className="btn" disabled={busy} onClick={() => {
              setError(null);
              restoreAddFocus.current = true;
              setNewName(null);
            }}>Cancel</button>
          </div>
          {error && errorKey === "add" ? <p className="form-error" role="alert">{error}</p> : null}
        </form>
      ) : null}
      {googleSetup ? <GoogleSetupImportForm source="code" setupImport={setupImport} /> : null}
      {setupImport.joined ? (
        <div className="organization-join-result">
          <p className="settings-hint" role="status">
            Team updates are on.{accounts.length === 0 ? " Connect a work account in Mail Accounts to link it to your organization." : ""}
          </p>
          {accounts.length > 0 && organizations.length > 0 ? (
            <button type="button" className="btn btn-sm" onClick={() => firstAccountLink.current?.focus()}>
              Link Mail Accounts
            </button>
          ) : null}
        </div>
      ) : null}
      {teamSetup.savedName ? (
        <p className="settings-hint" role="status">Team setup saved for {teamSetup.savedName}. Choose Prepare Update on its organization card to create the first update file.</p>
      ) : null}
      {organizations.length > 0 ? (
        <ul className="oauth-clients-list">
          {organizations.map((org) => {
            const canEdit = org.managesUpdates || !org.receivesUpdates;
            const local = !org.managesUpdates && !org.receivesUpdates;
            const isSettingUp = teamSetup.draft?.orgId === org.orgId;
            const managed = googleSetup?.managedChannels?.find((channel) => channel.orgId === org.orgId);
            const subscription = googleSetup?.subscriptions?.find((sub) => sub.orgId === org.orgId);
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
                      {org.managesUpdates ? "You manage team updates" : org.receivesUpdates ? "Receives team updates" : "Local organization"}
                    </div>
                    <div className="oauth-client-row-usage">
                      {linkedMail.length > 0 ? `Mail · ${linkedMail.join(", ")}` : "No linked mail accounts"}
                    </div>
                    {org.managesUpdates ? (
                      <div className="oauth-client-row-usage">Publish a team update to share logo changes.</div>
                    ) : null}
                    {calendarAccounts.size > 0 ? (
                      <div className="oauth-client-row-usage">Calendar · {[...calendarAccounts].join(", ")}</div>
                    ) : null}
                  </div>
                </div>
                {canEdit ? (
                  <div className="oauth-client-row-actions">
                    {local && createManagedChannel ? (
                      <button type="button" className="btn btn-sm"
                        aria-label={`Set Up Team Updates for ${org.orgName}…`}
                        aria-expanded={isSettingUp}
                        disabled={busy || teamSetup.draft !== null}
                        onClick={() => {
                          setRemovingOrgId(null);
                          teamSetup.open(org.orgId);
                        }}
                      >Set Up Team Updates…</button>
                    ) : null}
                    {!isSettingUp ? <button type="button" className="btn btn-sm" disabled={busy}
                      aria-label={`${org.logoDataUrl ? "Change" : "Choose"} logo for ${org.orgName}`}
                      title="Choose a PNG up to 128 KB and 512 × 512 pixels"
                      onClick={() => run(() => settings.chooseLogo(org.orgId))}
                    >{org.logoDataUrl ? "Change Logo…" : "Choose Logo…"}</button> : null}
                    {org.logoDataUrl && !isSettingUp ? (
                      <button type="button" className="btn btn-sm" disabled={busy}
                        aria-label={`Remove logo for ${org.orgName}`}
                        onClick={() => run(() => settings.removeLogo(org.orgId))}
                      >Remove Logo</button>
                    ) : null}
                    {local && !isSettingUp && removingOrgId !== org.orgId ? (
                      <button type="button" className="btn btn-sm" disabled={busy}
                        aria-label={`Remove organization ${org.orgName}`}
                        onClick={() => setRemovingOrgId(org.orgId)}
                      >Remove…</button>
                    ) : null}
                  </div>
                ) : null}
                {googleSetup && createManagedChannel && isSettingUp ? (
                  <TeamSetupForm organization={org} clients={googleSetup.clients} setup={teamSetup} setupImport={setupImport} />
                ) : null}
                {googleSetup && managed ? <ManagedTeamUpdates channel={managed} settings={googleSetup} setupImport={setupImport} /> : null}
                {googleSetup && subscription ? <OrganizationSubscription subscription={subscription} settings={googleSetup} /> : null}
                {canEdit && local && removingOrgId === org.orgId ? (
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
          {accounts.map((account, index) => (
            <label className="organization-account-link" key={account.email}>
              <span>{account.email}</span>
              <select
                ref={index === 0 ? firstAccountLink : undefined}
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
      {error && errorKey !== "add" ? <p className="form-error" role="alert">{error}</p> : null}
      {googleSetup ? (
        <section className="organization-admin-setup" aria-label="For Organization Administrators">
          <h3>For Organization Administrators</h3>
          {createManagedChannel ? (
            <>
              <p className="settings-hint">
                Set up a team to share a logo and optional Google sign-in settings with teammates. Choose where they’ll
                receive updates, prepare the first update, then share the team’s join code privately.
              </p>
              {teamSetup.draft && !teamSetup.draft.orgId ? (
                <TeamSetupForm clients={googleSetup.clients} setup={teamSetup} setupImport={setupImport} />
              ) : (
                <button type="button" className="btn btn-sm" disabled={teamSetup.draft !== null} onClick={() => teamSetup.open()}>
                  Set Up a New Team…
                </button>
              )}
            </>
          ) : null}
          <GoogleOAuthClientsSection
            settings={googleSetup}
            importBusy={setupImport.busy || setupImport.flow?.step === "review"}
            onImport={() => setupImport.pickFile()}
            importForm={<GoogleSetupImportForm source="file" setupImport={setupImport} />}
          />
        </section>
      ) : null}
    </section>
  );
}

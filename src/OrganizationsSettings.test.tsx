import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { OrganizationsSettings } from "./OrganizationsSettings";
import type { OrganizationSummary } from "./domain";
import { settingsAccount } from "./test/settingsHarness";
import type { GoogleOAuthClientsState, OrganizationSettingsState } from "./settingsPanelTypes";

const localOrg: OrganizationSummary = {
  orgId: "local", orgName: "River Design", logoDataUrl: null,
  managesUpdates: false, receivesUpdates: false, mailAccounts: [],
};
const joinedOrg: OrganizationSummary = {
  orgId: "joined", orgName: "Summit Lab", logoDataUrl: "data:image/png;base64,dGVzdA==",
  managesUpdates: false, receivesUpdates: true, mailAccounts: [settingsAccount.email],
};

function organizationSettings(): OrganizationSettingsState {
  return {
    organizations: [localOrg, joinedOrg], accountLogos: new Map(),
    add: vi.fn().mockResolvedValue(undefined), remove: vi.fn(),
    chooseLogo: vi.fn().mockResolvedValue(undefined), removeLogo: vi.fn(),
    setMailAccountOrganization: vi.fn().mockResolvedValue(undefined),
  };
}

describe("Organizations settings", () => {
  afterEach(cleanup);

  it("adds an organization and assigns the selected organization by ID to a connected IMAP account", async () => {
    const settings = organizationSettings();
    const accounts = [{ ...settingsAccount, provider: "imap" as const }];
    render(<OrganizationsSettings accounts={accounts} settings={settings} />);

    fireEvent.click(screen.getByRole("button", { name: "Add Organization…" }));
    fireEvent.change(screen.getByLabelText("Organization Name"), { target: { value: "Field Office" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Add Organization" })));
    expect(settings.add).toHaveBeenCalledWith("Field Office");

    const link = screen.getByRole("combobox", { name: `Organization for ${settingsAccount.email}` });
    expect(link).toHaveValue(joinedOrg.orgId);
    await act(async () => fireEvent.change(link, { target: { value: localOrg.orgId } }));
    expect(settings.setMailAccountOrganization).toHaveBeenCalledWith(settingsAccount.email, localOrg.orgId);
    await act(async () => fireEvent.change(link, { target: { value: "" } }));
    expect(settings.setMailAccountOrganization).toHaveBeenCalledWith(settingsAccount.email, null);
  });

  it("allows local logo edits and shows the signed logo from a joined organization without edit controls", async () => {
    const settings = organizationSettings();
    render(<OrganizationsSettings accounts={[settingsAccount]} settings={settings} />);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Choose logo for River Design" })));
    expect(settings.chooseLogo).toHaveBeenCalledWith(localOrg.orgId);
    const joined = screen.getByText(joinedOrg.orgName, { selector: "strong" }).closest("li")!;
    expect(joined.querySelector("img")).toHaveAttribute("src", joinedOrg.logoDataUrl);
    expect(within(joined).queryByRole("button", { name: /logo/i })).not.toBeInTheDocument();
  });

  it("enables team updates for an existing organization without sharing Google credentials", async () => {
    const settings = organizationSettings();
    const createManagedChannel = vi.fn().mockResolvedValue(undefined);
    const googleSetup: GoogleOAuthClientsState = {
      clients: [{
        clientId: "example.apps.googleusercontent.com", displayName: "Another team's Google setup",
        secretAvailable: true, projectId: null, createdAt: "", mailAccounts: [], calendarAccounts: [],
      }],
      refresh: vi.fn(), pickFile: vi.fn(), stageOrgCode: vi.fn(), saveStaged: vi.fn(),
      cancelStaged: vi.fn(), remove: vi.fn(), rename: vi.fn(), exportOrgCode: vi.fn(),
      createManagedChannel,
    };
    render(<OrganizationsSettings accounts={[]} settings={settings} googleSetup={googleSetup} />);
    fireEvent.click(screen.getByRole("button", { name: "Set Up Team Updates…" }));
    fireEvent.change(screen.getByLabelText("Organization"), { target: { value: localOrg.orgId } });
    fireEvent.change(screen.getByLabelText("Update File URL"), { target: { value: "https://example.com/update.cbor" } });
    expect(screen.getByRole("checkbox", { name: "Another team's Google setup" })).not.toBeChecked();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save Team Setup" })));
    expect(createManagedChannel).toHaveBeenCalledWith(expect.objectContaining({
      orgId: localOrg.orgId, encrypted: true, clientIds: [],
    }));
  });
});

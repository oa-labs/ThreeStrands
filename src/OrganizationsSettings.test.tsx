import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GoogleOAuthClientsSection } from "./GoogleOAuthClientsSection";
import { OrganizationsSettings } from "./OrganizationsSettings";
import { mailClient } from "./data/client";
import type { GoogleOAuthClientSummary, ManagedOrgChannelSummary, OrganizationSummary } from "./domain";
import { settingsAccount } from "./test/settingsHarness";
import type { GoogleOAuthClientsState, OrganizationSettingsState } from "./settingsPanelTypes";
import { useGoogleOAuthClients } from "./useGoogleOAuthClients";

const localOrg: OrganizationSummary = {
  orgId: "local", orgName: "River Design", logoDataUrl: null,
  managesUpdates: false, receivesUpdates: false, mailAccounts: [],
};
const joinedOrg: OrganizationSummary = {
  orgId: "joined", orgName: "Summit Lab", logoDataUrl: "data:image/png;base64,dGVzdA==",
  managesUpdates: false, receivesUpdates: true, mailAccounts: [settingsAccount.email],
};

const savedTeam: ManagedOrgChannelSummary = {
  orgId: "team", orgName: "Field Office", verifyKeyHex: "aa".repeat(32), hasReadKey: true,
  sourceKind: "https", sourceSummary: "https://example.test/org.cbor", pollIntervalSecs: 3600,
  publishedRevision: 0, lastPublishedAt: null, clientIds: [], createdAt: "",
};

const importedGoogleSetup: GoogleOAuthClientSummary = {
  clientId: "field-office.apps.googleusercontent.com", displayName: "Field Office Gmail",
  secretAvailable: true, projectId: null, createdAt: "", mailAccounts: [], calendarAccounts: [],
};

function organizationSettings(): OrganizationSettingsState {
  return {
    organizations: [localOrg, joinedOrg], accountLogos: new Map(),
    add: vi.fn().mockResolvedValue(undefined), remove: vi.fn(),
    chooseLogo: vi.fn().mockResolvedValue(undefined), removeLogo: vi.fn(),
    setMailAccountOrganization: vi.fn().mockResolvedValue(undefined),
  };
}

function googleSettings(overrides: Partial<GoogleOAuthClientsState> = {}): GoogleOAuthClientsState {
  return {
    clients: [], refresh: vi.fn(), pickFile: vi.fn(), stageOrgCode: vi.fn(), saveStaged: vi.fn(),
    cancelStaged: vi.fn(), remove: vi.fn(), rename: vi.fn(), exportOrgCode: vi.fn(),
    ...overrides,
  };
}

describe("Organizations settings", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("adds an organization and assigns the selected organization by ID to a connected IMAP account", async () => {
    const settings = organizationSettings();
    const accounts = [{ ...settingsAccount, provider: "imap" as const }];
    render(<OrganizationsSettings accounts={accounts} settings={settings} />);

    fireEvent.click(screen.getByRole("button", { name: "Add Local Organization…" }));
    expect(screen.getByLabelText("Organization Name")).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Add Local Organization…" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Add Local Organization…" })).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: "Add Local Organization…" }));
    fireEvent.change(screen.getByLabelText("Organization Name"), { target: { value: "Field Office" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Add Local Organization" })));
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
    const createManagedChannel = vi.fn().mockResolvedValue({ ...savedTeam, orgName: localOrg.orgName });
    const googleSetup = googleSettings({
      clients: [{
        clientId: "example.apps.googleusercontent.com", displayName: "Another team's Google setup",
        secretAvailable: true, projectId: null, createdAt: "", mailAccounts: [], calendarAccounts: [],
      }],
      createManagedChannel,
    });
    render(<OrganizationsSettings accounts={[]} settings={settings} googleSetup={googleSetup} />);
    const localCard = within(screen.getByText(localOrg.orgName).closest("li")!);
    fireEvent.click(localCard.getByRole("button", { name: /Set Up Team Updates/ }));
    expect(localCard.getByRole("form", { name: `Team updates for ${localOrg.orgName}` })).toBeVisible();
    fireEvent.change(screen.getByLabelText("Update File URL"), { target: { value: "https://example.com/update.cbor" } });
    expect(screen.getByRole("checkbox", { name: "Another team's Google setup" })).not.toBeChecked();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save Team Setup" })));
    expect(createManagedChannel).toHaveBeenCalledWith(expect.objectContaining({
      orgId: localOrg.orgId, encrypted: true, clientIds: [],
    }));
  });

  it("imports an OAuth file from team setup and selects it for that team", async () => {
    const settings = organizationSettings();
    const googleSetup = googleSettings({
      pickFile: vi.fn().mockResolvedValue({
        clientId: importedGoogleSetup.clientId, suggestedName: importedGoogleSetup.displayName,
        projectId: null, alreadyExists: false,
      }),
      saveStaged: vi.fn().mockResolvedValue(importedGoogleSetup),
      createManagedChannel: vi.fn().mockResolvedValue(savedTeam),
    });
    const { rerender } = render(<OrganizationsSettings accounts={[]} settings={settings} googleSetup={googleSetup} />);
    fireEvent.click(screen.getByRole("button", { name: "Set Up a New Team…" }));
    const team = within(screen.getByRole("form", { name: "Set Up a New Team" }));
    fireEvent.change(team.getByLabelText("Organization Name"), { target: { value: savedTeam.orgName } });
    fireEvent.change(team.getByLabelText("Update File URL"), { target: { value: savedTeam.sourceSummary } });
    await act(async () => fireEvent.click(team.getByRole("button", { name: "Import Google Setup for This Team…" })));
    expect(team.getByRole("button", { name: "Save Team Setup" })).toBeDisabled();
    const library = within(screen.getByRole("region", { name: "Google Workspace Setup" }));
    expect(library.queryByLabelText("Setup Name")).not.toBeInTheDocument();

    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Use This Google Setup" })));
    expect(googleSetup.saveStaged).toHaveBeenCalledWith(importedGoogleSetup.displayName);
    rerender(<OrganizationsSettings accounts={[]} settings={settings} googleSetup={{ ...googleSetup, clients: [importedGoogleSetup] }} />);
    expect(team.getByRole("checkbox", { name: importedGoogleSetup.displayName })).toBeChecked();
    await act(async () => fireEvent.click(team.getByRole("button", { name: "Save Team Setup" })));
    expect(googleSetup.createManagedChannel).toHaveBeenCalledWith(expect.objectContaining({
      orgName: savedTeam.orgName, httpsUrl: savedTeam.sourceSummary, clientIds: [importedGoogleSetup.clientId],
    }));
  });

  it("shows which Google setups are selected for a managed team and lets admins import a replacement from its card", async () => {
    const currentSetup = { ...importedGoogleSetup, clientId: "old.apps.googleusercontent.com", displayName: "Previous Gmail Setup" };
    const channel = { ...savedTeam, clientIds: [currentSetup.clientId] };
    const settings = { ...organizationSettings(), organizations: [{
      ...localOrg, orgId: channel.orgId, orgName: channel.orgName, managesUpdates: true,
    }] };
    const googleSetup = googleSettings({
      clients: [currentSetup],
      managedChannels: [channel],
      pickFile: vi.fn().mockResolvedValue({
        clientId: importedGoogleSetup.clientId, suggestedName: importedGoogleSetup.displayName,
        projectId: null, alreadyExists: false,
      }),
      saveStaged: vi.fn().mockResolvedValue(importedGoogleSetup),
      publishManagedChannel: vi.fn().mockResolvedValue({ channel, outputPath: "/tmp/org-manifest.cbor" }),
    });
    const { rerender } = render(<OrganizationsSettings accounts={[]} settings={settings} googleSetup={googleSetup} />);
    const card = within(screen.getByText(channel.orgName, { selector: "strong" }).closest("li")!);
    expect(card.getByText(/Previous Gmail Setup/)).toBeVisible();
    const library = within(screen.getByRole("region", { name: "Google Workspace Setup" }));
    expect(library.getByText(`Selected for ${channel.orgName}`)).toBeVisible();
    fireEvent.click(card.getByRole("button", { name: "Prepare Update…" }));
    expect(card.getByRole("checkbox", { name: currentSetup.displayName })).toBeChecked();

    await act(async () => fireEvent.click(card.getByRole("button", { name: "Import Google Setup for This Team…" })));
    expect(card.getByRole("button", { name: "Save Update File…" })).toBeDisabled();
    await act(async () => fireEvent.click(card.getByRole("button", { name: "Use This Google Setup" })));
    rerender(<OrganizationsSettings accounts={[]} settings={settings} googleSetup={{ ...googleSetup, clients: [currentSetup, importedGoogleSetup] }} />);
    expect(card.getByRole("checkbox", { name: importedGoogleSetup.displayName })).toBeChecked();
    fireEvent.click(card.getByRole("checkbox", { name: currentSetup.displayName }));
    await act(async () => fireEvent.click(card.getByRole("button", { name: "Save Update File…" })));
    expect(googleSetup.publishManagedChannel).toHaveBeenCalledWith(channel.orgId, [importedGoogleSetup.clientId], false);
  });

  it("offers mail account linking after joining an organization with ongoing updates", async () => {
    const googleSetup = googleSettings({
      stageOrgCode: vi.fn().mockResolvedValue({
        clientId: "", suggestedName: joinedOrg.orgName, projectId: null, alreadyExists: false,
        isLiveChannel: true, hasInlineOAuth: false,
      }),
      saveStaged: vi.fn().mockResolvedValue(null),
    });
    const settings = organizationSettings();
    const props = { accounts: [settingsAccount], googleSetup };
    const { rerender } = render(<OrganizationsSettings {...props} settings={{ ...settings, organizations: [] }} />);
    const admin = within(screen.getByRole("region", { name: "For Organization Administrators" }));
    const setupSection = admin.getByRole("region", { name: "Google Workspace Setup" });
    expect(within(setupSection).getByRole("button", { name: "Import Google Setup File…" })).toBeVisible();
    expect(within(setupSection).queryByRole("button", { name: "Enter Join Code…" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Enter Join Code…" }));
    const codeInput = screen.getByLabelText("Organization Join Code");
    expect(codeInput).toHaveFocus();
    fireEvent.change(codeInput, { target: { value: "TSORG1-example" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Continue" })));
    expect(screen.getByLabelText("Organization Name")).toHaveValue(joinedOrg.orgName);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Enable Team Updates" }));
      rerender(<OrganizationsSettings {...props} settings={{ ...settings, organizations: [joinedOrg] }} />);
    });

    fireEvent.click(screen.getByRole("button", { name: "Link Mail Accounts" }));
    expect(screen.getByRole("combobox", { name: `Organization for ${settingsAccount.email}` })).toHaveFocus();
  });

  it("shows that the native chooser is pending and allows retry after cancelling it", async () => {
    let cancelPicker!: (value: null) => void;
    const pickFile = vi.fn().mockImplementationOnce(() => new Promise<null>((resolve) => { cancelPicker = resolve; }))
      .mockRejectedValueOnce(new Error("Could not read the setup file."));
    render(<OrganizationsSettings accounts={[]} googleSetup={googleSettings({ pickFile })} settings={organizationSettings()} />);
    const setup = within(screen.getByRole("region", { name: "Google Workspace Setup" }));
    const importButton = setup.getByRole("button", { name: "Import Google Setup File…" });
    expect(importButton).toHaveAccessibleDescription(/desktop app JSON file/);

    fireEvent.click(importButton);
    expect(importButton).toBeDisabled();
    expect(setup.getByRole("status")).toHaveTextContent(/waiting for the file chooser/i);
    await act(async () => cancelPicker(null));
    expect(setup.queryByRole("status")).not.toBeInTheDocument();
    expect(importButton).toBeEnabled();

    await act(async () => fireEvent.click(importButton));
    expect(setup.getByRole("alert")).toHaveTextContent("Could not read the setup file.");
    expect(importButton).toBeEnabled();
  });

  it("reviews an imported file in the Google Workspace Setup section", async () => {
    const googleSetup = googleSettings({
      pickFile: vi.fn().mockResolvedValue({
        clientId: "work.apps.googleusercontent.com", suggestedName: "Work", projectId: null, alreadyExists: false,
      }),
      saveStaged: vi.fn().mockResolvedValue(null),
    });
    render(<OrganizationsSettings accounts={[]} googleSetup={googleSetup} settings={organizationSettings()} />);
    const setupSection = within(screen.getByRole("region", { name: "Google Workspace Setup" }));
    await act(async () => fireEvent.click(setupSection.getByRole("button", { name: "Import Google Setup File…" })));
    expect(setupSection.getByLabelText("Setup Name")).toHaveValue("Work");
    await act(async () => fireEvent.click(setupSection.getByRole("button", { name: "Save Google Setup" })));
    expect(googleSetup.saveStaged).toHaveBeenCalledWith("Work");
  });

  it("reveals and copies the exact client ID separately from the setup actions", async () => {
    const settings = googleSettings({ clients: [importedGoogleSetup] });
    render(<GoogleOAuthClientsSection settings={settings} importBusy={false} onImport={vi.fn()} importForm={null} />);
    const id = screen.getByText(importedGoogleSetup.clientId);
    const share = screen.getByRole("button", { name: "Share Google Setup…" });
    expect(id).not.toBeVisible();
    expect(share).toBeEnabled();

    fireEvent.click(screen.getByText("Client ID"));
    expect(id).toBeVisible();
    expect(share).toBeEnabled();
    const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    const writeText = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("Clipboard unavailable"));
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    try {
      const copy = screen.getByRole("button", { name: "Copy Client ID" });
      await act(async () => fireEvent.click(copy));
      expect(writeText).toHaveBeenCalledWith(importedGoogleSetup.clientId);
      expect(screen.getByText("Client ID copied.")).toBeVisible();
      await act(async () => fireEvent.click(copy));
      expect(screen.getByText("Couldn’t copy to the clipboard.")).toBeVisible();
    } finally {
      if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
      else Reflect.deleteProperty(navigator, "clipboard");
    }
  });

  it("explains why an in-use setup cannot be removed and confirms removal once unused", async () => {
    const inUse = { ...importedGoogleSetup, mailAccounts: ["mail@example.test"], calendarAccounts: ["calendar@example.test"] };
    const remove = vi.fn().mockRejectedValueOnce(new Error("Could not remove the setup.")).mockResolvedValue(undefined);
    const settings = googleSettings({ clients: [inUse], remove });
    const props = { importBusy: false, onImport: vi.fn(), importForm: null };
    const { rerender } = render(<GoogleOAuthClientsSection {...props} settings={settings} />);
    expect(screen.getByText(/mail@example\.test \(Mail\).*calendar@example\.test \(Calendar\)/)).toBeVisible();
    const blocked = screen.getByRole("button", { name: "Remove" });
    expect(blocked).toHaveAttribute("aria-disabled", "true");
    expect(blocked).toHaveAccessibleDescription(/change the accounts’ Google sign-in setup or disconnect them/);
    blocked.focus();
    expect(blocked).toHaveFocus();
    fireEvent.click(blocked);
    expect(remove).not.toHaveBeenCalled();
    expect(screen.queryByRole("group", { name: "Confirm removing Google setup" })).not.toBeInTheDocument();

    rerender(<GoogleOAuthClientsSection {...props} settings={{ ...settings, clients: [importedGoogleSetup] }} />);
    const removeButton = screen.getByRole("button", { name: "Remove…" });
    fireEvent.click(removeButton);
    const confirmation = within(screen.getByRole("group", { name: "Confirm removing Google setup" }));
    expect(confirmation.getByText(/use the setup file or a join code/)).toBeVisible();
    const cancel = confirmation.getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    fireEvent.click(cancel);
    expect(removeButton).toHaveFocus();
    expect(remove).not.toHaveBeenCalled();

    fireEvent.click(removeButton);
    const confirmRemove = screen.getByRole("button", { name: "Remove Setup" });
    await act(async () => fireEvent.click(confirmRemove));
    expect(within(screen.getByRole("group", { name: "Confirm removing Google setup" })).getByRole("alert"))
      .toHaveTextContent("Could not remove the setup.");
    await act(async () => fireEvent.click(confirmRemove));
    expect(remove.mock.calls).toEqual([[importedGoogleSetup.clientId], [importedGoogleSetup.clientId]]);
    expect(screen.queryByRole("group", { name: "Confirm removing Google setup" })).not.toBeInTheDocument();
  });

  it("keeps an in-progress team setup across Settings visits and shows the saved team before refresh completes", async () => {
    let failSave!: (reason: Error) => void;
    let finishSave!: (value: ManagedOrgChannelSummary) => void;
    vi.spyOn(mailClient, "listOrganizations").mockResolvedValueOnce([])
      .mockImplementation(() => new Promise(() => {}));
    vi.spyOn(mailClient, "listGoogleOAuthClients").mockImplementation(() => new Promise(() => {}));
    const create = vi.spyOn(mailClient, "createManagedOrgChannel")
      .mockImplementationOnce(() => new Promise((_resolve, reject) => { failSave = reject; }))
      .mockImplementationOnce(() => new Promise((resolve) => { finishSave = resolve; }));

    function SettingsVisit({ open }: { open: boolean }) {
      const setup = useGoogleOAuthClients(open);
      return open ? <OrganizationsSettings accounts={[]} settings={setup.organizationSettings} googleSetup={setup} /> : null;
    }

    const { rerender } = render(<SettingsVisit open />);
    fireEvent.click(screen.getByRole("button", { name: "Set Up a New Team…" }));
    fireEvent.change(screen.getByLabelText("Organization Name"), { target: { value: savedTeam.orgName } });
    fireEvent.change(screen.getByLabelText("Update File URL"), { target: { value: savedTeam.sourceSummary } });
    fireEvent.click(screen.getByRole("button", { name: "Save Team Setup" }));
    expect(screen.getByRole("status")).toHaveTextContent("Saving team setup");

    rerender(<SettingsVisit open={false} />);
    rerender(<SettingsVisit open />);
    expect(screen.getByLabelText("Update File URL")).toHaveValue(savedTeam.sourceSummary);
    expect(screen.getByRole("button", { name: "Saving Team Setup…" })).toBeDisabled();
    expect(create).toHaveBeenCalledTimes(1);

    rerender(<SettingsVisit open={false} />);
    await act(async () => failSave(new Error("The system credential store is busy.")));
    rerender(<SettingsVisit open />);
    expect(screen.getByRole("alert")).toHaveTextContent("The system credential store is busy.");
    expect(screen.getByLabelText("Organization Name")).toHaveValue(savedTeam.orgName);

    fireEvent.click(screen.getByRole("button", { name: "Save Team Setup" }));
    rerender(<SettingsVisit open={false} />);
    await act(async () => finishSave(savedTeam));
    rerender(<SettingsVisit open />);
    expect(screen.queryByRole("form", { name: "Set Up a New Team" })).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(`Team setup saved for ${savedTeam.orgName}`);
    const team = within(screen.getByText(savedTeam.orgName, { selector: "strong" }).closest("li")!);
    expect(team.getByRole("button", { name: "Prepare Update…" })).toBeEnabled();
    expect(create).toHaveBeenCalledTimes(2);
  });

  it("previews a logo for a new managed organization and saves it with the team setup", async () => {
    const logo = "c3ludGhldGlj";
    const googleSetup = googleSettings({
      createManagedChannel: vi.fn().mockResolvedValue(savedTeam),
      pickOrganizationLogo: vi.fn().mockResolvedValue(logo),
    });
    render(<OrganizationsSettings accounts={[]} googleSetup={googleSetup} settings={{ ...organizationSettings(), organizations: [] }} />);
    const open = () => fireEvent.click(screen.getByRole("button", { name: "Set Up a New Team…" }));
    open();
    const logoPicker = screen.getByRole("button", { name: "Choose Logo…" });
    expect(logoPicker).toHaveAccessibleDescription(/PNG.*512 × 512/);
    await act(async () => fireEvent.click(logoPicker));
    const preview = screen.getByRole("img", { name: "Organization logo preview" });
    expect(preview.querySelector("img")).toHaveAttribute("src", `data:image/png;base64,${logo}`);
    expect(googleSetup.createManagedChannel).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    open();
    expect(screen.queryByRole("img", { name: "Organization logo preview" })).not.toBeInTheDocument();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Choose Logo…" })));
    fireEvent.change(screen.getByLabelText("Organization Name"), { target: { value: "River Design" } });
    fireEvent.change(screen.getByLabelText("Update File URL"), { target: { value: "https://example.com/team.cbor" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save Team Setup" })));
    expect(googleSetup.createManagedChannel).toHaveBeenCalledWith(expect.objectContaining({
      orgName: "River Design", logoPngBase64: logo, clientIds: [],
    }));
  });

});

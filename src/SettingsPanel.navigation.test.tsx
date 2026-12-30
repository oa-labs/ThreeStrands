import { openUrl } from "./openExternal";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RecordingContext } from "./recordingContext";
import { recordingController } from "./test/recordingController";
import { SETTINGS_SECTIONS } from "./SettingsPanel";
import { SettingsHarness } from "./test/settingsHarness";
import * as replicatedSync from "./replicatedSync";

// The default harness cannot record, so the Meeting Recording group is not listed.
const LISTED_SECTIONS = SETTINGS_SECTIONS.filter((item) => item.group !== "Meeting Recording");

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

async function openSettings() {
  render(<SettingsHarness />);
  return screen.findByRole("dialog", { name: "Settings" });
}

describe("settings section navigation", () => {
  beforeEach(() => {
    localStorage.clear();
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      configurable: true,
      value: {
        transformCallback: vi.fn(() => 1),
        unregisterCallback: vi.fn(),
        // Match native response shapes while the test visits settings sections.
        // Font lookup is cached per module, so it also needs a real list.
        invoke: vi.fn(async (command: string) => {
          switch (command) {
            case "list_system_font_families":
            case "replicated_sync_status":
            case "replicated_sync_conflicts":
            case "replicated_sync_pending_requests":
            case "replicated_sync_device_roster":
            case "replicated_sync_list_join_codes":
            case "replicated_sync_join_code_notices":
            case "ai_configured_providers":
            case "ai_usage_summary":
            case "ai_activity":
            case "list_shared_links": return [];
            case "attachment_sharing_status": return { state: "unconfigured", message: null };
            case "ai_request_snapshot":
              return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
            case "replicated_sync_enabled": return true;
            case "replicated_sync_beta_enabled":
            case "replicated_sync_protocol_reset_notice":
            case "ai_migrate_legacy_api_key": return false;
            case "replicated_sync_enrollment_status": return { state: "notStarted" };
            case "note_publishing_settings": return { destination: null, publications: [] };
            case "get_download_settings": return { customDirectory: null, effectiveDirectory: "/Users/test/Downloads", promptEachTime: true };
            case "profiles_snapshot": return {
              activeProfileId: "default",
              activeProfileName: "Default",
              activeDataDir: "/Users/test/Library/Application Support/app.threestrands.mail",
              isCustomDir: false,
              defaultProfileId: "default",
              profiles: [
                {
                  id: "default",
                  name: "Default",
                  path: "/Users/test/Library/Application Support/app.threestrands.mail",
                  isActive: true,
                  isDefault: true,
                  isBuiltinDefault: true,
                  createdAt: "2026-01-01T00:00:00Z",
                  isOpen: true,
                  lastUsedAt: "2026-01-01T00:00:00Z",
                  mailAccounts: [],
                  calendarAccounts: [],
                },
              ],
            };
            default: return 1;
          }
        }),
      },
    });
    Object.defineProperty(window, "__TAURI_EVENT_PLUGIN_INTERNALS__", {
      configurable: true,
      value: { unregisterListener: vi.fn() },
    });
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.restoreAllMocks();
  });

  it("opens contextual help for appearance, accounts, privacy, transfer, and delivery diagnostics", async () => {
    const dialog = await openSettings();
    for (const [section, slug] of [["Reading & Triage", "triage#mark-as-read"], ["Appearance", "appearance"], ["Mail Accounts", "mail-accounts"], ["Organizations", "mail-accounts#organizations"], ["Privacy", "privacy"], ["Data Transfer", "settings-and-sync"], ["Diagnostics", "troubleshooting"]] as const) {
      fireEvent.click(within(dialog).getByRole("button", { name: section }));
      await act(async () => fireEvent.click(within(dialog).getByRole("button", { name: `Help with ${section}` })));
      expect(openUrl).toHaveBeenLastCalledWith(`https://www.threestrands.app/docs/${slug.replace("#", ".html#")}${slug.includes("#") ? "" : ".html"}`);
    }
  });

  it("shows when Organizations help is opening and makes failure visible", async () => {
    let rejectHelp!: (error: Error) => void;
    vi.mocked(openUrl).mockImplementationOnce(() => new Promise<void>((_resolve, reject) => {
      rejectHelp = reject;
    }));
    const dialog = await openSettings();
    fireEvent.click(within(dialog).getByRole("button", { name: "Organizations" }));
    const help = within(dialog).getByRole("button", { name: "Help with Organizations" });
    fireEvent.click(help);
    expect(help).toBeDisabled();
    expect(within(dialog).getByRole("status")).toHaveTextContent("Opening help in your browser");
    await act(async () => rejectHelp(new Error("Browser unavailable.")));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Could not open help.");
    expect(help).toBeEnabled();
  });

  it("opens every page with a section heading that does not repeat the page title", async () => {
    const dialog = await openSettings();
    const nav = within(dialog).getByRole("navigation");
    const panel = dialog.querySelector(".settings-panel") as HTMLElement;
    const sections = within(nav).getAllByRole("button").map((button) => button.textContent ?? "");
    expect(sections).toEqual(LISTED_SECTIONS.map((item) => item.label));
    for (const section of sections) {
      fireEvent.click(within(nav).getByRole("button", { name: section }));
      await waitFor(() => {
        // The page header is the only page-level intro; content opens with a heading, never a paragraph.
        const first = [...panel.querySelectorAll("h3, p")].find((element) => !element.closest(".settings-page-header"));
        expect(first?.tagName, section).toBe("H3");
        expect(first?.textContent, section).not.toBe(section);
      });
    }
  });

  it("lists Meeting Recording sections only on a device that can record, and opens their help", async () => {
    const dialog = await openSettings();
    for (const label of ["Recording & Menu Bar", "Transcription & Vocabulary", "Summaries"]) {
      expect(within(dialog).queryByRole("button", { name: label })).not.toBeInTheDocument();
    }
    cleanup();
    render(<RecordingContext.Provider value={recordingController()}><SettingsHarness initialSection="meetingRecording" /></RecordingContext.Provider>);
    const supported = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(supported).getByText("Meeting Recording")).toBeInTheDocument();
    expect(within(supported).getByRole("button", { name: "Recording & Menu Bar" })).toHaveAttribute("aria-current", "true");
    expect(await within(supported).findByRole("region", { name: "Recording & Menu Bar" })).toBeInTheDocument();
    fireEvent.click(within(supported).getByRole("button", { name: "Help with Recording & Menu Bar" }));
    expect(openUrl).toHaveBeenLastCalledWith("https://www.threestrands.app/docs/meeting-recording.html");

    fireEvent.click(within(supported).getByRole("button", { name: "Transcription & Vocabulary" }));
    expect(await within(supported).findByRole("region", { name: "Transcription & Vocabulary" })).toBeInTheDocument();

    fireEvent.click(within(supported).getByRole("button", { name: "Summaries" }));
    expect(await within(supported).findByRole("region", { name: "Summaries" })).toBeInTheDocument();
  });

  it("falls back to the first page when a saved Meeting Recording page is not available", async () => {
    render(<SettingsHarness initialSection="meetingSummaries" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(dialog).queryByRole("region", { name: "Summaries" })).not.toBeInTheDocument();
    expect(within(dialog).getByRole("heading", { name: "Appearance", level: 2 })).toBeInTheDocument();
  });

  it("searches for IMAP setup in Mail Accounts", async () => {
    const dialog = await openSettings();
    fireEvent.change(within(dialog).getByRole("searchbox", { name: "Search Settings" }), { target: { value: "IMAP" } });
    expect(within(dialog).getByRole("button", { name: "Mail Accounts" })).toHaveAttribute("aria-current", "true");
    expect(within(dialog).getByRole("button", { name: "Add Account" })).toBeInTheDocument();
  });

  it("cycles between sections with the arrow keys, wrapping at each end", async () => {
    const dialog = await openSettings();
    expect(within(dialog).getByRole("button", { name: "Replicated Sync" })).toBeInTheDocument();
    const appearanceButton = within(dialog).getByRole("button", { name: "Appearance" });
    expect(appearanceButton).toHaveAttribute("aria-current", "true");

    fireEvent.keyDown(appearanceButton, { key: "ArrowDown" });
    const defaultAppsButton = within(dialog).getByRole("button", { name: "Default Apps" });
    expect(defaultAppsButton).toHaveAttribute("aria-current", "true");
    expect(defaultAppsButton).toHaveFocus();
    expect(within(dialog).getByRole("region", { name: "Default Apps" })).toBeInTheDocument();

    fireEvent.keyDown(defaultAppsButton, { key: "ArrowDown" });
    const downloadsButton = within(dialog).getByRole("button", { name: "Downloads" });
    expect(downloadsButton).toHaveAttribute("aria-current", "true");
    expect(downloadsButton).toHaveFocus();
    expect(within(dialog).getByRole("region", { name: "Downloads" })).toBeInTheDocument();

    fireEvent.keyDown(downloadsButton, { key: "ArrowDown" });
    const accountsButton = within(dialog).getByRole("button", { name: "Mail Accounts" });
    expect(accountsButton).toHaveAttribute("aria-current", "true");
    expect(accountsButton).toHaveFocus();
    expect(within(dialog).getByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();

    fireEvent.keyDown(accountsButton, { key: "ArrowUp" });
    fireEvent.keyDown(downloadsButton, { key: "ArrowUp" });
    fireEvent.keyDown(defaultAppsButton, { key: "ArrowUp" });
    expect(appearanceButton).toHaveAttribute("aria-current", "true");
    expect(appearanceButton).toHaveFocus();

    // Wraps past the first section to the last one.
    fireEvent.keyDown(appearanceButton, { key: "ArrowUp" });
    const lastButton = within(dialog).getByRole("button", { name: "Data Transfer" });
    expect(lastButton).toHaveAttribute("aria-current", "true");
    expect(lastButton).toHaveFocus();
  });

  it.each(["search", "section control"])("keeps arrow navigation working after clicking a section from %s", async (focusOrigin) => {
    const dialog = await openSettings();
    const previousControl = focusOrigin === "search"
      ? within(dialog).getByRole("searchbox", { name: "Search Settings" })
      : within(dialog).getByRole("slider", { name: "Email Zoom" });
    previousControl.focus();

    // A click alone does not focus buttons in macOS WebKit. Send subsequent
    // keys to the actual focused element, as the browser does.
    const defaultApps = within(dialog).getByRole("button", { name: "Default Apps" });
    fireEvent.click(defaultApps);
    expect(defaultApps).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    const downloads = within(dialog).getByRole("button", { name: "Downloads" });
    expect(downloads).toHaveAttribute("aria-current", "true");
    expect(downloads).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    expect(defaultApps).toHaveAttribute("aria-current", "true");
    expect(defaultApps).toHaveFocus();
  });

  it("shows a decorative icon for every section without changing its accessible name", async () => {
    const dialog = await openSettings();
    const nav = within(dialog).getByRole("navigation", { name: "Settings sections" });
    const sectionButtons = Array.from(nav.querySelectorAll<HTMLButtonElement>("button[data-section-id]"));
    expect(sectionButtons.map((button) => button.dataset.sectionId)).toEqual(LISTED_SECTIONS.map((item) => item.id));
    for (const button of sectionButtons) {
      const icon = button.querySelector("svg");
      expect(icon).not.toBeNull();
      expect(icon).toHaveAttribute("aria-hidden", "true");
    }
    const headerIcon = dialog.querySelector(".settings-page-icon");
    expect(headerIcon).toHaveAttribute("aria-hidden", "true");
    expect(headerIcon?.querySelector("svg")).not.toBeNull();
    expect(within(dialog).getByRole("heading", { name: "Appearance" })).toBeInTheDocument();
  });

  it("groups and searches settings by control keywords", async () => {
    const dialog = await openSettings();
    expect(within(dialog).getByText("General")).toBeInTheDocument();
    expect(within(dialog).getByText("Accounts")).toBeInTheDocument();
    expect(within(dialog).getByRole("heading", { name: "Appearance" })).toBeInTheDocument();
    expect(within(dialog).getByText("Changes save automatically")).toBeInTheDocument();
    expect(within(dialog).queryByRole("spinbutton", { name: "Mark Read Delay in Seconds" })).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Reading & Triage" }));
    expect(within(dialog).getByRole("spinbutton", { name: "Mark Read Delay in Seconds" })).toBeInTheDocument();
    const archive = within(dialog).getByRole("checkbox", { name: "Mark Read When Archiving" });
    expect(archive).not.toBeChecked();
    expect(archive).toHaveAccessibleDescription();
    fireEvent.click(archive);
    expect(archive).toBeChecked();
    expect(localStorage.getItem("threestrands.settings.markReadOnArchive")).toBe("true");
    // Pages with explicit Save buttons must not claim everything autosaves.
    fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
    expect(within(dialog).queryByText("Changes save automatically")).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Appearance" }));

    const search = within(dialog).getByRole("searchbox", { name: "Search Settings" });
    expect(search).toHaveAttribute("writingsuggestions", "false");
    search.focus();
    fireEvent.change(search, { target: { value: "minimum email font size" } });
    expect(within(dialog).getByRole("button", { name: "Appearance" })).toHaveAttribute("aria-current", "true");
    expect(within(dialog).getByRole("combobox", { name: "Minimum Email Font Size" })).toBeInTheDocument();
    expect(within(dialog).getByRole("slider", { name: "Email Zoom" })).toBeInTheDocument();
    fireEvent.change(search, {
      target: { value: "remote images" },
    });

    expect(search).toHaveFocus();
    expect(within(dialog).getByRole("button", { name: "Privacy" })).toHaveAttribute("aria-current", "true");
    expect(within(dialog).getByRole("region", { name: "Privacy" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Appearance" })).not.toBeInTheDocument();

    // The writing profile is a Workflow section of its own, not part of AI Provider.
    fireEvent.change(search, { target: { value: "review instructions" } });
    expect(within(dialog).getByRole("button", { name: "Writing Profile" })).toHaveAttribute("aria-current", "true");
    expect(within(dialog).getByText("Workflow")).toBeInTheDocument();
    expect(within(dialog).getByRole("region", { name: "Writing Profile" })).toBeInTheDocument();
    const nav = within(dialog).getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).queryByRole("button", { name: "Providers" })).not.toBeInTheDocument();
  });

  it("orders sections by task within each group", async () => {
    const dialog = await openSettings();
    const nav = within(dialog).getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getAllByRole("button").map((button) => button.textContent)).toEqual([
      "Appearance", "Default Apps", "Downloads",
      "Mail Accounts", "Calendar Accounts", "Organizations",
      "Reading & Triage", "Split Inboxes", "Muted Senders", "Signatures", "Snippets", "Writing Profile", "Notes",
      "Profiles", "Account Defaults", "Meeting Types",
      "Providers", "Settings & Models", "Activity",
      "Access & Permissions", "Client Setup & Remote", "Tokens & Activity",
      "Replicated Sync",
      "Privacy", "Diagnostics", "App Profiles", "Data Transfer",
    ]);
    expect(within(nav).getByText("AI Features")).toBeInTheDocument();
    expect(within(nav).getByText("Connected Assistants")).toBeInTheDocument();
  });

  it("opens Organizations from Mail Accounts and shows the join-code workflow", async () => {
    const dialog = await openSettings();
    fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
    expect(within(dialog).queryByRole("button", { name: "Enter Join Code…" })).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Manage Organizations…" }));
    expect(within(dialog).getByRole("button", { name: "Organizations" })).toHaveAttribute("aria-current", "true");
    const organizations = within(dialog).getByRole("region", { name: "Organizations" });
    fireEvent.click(within(organizations).getByRole("button", { name: "Enter Join Code…" }));
    expect(within(organizations).getByLabelText("Organization Join Code")).toBeVisible();
  });

  it("offers a single disconnect action when Replicated Sync is enabled without a group", async () => {
    const dialog = await openSettings();
    fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: /More actions for/ }));
    expect(within(dialog).queryByRole("menuitem", { name: "IMAP Editing Device…" })).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("menuitem", { name: "Disconnect…" }));
    const confirm = within(dialog).getByRole("group", { name: "Disconnect mail account confirmation" });
    expect(within(confirm).getAllByRole("button")).toHaveLength(2);
    expect(within(confirm).getByRole("button", { name: "Disconnect Account" })).toBeEnabled();
    expect(confirm).not.toHaveTextContent(/device/i);
    expect(confirm).toHaveTextContent(/local mail cache/i);
  });

  it("puts both account removal scopes behind one confirmation", async () => {
    vi.spyOn(replicatedSync, "replicatedSyncEnrollmentStatus").mockResolvedValue({ state: "enrolled", deviceCount: 2 });
    const dialog = await openSettings();
    fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
    const menu = await within(dialog).findByRole("button", { name: /More actions for/ });
    expect(within(dialog).queryByRole("button", { name: "Disconnect…" })).not.toBeInTheDocument();
    fireEvent.click(menu);
    fireEvent.click(within(dialog).getByRole("menuitem", { name: "Disconnect…" }));

    const confirm = within(dialog).getByRole("group", { name: "Disconnect mail account confirmation" });
    expect(within(confirm).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(within(confirm).getByRole("button", { name: "Disconnect this device" })).toBeInTheDocument();
    expect(within(confirm).getByRole("button", { name: "Remove on all devices" })).toBeInTheDocument();

    // "Remove on all devices" opens a second "are you sure?" step rather than
    // acting immediately, since it affects every device.
    fireEvent.click(within(confirm).getByRole("button", { name: "Remove on all devices" }));
    const sure = within(dialog).getByRole("group", { name: "Remove mail account on all devices confirmation" });
    expect(within(sure).getByRole("button", { name: "Yes, remove everywhere" })).toBeInTheDocument();
    // Backing out of the second step returns to the first confirmation.
    fireEvent.click(within(sure).getByRole("button", { name: "Keep connected" }));
    const back = within(dialog).getByRole("group", { name: "Disconnect mail account confirmation" });

    fireEvent.click(within(back).getByRole("button", { name: "Cancel" }));
    expect(within(dialog).queryByRole("group", { name: "Disconnect mail account confirmation" })).not.toBeInTheDocument();
    expect(menu).toHaveFocus();
  });

  it("clears section-local password drafts when navigating away and back", async () => {
    const dialog = await openSettings();
    fireEvent.click(within(dialog).getByRole("button", { name: "Data Transfer" }));
    for (const label of ["Export Password", "Confirm Password", "Backup File Password"]) {
      fireEvent.change(within(dialog).getByLabelText(label), { target: { value: "temporary password" } });
    }

    fireEvent.click(within(dialog).getByRole("button", { name: "Diagnostics" }));
    expect(within(dialog).queryByRole("region", { name: "Data transfer" })).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Data Transfer" }));
    for (const label of ["Export Password", "Confirm Password", "Backup File Password"]) {
      expect(within(dialog).getByLabelText(label)).toHaveValue("");
    }
  });
});

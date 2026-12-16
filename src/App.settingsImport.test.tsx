import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./userPreferences", async (importOriginal) => {
  const original = await importOriginal<typeof import("./userPreferences")>();
  return {
    ...original,
    previewSettingsImport: vi.fn(),
    applySettingsImport: vi.fn(),
  };
});

import { App } from "./App";
import { applySettingsImport, previewSettingsImport } from "./userPreferences";
import { holdRecoveryPhrase, pendingRecoveryPhrase } from "./RecoveryPhraseDialog";
import { installTauriInternals } from "./test/tauriInternals";

function fakeTauriInternals() {
  return {
    transformCallback: vi.fn(() => 1),
    unregisterCallback: vi.fn(),
    // Font lookup is cached per module, so answer it with a real list.
    invoke: vi.fn(async (command: string) => (
      command === "list_system_font_families" || command === "take_pending_mail_links" ? [] : 1
    )),
  };
}

describe("settings import navigation", () => {
  // Settings is lazy-loaded. Warm the module cache so opening it is not a cold import.
  beforeAll(async () => {
    await import("./SettingsPanel");
  });

  beforeEach(() => {
    localStorage.clear();
    installTauriInternals(fakeTauriInternals());
    Object.defineProperty(window, "__TAURI_EVENT_PLUGIN_INTERNALS__", {
      configurable: true,
      value: { unregisterListener: vi.fn() },
    });
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("keeps Settings open and switches to Accounts after an import", async () => {
    // A file whose accounts are all already set up here applies straight away.
    vi.mocked(previewSettingsImport).mockResolvedValue({ accounts: [] });
    vi.mocked(applySettingsImport).mockResolvedValue({
      preferences: {
        theme: "dark",
        accent: "rose",
        fontScale: 110,
        fontFamily: "Georgia",
        emailMinimumFontSize: 18,
        emailZoom: 125,
        markReadOnArchive: true,
        autoReadDelaySeconds: 8,
        loadRemoteImages: true,
        selectedAccountId: null,
        aiProvider: "none",
        aiModel: "",
        aiFastModel: "",
        aiEndpoint: "",
        aiFeatures: {
          draftAssist: false,
          summarize: false,
          actionExtraction: false,
          contactEnrichment: false,
          proactiveBriefs: false,
          proactiveKnownSendersOnly: false,
          threadChat: false,
          meetingAssistance: false,
          commitmentVerification: false,
        },
        availabilityPreferences: {
          timeZone: "UTC",
          workingWindows: [1, 2, 3, 4, 5].map((weekday) => ({ weekday, start: "09:00", end: "17:00" })),
          defaultDurationMinutes: 30,
          slotIncrementMinutes: 15,
          driveTimeBufferMinutes: 0,
          minimumNoticeMinutes: 120,
          meetingBreakMinutes: 15,
          maxMeetingsPerDay: 3,
        },
      },
      accountCount: 2,
      splitInboxCount: 1,
      contactCount: 0,
      contactGroupCount: 0,
      senderRuleCount: 0,
      calendarAccountCount: 0,
    });

    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });

    fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Data Transfer" }));

    const dataTransfer = within(dialog).getByRole("region", { name: "Data transfer" });
    fireEvent.change(within(dataTransfer).getByLabelText("Backup File Password"), {
      target: { value: "password123" },
    });
    fireEvent.click(within(dataTransfer).getByRole("button", {
      name: "Choose Encrypted Settings File",
    }));

    await waitFor(() => {
      expect(within(dialog).getByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();
    });
    expect(within(dialog).getByRole("button", { name: "Mail Accounts" })).toHaveAttribute(
      "aria-current",
      "true",
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Reading & Triage" }));
    expect(within(dialog).getByRole("checkbox", { name: "Mark Read When Archiving" })).toBeChecked();
    expect(within(dialog).getByRole("spinbutton", { name: "Mark Read Delay in Seconds" })).toHaveValue(8);
    expect(previewSettingsImport).toHaveBeenCalledWith("password123");
    expect(applySettingsImport).toHaveBeenCalledWith([]);
    expect(localStorage.getItem("threestrands.settings.emailZoom")).toBe("125");
    fireEvent.click(within(dialog).getByRole("button", { name: "Profiles" }));
    expect(within(dialog).getByRole("combobox", { name: "Minimum Notice" })).toHaveValue("120");
    expect(within(dialog).getByRole("combobox", { name: "Break Between Meetings" })).toHaveValue("15");
    expect(within(dialog).getByRole("combobox", { name: "Daily Meeting Limit" })).toHaveValue("3");
    expect(document.documentElement).toHaveAttribute("data-theme", "dark");
    expect(document.documentElement).toHaveAttribute("data-accent", "rose");
  });
});

describe("settings section keyboard navigation", () => {
  beforeEach(() => {
    localStorage.clear();
    installTauriInternals(fakeTauriInternals());
    Object.defineProperty(window, "__TAURI_EVENT_PLUGIN_INTERNALS__", {
      configurable: true,
      value: { unregisterListener: vi.fn() },
    });
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("reopens the last section from the sidebar, keyboard shortcut, and command palette", async () => {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const settingsButton = screen.getByRole("button", { name: "Settings (Ctrl+,)" });
    settingsButton.focus();
    fireEvent.click(settingsButton);
    let dialog = await screen.findByRole("dialog", { name: "Settings" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));

    fireEvent.click(settingsButton);
    dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("button", { name: "Mail Accounts" })).toHaveFocus();
    expect(within(dialog).getByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(settingsButton).toHaveFocus();

    fireEvent.keyDown(window, { key: ",", metaKey: true });
    dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("button", { name: "Mail Accounts" })).toHaveAttribute("aria-current", "true");
    fireEvent.keyDown(window, { key: "Escape" });

    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));
    const palette = await screen.findByRole("dialog", { name: "Command Palette" });
    fireEvent.click(within(palette).getByRole("button", { name: /Open Settings/ }));
    dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("button", { name: "Mail Accounts" })).toHaveAttribute("aria-current", "true");
  });

  it("restores the last section after restarting the app", async () => {
    const { unmount } = render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
    let dialog = await screen.findByRole("dialog", { name: "Settings" });
    const appearance = within(dialog).getByRole("button", { name: "Appearance" });
    fireEvent.keyDown(appearance, { key: "ArrowDown" });
    expect(within(dialog).getByRole("button", { name: "Default Apps" })).toHaveAttribute("aria-current", "true");
    unmount();

    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
    dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("button", { name: "Default Apps" })).toHaveAttribute("aria-current", "true");
    expect(within(dialog).getByRole("button", { name: "Default Apps" })).toHaveFocus();
  });

  it("keeps IMAP entry inside the Settings modal keyboard boundary", async () => {
    const { container } = render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const settingsButton = screen.getByRole("button", { name: "Settings (Ctrl+,)" });
    settingsButton.focus();
    fireEvent.click(settingsButton);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Add Account" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "IMAP" }));
    const email = within(dialog).getByLabelText("Email Address");
    expect(email).toHaveFocus();
    expect(dialog).toHaveAttribute("data-shortcut-scope", "modal");
    expect(container.inert).toBe(true);
    expect(container).toHaveAttribute("aria-hidden", "true");

    const close = within(dialog).getByRole("button", { name: "Close" });
    const lastControl = within(dialog).getByRole("button", { name: "Manage Organizations…" });
    expect(lastControl).toBeEnabled();
    lastControl.focus();
    fireEvent.keyDown(lastControl, { key: "Tab" });
    expect(close).toHaveFocus();
    fireEvent.keyDown(close, { key: "Tab", shiftKey: true });
    expect(lastControl).toHaveFocus();
    email.focus();
    fireEvent.keyDown(email, { key: "e" });
    expect(within(dialog).getByLabelText("Email Address")).toHaveFocus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Settings" })).not.toBeInTheDocument();
    expect(settingsButton).toHaveFocus();
    expect(container.inert).toBeFalsy();
  });

  it("keeps a pending recovery phrase reachable above Settings and protects it from Escape", async () => {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    act(() => holdRecoveryPhrase("one two three four"));

    fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
    const recovery = await screen.findByRole("dialog", { name: "Save Your Recovery Phrase" });
    try {
      expect(recovery.parentElement).not.toHaveAttribute("aria-hidden");
      expect(recovery.parentElement!.inert).toBeFalsy();
      expect(within(recovery).getByRole("button", { name: "Copy" })).toHaveFocus();
      fireEvent.keyDown(window, { key: "Escape" });
      expect(pendingRecoveryPhrase()).toBe("one two three four");
      expect(screen.getByRole("dialog", { name: "Settings", hidden: true })).toBeInTheDocument();
    } finally {
      fireEvent.click(within(recovery).getByRole("button", { name: "I’ve written it down" }));
    }

    expect(pendingRecoveryPhrase()).toBeNull();
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeInTheDocument();
  });
});

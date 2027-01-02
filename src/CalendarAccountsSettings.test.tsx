import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CALENDAR_COLORS_KEY, resetCalendarColorsForTests } from "./calendarColors";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, MicrosoftOAuthClientSummary } from "./domain";
import { CalendarAccountsSettings } from "./CalendarAccountsSettings";
import * as replicatedSync from "./replicatedSync";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetCalendarColorsForTests();
  vi.restoreAllMocks();
});

const account: CalendarAccount = { email: "me@example.com", status: "connected" } as CalendarAccount;

function makeOauthClients(clients: Array<{
  clientId: string;
  displayName: string;
  projectId: string | null;
  createdAt: string;
  secretAvailable: boolean;
  mailAccounts: string[];
  calendarAccounts: string[];
}> = []) {
  return {
    clients,
    refresh: vi.fn().mockResolvedValue(clients),
    pickFile: vi.fn().mockResolvedValue(null),
    stageOrgCode: vi.fn(),
    saveStaged: vi.fn(),
    cancelStaged: vi.fn().mockResolvedValue(undefined),
    rename: vi.fn(),
    remove: vi.fn().mockResolvedValue(undefined),
    exportOrgCode: vi.fn(),
  };
}

function renderPicker(props: {
  accounts?: CalendarAccount[];
  calendars?: CalendarOption[];
  calendarsError?: string | null;
  calendarFailures?: Record<string, string>;
  calendarsLoaded: boolean;
  onRemove?: (email: string) => Promise<void>;
  onRemoveEverywhere?: (email: string) => Promise<void>;
}) {
  render(
    <CalendarAccountsSettings
      authStatus={null}
      accounts={props.accounts ?? [account]}
      calendars={props.calendars ?? []}
      calendarsError={props.calendarsError ?? null}
      calendarFailures={props.calendarFailures}
      calendarsLoaded={props.calendarsLoaded}
      onAdd={vi.fn()}
      onReconnect={vi.fn()}
      onRemove={props.onRemove ?? vi.fn()}
      onRemoveEverywhere={props.onRemoveEverywhere ?? vi.fn()}
      onReorder={vi.fn()}
      onSetSelection={vi.fn()}
      onSetAvailabilitySelection={vi.fn()}
    />,
  );
  // Tests with several accounts, or only a needs-reconnect one, do not use
  // this return value; the single-account tests below do.
  return screen.queryAllByRole("group", { name: "Calendars shown in the sidebar" })[0]!;
}

function openAvailabilityDisclosure() {
  const toggle = screen.getByRole("button", { name: "Calendars used for availability" });
  if (toggle.getAttribute("aria-expanded") !== "true") {
    fireEvent.click(toggle);
  }
  return screen.getByRole("group", { name: "Calendars used for availability" });
}

function openMoreAction(email: string, actionLabel: string) {
  fireEvent.click(screen.getByRole("button", { name: `More actions for ${email}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: actionLabel }));
}

describe("calendar account picker", () => {
  it("shows loading only until the calendar list first arrives", () => {
    expect(renderPicker({ calendarsLoaded: false })).toHaveTextContent("Loading calendars…");
  });

  it("says when a loaded account has no calendars instead of loading forever", () => {
    const picker = renderPicker({ calendarsLoaded: true });
    expect(picker).toHaveTextContent("No calendars found for this account.");
    expect(picker).not.toHaveTextContent("Loading");
  });

  it("says the list could not be loaded when fetching calendars failed", () => {
    const picker = renderPicker({ calendarsLoaded: false, calendarsError: "calendar offline" });
    expect(picker).toHaveTextContent("Calendars couldn’t be loaded.");
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("calendar offline");
    const list = screen.getByRole("list");
    expect(Boolean(alert.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
  });

  it("shows a per-account failure only on that account's card while the other account lists its calendars", () => {
    const work = { email: "work@example.com", status: "connected" } as CalendarAccount;
    const home = { email: "home@example.com", status: "connected" } as CalendarAccount;
    renderPicker({
      accounts: [work, home],
      calendarsLoaded: true,
      calendars: [{ id: "home-main", accountId: home.email, name: "Home", primary: true, selected: true, writable: true }],
      calendarFailures: { [work.email]: "invalid_grant: token revoked" },
    });

    const workCard = screen.getByTitle(work.email).closest(".account-card") as HTMLElement;
    const homeCard = screen.getByTitle(home.email).closest(".account-card") as HTMLElement;
    // The only alert on the page is the failing card's own.
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(within(workCard).getByRole("alert")).toHaveTextContent("invalid_grant: token revoked");
    expect(within(workCard).getByRole("group", { name: "Calendars shown in the sidebar" }))
      .toHaveTextContent("Calendars couldn’t be loaded.");
    expect(within(homeCard).queryByRole("alert")).not.toBeInTheDocument();
    expect(within(homeCard).getByRole("checkbox", { name: "Home (Primary)" })).toBeChecked();
  });

  it("shows Needs reconnect and Reconnect beside the failure once the backend marks the account", () => {
    const work = { email: "work@example.com", status: "needs_reauth" } as CalendarAccount;
    renderPicker({
      accounts: [work],
      calendarsLoaded: true,
      calendarFailures: { [work.email]: "invalid_grant: token revoked" },
    });

    const card = screen.getByTitle(work.email).closest(".account-card") as HTMLElement;
    expect(within(card).getByText("Needs reconnect")).toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Reconnect" })).toBeInTheDocument();
    expect(within(card).getByRole("alert")).toHaveTextContent("invalid_grant: token revoked");
    expect(within(card).queryByRole("group", { name: "Calendars shown in the sidebar" })).not.toBeInTheDocument();
  });

  it("lists the account's calendars once loaded", () => {
    const picker = renderPicker({
      calendarsLoaded: true,
      calendars: [{ id: "primary", accountId: account.email, name: "Me", primary: true, selected: true } as CalendarOption],
    });
    expect(within(picker).getByRole("checkbox", { name: "Me (Primary)" })).toBeChecked();
  });

  it("lists the primary calendar first and the rest alphabetically in both pickers", () => {
    renderPicker({
      calendarsLoaded: true,
      calendars: [
        { id: "z", accountId: account.email, name: "Zed", primary: false, selected: false } as CalendarOption,
        { id: "b", accountId: account.email, name: "beta", primary: false, selected: false } as CalendarOption,
        { id: "me", accountId: account.email, name: "Me", primary: true, selected: false } as CalendarOption,
        { id: "a", accountId: account.email, name: "Alpha", primary: false, selected: false } as CalendarOption,
      ],
    });
    openAvailabilityDisclosure();
    const names = (legend: string) => within(screen.getByRole("group", { name: legend }))
      .getAllByRole("checkbox").map((box) => box.closest("label")?.textContent);
    const expected = ["Me (Primary)", "Alpha", "beta", "Zed"];
    expect(names("Calendars shown in the sidebar")).toEqual(expected);
    expect(names("Calendars used for availability")).toEqual(expected);
  });

  it("defaults availability to primary while keeping visibility separate", async () => {
    const change = vi.fn().mockResolvedValue(undefined);
    const visible = vi.fn().mockResolvedValue(undefined);
    const calendars: CalendarOption[] = [
      { id: "primary", accountId: account.email, name: "Me", primary: true, selected: false, writable: true },
      { id: "holiday", accountId: account.email, name: "Holidays", primary: false, selected: true, writable: false },
    ];
    render(<CalendarAccountsSettings authStatus={null} accounts={[account]} calendars={calendars} calendarsLoaded calendarsError={null}
      onAdd={vi.fn()} onReconnect={vi.fn()} onRemove={vi.fn()} onRemoveEverywhere={vi.fn()} onReorder={vi.fn()}
      onSetSelection={visible} onSetAvailabilitySelection={change} />);
    const toggle = screen.getByRole("button", { name: "Calendars used for availability" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).toHaveAccessibleDescription("Primary calendar only");
    const availability = openAvailabilityDisclosure();
    const shown = screen.getByRole("group", { name: "Calendars shown in the sidebar" });
    expect(within(availability).getByRole("checkbox", { name: "Me (Primary)" })).toBeChecked();
    expect(within(availability).getByRole("checkbox", { name: "Holidays" })).not.toBeChecked();
    expect(within(shown).getByRole("checkbox", { name: "Holidays" })).toBeChecked();
    fireEvent.click(within(availability).getByRole("checkbox", { name: "Holidays" }));
    await waitFor(() => expect(change).toHaveBeenCalledWith(account.email, ["primary", "holiday"]));
    expect(visible).not.toHaveBeenCalled();
  });

  it("saves an explicit sidebar selection, including an empty one", async () => {
    const visible = vi.fn().mockResolvedValue(undefined);
    const calendars: CalendarOption[] = [
      { id: "primary", accountId: account.email, name: "Personal", primary: true, selected: true, writable: true },
      { id: "team", accountId: account.email, name: "Team", primary: false, selected: false, writable: true },
    ];
    render(<CalendarAccountsSettings authStatus={null} accounts={[account]} calendars={calendars} calendarsLoaded calendarsError={null}
      onAdd={vi.fn()} onReconnect={vi.fn()} onRemove={vi.fn()} onRemoveEverywhere={vi.fn()} onReorder={vi.fn()}
      onSetSelection={visible} onSetAvailabilitySelection={vi.fn()} />);
    const shown = screen.getByRole("group", { name: "Calendars shown in the sidebar" });
    const primary = within(shown).getByRole("checkbox", { name: "Personal (Primary)" });
    expect(primary).toBeChecked();
    fireEvent.click(primary);
    await waitFor(() => expect(visible).toHaveBeenCalledWith(account.email, []));
  });

  it("always includes an available holiday subscription without requiring it to be visible", () => {
    renderPicker({ calendarsLoaded: true, calendars: [{ id: "fr.fr#holiday@group.v.calendar.google.com", accountId: account.email, name: "Jours fériés", primary: false, selected: false, writable: false, availabilitySelected: false }] });
    const toggle = screen.getByRole("button", { name: "Calendars used for availability" });
    expect(toggle).toHaveAccessibleDescription("None selected · Holidays included");
    const availability = openAvailabilityDisclosure();
    expect(within(availability).getByRole("checkbox", { name: "Jours fériés (Included when available)" })).toBeChecked();
    expect(within(availability).getByRole("checkbox")).toBeDisabled();
    const shown = screen.getByRole("group", { name: "Calendars shown in the sidebar" });
    expect(within(shown).getByRole("checkbox", { name: "Jours fériés" })).not.toBeChecked();
  });

  it("summarizes multiple availability calendars and holiday subscriptions in the disclosure", () => {
    renderPicker({
      calendarsLoaded: true,
      calendars: [
        { id: "primary", accountId: account.email, name: "Primary", primary: true, selected: true, writable: true, availabilitySelected: true },
        { id: "team", accountId: account.email, name: "Team", primary: false, selected: false, writable: true, availabilitySelected: true },
        { id: "en.usa#holiday@group.v.calendar.google.com", accountId: account.email, name: "US Holidays", primary: false, selected: false, writable: false, availabilitySelected: false },
      ],
    });
    expect(screen.getByRole("button", { name: "Calendars used for availability" }))
      .toHaveAccessibleDescription("2 calendars selected · Holidays included");
  });

  it("picks a calendar's meeting color from its options menu", () => {
    const picker = renderPicker({
      calendarsLoaded: true,
      calendars: [
        { id: "primary", accountId: account.email, name: "Me", primary: true, selected: true } as CalendarOption,
        { id: "team", accountId: account.email, name: "Team", primary: false, selected: false } as CalendarOption,
      ],
    });
    fireEvent.click(within(picker).getByRole("button", { name: "Options for Team" }));
    const palette = within(picker).getByRole("menu", { name: "Color for Team" });
    // Sixteen colors plus Default.
    expect(within(palette).getAllByRole("menuitemradio")).toHaveLength(17);
    expect(within(palette).getByRole("menuitemradio", { name: "Default" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(within(palette).getByRole("menuitemradio", { name: "Purple" }));

    expect(JSON.parse(localStorage.getItem(CALENDAR_COLORS_KEY)!)).toEqual({ [account.email]: { team: "purple" } });
    const teamRow = within(picker).getByRole("checkbox", { name: "Team" }).closest(".calendar-color-row") as HTMLElement;
    expect(teamRow.style.getPropertyValue("--calendar-color")).toBe("#8a55c9");
    const meRow = within(picker).getByRole("checkbox", { name: "Me (Primary)" }).closest(".calendar-color-row") as HTMLElement;
    expect(meRow.style.getPropertyValue("--calendar-color")).toBe("");
    expect(within(picker).getByRole("button", { name: "Options for Team" })).toHaveFocus();
  });

  it("closes a calendar's color menu on Escape and returns focus to its options button", () => {
    const picker = renderPicker({
      calendarsLoaded: true,
      calendars: [{ id: "team", accountId: account.email, name: "Team", primary: false, selected: true } as CalendarOption],
    });
    const trigger = within(picker).getByRole("button", { name: "Options for Team" });
    fireEvent.click(trigger);
    const palette = within(picker).getByRole("menu", { name: "Color for Team" });
    within(palette).getByRole("menuitemradio", { name: "Default" }).focus();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(within(picker).queryByRole("menu", { name: "Color for Team" })).not.toBeInTheDocument();
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveFocus();
    expect(localStorage.getItem(CALENDAR_COLORS_KEY)).toBeNull();
  });

  it.each(["Disconnect Account", "Disconnect this device", "Remove on all devices"])("confirms the calendar removal scope: %s", async (scope) => {
    const onRemove = vi.fn().mockResolvedValue(undefined);
    const onRemoveEverywhere = vi.fn().mockResolvedValue(undefined);
    vi.spyOn(replicatedSync, "replicatedSyncEnabled").mockResolvedValue(true);
    vi.spyOn(replicatedSync, "replicatedSyncEnrollmentStatus").mockResolvedValue(
      scope === "Disconnect Account" ? { state: "notStarted" } : { state: "enrolled", deviceCount: 1 },
    );
    renderPicker({ calendarsLoaded: true, onRemove, onRemoveEverywhere });
    await act(async () => {});

    const moreActions = screen.getByRole("button", { name: `More actions for ${account.email}` });
    openMoreAction(account.email, "Disconnect…");
    const confirmation = screen.getByRole("group", { name: "Disconnect calendar account confirmation" });
    expect(within(confirmation).getByRole("button", { name: "Cancel" })).toHaveFocus();
    if (scope === "Disconnect Account") {
      expect(within(confirmation).getAllByRole("button")).toHaveLength(2);
      expect(confirmation).not.toHaveTextContent(/device/i);
    }
    expect(onRemove).not.toHaveBeenCalled();
    expect(onRemoveEverywhere).not.toHaveBeenCalled();
    fireEvent.click(within(confirmation).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("group", { name: "Disconnect calendar account confirmation" })).not.toBeInTheDocument();
    expect(moreActions).toHaveFocus();
    expect(onRemove).not.toHaveBeenCalled();
    expect(onRemoveEverywhere).not.toHaveBeenCalled();

    openMoreAction(account.email, "Disconnect…");
    fireEvent.click(within(screen.getByRole("group", { name: "Disconnect calendar account confirmation" })).getByRole("button", { name: scope }));
    if (scope === "Remove on all devices") {
      // The broadest scope is gated behind a second "are you sure?" step, so the
      // first click only reveals the confirmation and calls nothing yet.
      expect(onRemoveEverywhere).not.toHaveBeenCalled();
      const sure = screen.getByRole("group", { name: "Remove calendar account on all devices confirmation" });
      expect(within(sure).getByRole("button", { name: "Keep connected" })).toHaveFocus();
      fireEvent.click(within(sure).getByRole("button", { name: "Yes, remove everywhere" }));
    }
    const selected = scope === "Remove on all devices" ? onRemoveEverywhere : onRemove;
    const other = scope === "Remove on all devices" ? onRemove : onRemoveEverywhere;
    await waitFor(() => expect(selected).toHaveBeenCalledWith(account.email));
    expect(selected).toHaveBeenCalledTimes(1);
    expect(other).not.toHaveBeenCalled();
  });
});

describe("calendar account order", () => {
  const work = { email: "work@example.com", status: "connected" } as CalendarAccount;
  const home = { email: "home@example.com", status: "connected" } as CalendarAccount;
  const side = { email: "side@example.com", status: "connected" } as CalendarAccount;

  function renderAccounts(accounts: CalendarAccount[], onReorder = vi.fn().mockResolvedValue(undefined)) {
    render(
      <CalendarAccountsSettings
        authStatus={null}
        accounts={accounts}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={vi.fn()}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={onReorder}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );
    return onReorder;
  }

  it("moves an account up or down one place", async () => {
    const onReorder = renderAccounts([home, side, work]);

    fireEvent.click(screen.getByRole("button", { name: "Move work@example.com up" }));
    await waitFor(() => expect(onReorder).toHaveBeenCalledWith([home.email, work.email, side.email]));

    fireEvent.click(screen.getByRole("button", { name: "Move home@example.com down" }));
    await waitFor(() => expect(onReorder).toHaveBeenLastCalledWith([side.email, home.email, work.email]));
  });

  it("disables moves past either end", () => {
    renderAccounts([home, work]);
    expect(screen.getByRole("button", { name: "Move home@example.com up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move home@example.com down" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Move work@example.com up" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Move work@example.com down" })).toBeDisabled();
  });

  it("hides the order controls with a single account", () => {
    renderAccounts([work]);
    expect(screen.queryByRole("group", { name: "Reorder accounts for work@example.com" })).not.toBeInTheDocument();
  });

  it("shows why a new order could not be saved inline on the affected card", async () => {
    renderAccounts([home, work], vi.fn().mockRejectedValue(new Error("database locked")));
    fireEvent.click(screen.getByRole("button", { name: "Move work@example.com up" }));
    const workCard = screen.getByTitle(work.email).closest(".account-card") as HTMLElement;
    const homeCard = screen.getByTitle(home.email).closest(".account-card") as HTMLElement;
    expect(await within(workCard).findByRole("alert")).toHaveTextContent("database locked");
    expect(within(homeCard).queryByRole("alert")).not.toBeInTheDocument();
  });

  it("uses the More actions menu, footer reorder label, mutually exclusive panels, and reconnect focus restoration", () => {
    const needsReconnect: CalendarAccount = {
      email: "joel.reed@example.com",
      status: "needs_reauth",
      oauthClientMissing: true,
    } as CalendarAccount;
    const connectedWithClient: CalendarAccount = {
      email: "work@example.com",
      status: "connected",
      oauthClientName: "Acme Org",
    } as CalendarAccount;
    const calendars: CalendarOption[] = [
      { id: "primary", accountId: "work@example.com", name: "Work", primary: true, selected: true, writable: true },
      { id: "team", accountId: "work@example.com", name: "Team", primary: false, selected: false, writable: true },
    ];
    const oauthClients = makeOauthClients([{
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    }]);
    render(
      <CalendarAccountsSettings
        authStatus={null}
        oauthClients={oauthClients}
        accounts={[needsReconnect, connectedWithClient]}
        calendars={calendars}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={vi.fn()}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    const card = screen.getByTitle("joel.reed@example.com").closest(".account-card") as HTMLElement;
    const row = card.querySelector(".account-card-row") as HTMLElement;
    const footer = card.querySelector(".account-card-footer") as HTMLElement;
    expect(within(row).getByTitle("joel.reed@example.com")).toBeInTheDocument();
    expect(within(row).getByText("Needs reconnect")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Reconnect" })).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "More actions for joel.reed@example.com" })).toBeInTheDocument();
    expect(within(row).queryByRole("button", { name: "Change Google Sign-in Setup…" })).not.toBeInTheDocument();
    expect(within(row).queryByRole("button", { name: "Disconnect…" })).not.toBeInTheDocument();

    const missingSubtitle = card.querySelector(".account-card-email") as HTMLElement;
    expect(missingSubtitle).toHaveTextContent("Google setup missing");
    expect(missingSubtitle).toHaveClass("account-card-email--attention");
    expect(card).not.toHaveTextContent("Calendar events and availability");

    const connectedCard = screen.getByTitle("work@example.com").closest(".account-card") as HTMLElement;
    expect(connectedCard.querySelector(".account-card-email")).toHaveTextContent("Uses Acme Org · 1 of 2 calendars shown");

    expect(within(footer).getByText("Reorder accounts")).toBeInTheDocument();
    expect(within(footer).getByRole("group", { name: "Reorder accounts for joel.reed@example.com" })).toBeInTheDocument();

    // Clicking Reconnect opens the inline picker, hides the duplicate header Reconnect button,
    // labels the submit button "Reconnect Calendar", and restores focus on Cancel.
    fireEvent.click(within(row).getByRole("button", { name: "Reconnect" }));
    expect(within(row).queryByRole("button", { name: "Reconnect" })).not.toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Reconnect Calendar" })).toBeInTheDocument();
    fireEvent.click(within(card).getByRole("button", { name: "Cancel" }));
    expect(within(row).getByRole("button", { name: "Reconnect" })).toHaveFocus();

    // Opening Disconnect closes the sign-in setup picker and vice versa.
    openMoreAction("joel.reed@example.com", "Change Google Sign-in Setup…");
    expect(within(card).getByRole("group", { name: "Choose a Google Sign-In Setup" })).toBeInTheDocument();
    openMoreAction("joel.reed@example.com", "Disconnect…");
    expect(within(card).queryByRole("group", { name: "Choose a Google Sign-In Setup" })).not.toBeInTheDocument();
    expect(within(card).getByRole("group", { name: "Disconnect calendar account confirmation" })).toBeInTheDocument();
    openMoreAction("joel.reed@example.com", "Change Google Sign-in Setup…");
    expect(within(card).queryByRole("group", { name: "Disconnect calendar account confirmation" })).not.toBeInTheDocument();
    expect(within(card).getByRole("group", { name: "Choose a Google Sign-In Setup" })).toBeInTheDocument();
  });

  it("matches calendar avatars to mail account color and organization logo when available", () => {
    const logo = "data:image/png;base64,iVBORw0KGgo=";
    const personal: CalendarAccount = { email: "personal@example.com", status: "connected" } as CalendarAccount;
    const standalone: CalendarAccount = { email: "solo@example.com", status: "connected" } as CalendarAccount;
    render(
      <CalendarAccountsSettings
        authStatus={null}
        mailAccounts={[
          { email: "WORK@EXAMPLE.COM", color: "#2b6cb0", displayName: "Work", nickname: "Work" },
          { email: "personal@example.com", color: "#c53030", displayName: "Personal", nickname: null },
        ]}
        accountLogos={new Map([["WORK@EXAMPLE.COM", logo]])}
        accounts={[work, personal, standalone]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={vi.fn()}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    const workCard = screen.getByTitle("work@example.com").closest(".account-card") as HTMLElement;
    const workAvatar = workCard.querySelector(".calendar-account-avatar") as HTMLElement;
    expect(workAvatar.querySelector("img.account-logo")).toHaveAttribute("src", logo);
    expect(workAvatar.style.background).toBe("rgb(43, 108, 176)");

    const personalCard = screen.getByTitle("personal@example.com").closest(".account-card") as HTMLElement;
    const personalAvatar = personalCard.querySelector(".calendar-account-avatar") as HTMLElement;
    expect(personalAvatar.querySelector("img.account-logo")).toBeNull();
    expect(personalAvatar.style.background).toBe("rgb(197, 48, 48)");

    const soloCard = screen.getByTitle("solo@example.com").closest(".account-card") as HTMLElement;
    const soloAvatar = soloCard.querySelector(".calendar-account-avatar") as HTMLElement;
    expect(soloAvatar.style.background).toBe("");
  });

  it("shows section-level connect errors above the account list", async () => {
    const onAdd = vi.fn().mockRejectedValue(new Error("sign-in cancelled"));
    render(
      <CalendarAccountsSettings
        authStatus={null}
        accounts={[work]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={onAdd}
        onReconnect={vi.fn()}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Connect Calendar" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("sign-in cancelled");
    const list = screen.getByRole("list");
    expect(Boolean(alert.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
  });

  it("defaults to bundled Calendar sign-in and lets users explicitly choose workspace setup", async () => {
    const onAdd = vi.fn().mockResolvedValue(undefined);
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const oauthClients = makeOauthClients();
    const authStatus = {
      configured: true,
      connected: false,
      gmailConfigured: false,
      calendarConfigured: true,
      bundledCalendar: true,
      envOverride: false,
    };

    const { rerender } = render(
      <CalendarAccountsSettings
        authStatus={authStatus}
        oauthClients={oauthClients}
        accounts={[]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={onAdd}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Connect Calendar" }));
    });
    expect(onAdd).toHaveBeenCalledWith();
    expect(screen.getByRole("button", { name: "Use Workspace Setup…" })).toBeVisible();

    rerender(
      <CalendarAccountsSettings
        authStatus={authStatus}
        oauthClients={{ ...oauthClients, clients: [orgClient] }}
        accounts={[work]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={onAdd}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    onAdd.mockClear();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Connect Calendar" }));
    });
    expect(onAdd).toHaveBeenCalledExactlyOnceWith();
    expect(screen.queryByRole("group", { name: "Choose a Google Sign-In Setup" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Use Workspace Setup…" }));
    expect(screen.getByRole("radio", { name: /Acme Org/ })).toBeChecked();
    expect(screen.queryByRole("radio", { name: /ThreeStrands \(default\)/ })).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getAllByRole("button", { name: "Connect Calendar" })[1]!);
    });
    expect(onAdd).toHaveBeenLastCalledWith(orgClient.clientId);

    openMoreAction(work.email, "Change Google Sign-in Setup…");
    expect(screen.getByRole("radio", { name: /ThreeStrands \(default\)/ })).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: /Acme Org/ }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect Calendar" }));
    });
    expect(onReconnect).toHaveBeenCalledWith(work.email, { oauthClientId: orgClient.clientId });
  });

  it("keeps public @gmail.com and @googlemail.com calendar accounts on ThreeStrands default sign-in", async () => {
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "OpenArc - ThreeStrands",
      projectId: "threestrands-openarc-only",
      createdAt: "2026-12-20T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const oauthClients = makeOauthClients([orgClient]);
    const gmailAccount: CalendarAccount = {
      email: "joelwreed@gmail.com",
      status: "needs_reauth",
      oauthClientId: orgClient.clientId,
      oauthClientName: orgClient.displayName,
      oauthClientMissing: false,
    } as CalendarAccount;
    const googlemailAccount: CalendarAccount = {
      email: "person@googlemail.com",
      status: "needs_reauth",
      oauthClientMissing: false,
    } as CalendarAccount;

    const { rerender } = render(
      <CalendarAccountsSettings
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: true,
          calendarConfigured: true,
          bundledCalendar: true,
          envOverride: false,
        }}
        oauthClients={oauthClients}
        accounts={[gmailAccount, googlemailAccount]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    const gmailCard = screen.getByTitle("joelwreed@gmail.com").closest(".account-card") as HTMLElement;
    fireEvent.click(within(gmailCard).getByRole("button", { name: "More actions for joelwreed@gmail.com" }));
    expect(screen.queryByRole("menuitem", { name: "Change Google Sign-in Setup…" })).not.toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Disconnect…" })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });

    await act(async () => {
      fireEvent.click(within(gmailCard).getByRole("button", { name: "Reconnect" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("joelwreed@gmail.com", { useDefaultClient: true });
    expect(screen.queryByRole("group", { name: "Choose a Google Sign-In Setup" })).not.toBeInTheDocument();

    const googlemailCard = screen.getByTitle("person@googlemail.com").closest(".account-card") as HTMLElement;
    await act(async () => {
      fireEvent.click(within(googlemailCard).getByRole("button", { name: "Reconnect" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("person@googlemail.com", undefined);
    expect(screen.queryByRole("group", { name: "Choose a Google Sign-In Setup" })).not.toBeInTheDocument();

    // When the build lacks a bundled/env default client, public Gmail shows unavailable state instead of org setup.
    rerender(
      <CalendarAccountsSettings
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: true,
          calendarConfigured: true,
          bundledCalendar: false,
          envOverride: false,
        }}
        oauthClients={oauthClients}
        accounts={[{ ...gmailAccount, oauthClientId: null, oauthClientMissing: true }]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    const unavailableCard = screen.getByTitle("joelwreed@gmail.com").closest(".account-card") as HTMLElement;
    expect(within(unavailableCard).getByText("ThreeStrands Calendar sign-in unavailable in this build")).toBeInTheDocument();
    expect(within(unavailableCard).queryByText("Google setup missing")).not.toBeInTheDocument();
    const reconnectBtn = within(unavailableCard).getByRole("button", { name: "Reconnect" });
    expect(reconnectBtn).toBeDisabled();
    expect(reconnectBtn).toHaveAccessibleDescription("ThreeStrands Calendar sign-in unavailable in this build");
    expect(within(unavailableCard).queryByRole("group", { name: "Choose a Google Sign-In Setup" })).not.toBeInTheDocument();
    fireEvent.click(within(unavailableCard).getByRole("button", { name: "More actions for joelwreed@gmail.com" }));
    expect(screen.queryByRole("menuitem", { name: "Change Google Sign-in Setup…" })).not.toBeInTheDocument();
  });

  it("pre-selects ThreeStrands default when reconnecting a Workspace calendar with a missing setup", async () => {
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "OpenArc - ThreeStrands",
      projectId: "threestrands-openarc-only",
      createdAt: "2026-12-20T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const oauthClients = makeOauthClients([orgClient]);
    const workspaceMissing: CalendarAccount = {
      email: "joelreed@openarc.net",
      status: "needs_reauth",
      oauthClientId: "old-org.apps.googleusercontent.com",
      oauthClientMissing: true,
    } as CalendarAccount;

    const { rerender } = render(
      <CalendarAccountsSettings
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: true,
          calendarConfigured: true,
          bundledCalendar: true,
          envOverride: false,
        }}
        oauthClients={oauthClients}
        accounts={[workspaceMissing]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    const card = screen.getByTitle("joelreed@openarc.net").closest(".account-card") as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Reconnect" }));
    expect(within(card).getByRole("radio", { name: /ThreeStrands \(default\)/ })).toBeChecked();
    expect(within(card).getByRole("radio", { name: /OpenArc - ThreeStrands/ })).not.toBeChecked();
    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Reconnect Calendar" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("joelreed@openarc.net", { useDefaultClient: true });

    // Without a bundled client, Workspace accounts can still reconnect via an imported org client.
    onReconnect.mockClear();
    rerender(
      <CalendarAccountsSettings
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: true,
          calendarConfigured: true,
          bundledCalendar: false,
          envOverride: false,
        }}
        oauthClients={oauthClients}
        accounts={[workspaceMissing]}
        calendars={[]}
        calendarsError={null}
        calendarsLoaded
        onAdd={vi.fn()}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );

    const cardNoDefault = screen.getByTitle("joelreed@openarc.net").closest(".account-card") as HTMLElement;
    fireEvent.click(within(cardNoDefault).getByRole("button", { name: "Reconnect" }));
    expect(within(cardNoDefault).getByRole("radio", { name: /OpenArc - ThreeStrands/ })).toBeChecked();
    await act(async () => {
      fireEvent.click(within(cardNoDefault).getByRole("button", { name: "Reconnect Calendar" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("joelreed@openarc.net", { oauthClientId: orgClient.clientId });
  });
});

describe("Microsoft calendar accounts", () => {
  const msOrgClient: MicrosoftOAuthClientSummary = {
    clientId: "org-microsoft-client",
    tenantId: "common",
    displayName: "Contoso Entra",
    createdAt: "2026-10-08T12:00:00Z",
    orgId: null,
    mailAccounts: [],
    calendarAccounts: [],
  };

  function mockMicrosoftClients(clients: MicrosoftOAuthClientSummary[], bundled: boolean) {
    vi.spyOn(mailClient, "listMicrosoftOAuthClients").mockResolvedValue(clients);
    vi.spyOn(mailClient, "googleAuthStatus").mockResolvedValue({
      configured: false,
      connected: false,
      microsoftOAuthConfigured: bundled || clients.length > 0,
      bundledMicrosoft: bundled,
    });
  }

  function renderSettings(props: {
    accounts?: CalendarAccount[];
    calendars?: CalendarOption[];
    authStatus?: Parameters<typeof CalendarAccountsSettings>[0]["authStatus"];
    oauthClients?: ReturnType<typeof makeOauthClients>;
    onAdd?: (oauthClientId?: string, provider?: "google" | "microsoft") => Promise<void>;
    onReconnect?: (email: string, options?: { oauthClientId?: string; useDefaultClient?: boolean }) => Promise<void>;
  } = {}) {
    const onAdd = props.onAdd ?? vi.fn().mockResolvedValue(undefined);
    const onReconnect = props.onReconnect ?? vi.fn().mockResolvedValue(undefined);
    render(
      <CalendarAccountsSettings
        authStatus={props.authStatus ?? {
          configured: true, connected: false, gmailConfigured: false,
          calendarConfigured: true, bundledCalendar: true, envOverride: false,
          microsoftOAuthConfigured: true,
        }}
        oauthClients={props.oauthClients}
        accounts={props.accounts ?? []}
        calendars={props.calendars ?? []}
        calendarsError={null}
        calendarsLoaded
        onAdd={onAdd}
        onReconnect={onReconnect}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReorder={vi.fn()}
        onSetSelection={vi.fn()}
        onSetAvailabilitySelection={vi.fn()}
      />,
    );
    return { onAdd, onReconnect };
  }

  function setupPanel() {
    return document.querySelector(".account-setup-panel") as HTMLElement;
  }

  it("connects a Microsoft calendar with the built-in client", async () => {
    mockMicrosoftClients([], true);
    const { onAdd } = renderSettings();

    fireEvent.click(screen.getByRole("button", { name: "Connect Microsoft Calendar" }));
    expect(await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toBeChecked();

    await act(async () => {
      fireEvent.click(within(setupPanel()).getByRole("button", { name: "Connect Microsoft Calendar" }));
    });
    await waitFor(() => expect(onAdd).toHaveBeenCalledWith(undefined, "microsoft"));
    await waitFor(() => expect(screen.queryByRole("radio", { name: /Built-in Microsoft Sign-In/ })).not.toBeInTheDocument());
  });

  it("connects a Microsoft calendar with a saved organization client", async () => {
    mockMicrosoftClients([msOrgClient], false);
    const onAdd = vi.fn().mockResolvedValue(undefined);
    renderSettings({ onAdd });

    fireEvent.click(screen.getByRole("button", { name: "Connect Microsoft Calendar" }));
    expect(await screen.findByRole("radio", { name: /Contoso Entra/ })).toBeChecked();

    await act(async () => {
      fireEvent.click(within(setupPanel()).getByRole("button", { name: "Connect Microsoft Calendar" }));
    });
    await waitFor(() => expect(onAdd).toHaveBeenCalledWith(msOrgClient.clientId, "microsoft"));
  });

  it("restores focus to the trigger when cancelling Microsoft connect", async () => {
    mockMicrosoftClients([], true);
    renderSettings();
    const trigger = screen.getByRole("button", { name: "Connect Microsoft Calendar" });
    trigger.focus();
    fireEvent.click(trigger);
    expect(await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toBeInTheDocument();

    fireEvent.click(within(setupPanel()).getByRole("button", { name: "Cancel" }));
    expect(trigger).toHaveFocus();
    expect(screen.queryByRole("radio", { name: /Built-in Microsoft Sign-In/ })).not.toBeInTheDocument();
  });

  it("keeps the Microsoft and Google add pickers mutually exclusive", async () => {
    mockMicrosoftClients([], true);
    const oauthClients = makeOauthClients([{
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    }]);
    renderSettings({
      oauthClients,
      authStatus: {
        configured: false, connected: false, gmailConfigured: false,
        calendarConfigured: false, bundledCalendar: false, envOverride: false,
        microsoftOAuthConfigured: true,
      },
    });

    fireEvent.click(screen.getByRole("button", { name: "Connect Calendar" }));
    expect(await screen.findByRole("group", { name: "Choose a Google Sign-In Setup" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Connect Microsoft Calendar" }));
    expect(await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Choose a Google Sign-In Setup" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Connect Calendar" }));
    expect(await screen.findByRole("group", { name: "Choose a Google Sign-In Setup" })).toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: /Built-in Microsoft Sign-In/ })).not.toBeInTheDocument();
  });

  it("shows a connected Microsoft calendar card and names Microsoft on disconnect", async () => {
    const account = {
      email: "user@outlook.com", status: "connected", provider: "microsoft",
      oauthClientId: msOrgClient.clientId, oauthClientName: "Contoso Entra", oauthClientMissing: false,
    } as CalendarAccount;
    renderSettings({
      accounts: [account],
      calendars: [{ id: "ms-cal-user@outlook.com", accountId: account.email, name: "Calendar", primary: true, selected: true, writable: true }],
    });

    const card = screen.getByTitle(account.email).closest(".account-card") as HTMLElement;
    const subtitle = card.querySelector(".account-card-email") as HTMLElement;
    expect(subtitle).toHaveTextContent("Microsoft Calendar");
    expect(subtitle).toHaveTextContent("Uses Contoso Entra");
    expect(subtitle).toHaveTextContent("1 of 1 calendar shown");
    expect(within(card).getByRole("checkbox", { name: "Calendar (Primary)" })).toBeChecked();

    openMoreAction(account.email, "Disconnect…");
    const confirmation = within(card).getByRole("group", { name: "Disconnect calendar account confirmation" });
    expect(confirmation).toHaveTextContent("Nothing is deleted from Microsoft Calendar.");
  });

  it("reconnects a Microsoft calendar directly when its client is present", async () => {
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const account = {
      email: "user@outlook.com", status: "needs_reauth", provider: "microsoft",
      oauthClientId: msOrgClient.clientId, oauthClientName: "Contoso Entra", oauthClientMissing: false,
    } as CalendarAccount;
    renderSettings({ accounts: [account], onReconnect });
    const card = screen.getByTitle(account.email).closest(".account-card") as HTMLElement;

    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Reconnect" }));
    });
    expect(onReconnect).toHaveBeenCalledWith(account.email);
  });

  it("opens the Entra picker for a missing Microsoft client and restores reconnect focus on cancel", async () => {
    mockMicrosoftClients([msOrgClient], true);
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const account = {
      email: "user@contoso.com", status: "needs_reauth", provider: "microsoft",
      oauthClientId: "gone-client", oauthClientMissing: true,
    } as CalendarAccount;
    renderSettings({ accounts: [account], onReconnect });
    const card = screen.getByTitle(account.email).closest(".account-card") as HTMLElement;
    expect(card.querySelector(".account-card-email")).toHaveTextContent("Microsoft Entra setup missing");

    fireEvent.click(within(card).getByRole("button", { name: "Reconnect" }));
    expect(await within(card).findByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toBeChecked();
    expect(within(card).queryByRole("button", { name: "Reconnect" })).not.toBeInTheDocument();

    fireEvent.click(within(card).getByRole("button", { name: "Cancel" }));
    expect(within(card).getByRole("button", { name: "Reconnect" })).toHaveFocus();

    fireEvent.click(within(card).getByRole("button", { name: "Reconnect" }));
    await within(card).findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Reconnect Calendar" }));
    });
    await waitFor(() => expect(onReconnect).toHaveBeenCalledWith(account.email, { useDefaultClient: true }));
  });

  it("switches a Microsoft calendar between its organization client and the built-in default", async () => {
    mockMicrosoftClients([msOrgClient], true);
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const account = {
      email: "user@outlook.com", status: "connected", provider: "microsoft",
      oauthClientId: msOrgClient.clientId, oauthClientName: "Contoso Entra", oauthClientMissing: false,
    } as CalendarAccount;
    renderSettings({ accounts: [account], onReconnect });
    const card = screen.getByTitle(account.email).closest(".account-card") as HTMLElement;

    openMoreAction(account.email, "Change Microsoft Entra Client…");
    expect(await within(card).findByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
    fireEvent.click(within(card).getByRole("radio", { name: /Built-in Microsoft Sign-In/ }));
    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Reconnect Calendar" }));
    });
    await waitFor(() => expect(onReconnect).toHaveBeenCalledWith(account.email, { useDefaultClient: true }));

    openMoreAction(account.email, "Change Microsoft Entra Client…");
    expect(await within(card).findByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Reconnect Calendar" }));
    });
    await waitFor(() => expect(onReconnect).toHaveBeenCalledWith(account.email, { oauthClientId: msOrgClient.clientId }));
  });

  it("does not restrict a @gmail.com Microsoft account to the default sign-in", async () => {
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const account = {
      email: "user@gmail.com", status: "needs_reauth", provider: "microsoft",
      oauthClientId: msOrgClient.clientId, oauthClientName: "Contoso Entra", oauthClientMissing: false,
    } as CalendarAccount;
    renderSettings({
      accounts: [account],
      onReconnect,
      oauthClients: makeOauthClients([{
        clientId: "org.apps.googleusercontent.com",
        displayName: "Acme Org",
        projectId: "acme-cal",
        createdAt: "2026-11-29T00:00:00Z",
        secretAvailable: true,
        mailAccounts: [],
        calendarAccounts: [],
      }]),
    });
    const card = screen.getByTitle(account.email).closest(".account-card") as HTMLElement;

    fireEvent.click(within(card).getByRole("button", { name: `More actions for ${account.email}` }));
    expect(screen.getByRole("menuitem", { name: "Change Microsoft Entra Client…" })).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: "Change Google Sign-in Setup…" })).not.toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });

    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Reconnect" }));
    });
    expect(onReconnect).toHaveBeenCalledWith(account.email);
    expect(onReconnect).not.toHaveBeenCalledWith(account.email, { useDefaultClient: true });
  });

  it("shows the calendar setup notice when neither Google nor Microsoft is configured and no clients are imported", () => {
    renderSettings({
      accounts: [],
      authStatus: {
        configured: true, connected: false, gmailConfigured: false,
        calendarConfigured: false, bundledCalendar: false, envOverride: false,
        microsoftOAuthConfigured: false,
      },
    });
    expect(screen.getByText("Calendar setup is needed")).toBeInTheDocument();
  });

  it("hides the Google setup notice when Microsoft sign-in is configured", () => {
    renderSettings({
      accounts: [],
      authStatus: {
        configured: true, connected: false, gmailConfigured: false,
        calendarConfigured: false, bundledCalendar: false, envOverride: false,
        microsoftOAuthConfigured: true,
      },
    });
    expect(screen.getByRole("heading", { name: "Connected Calendars" })).toBeInTheDocument();
    expect(screen.queryByText("Calendar setup is needed")).not.toBeInTheDocument();
    expect(screen.getByText(/Connect Google Calendar or Microsoft Calendar/)).toBeInTheDocument();
  });
});

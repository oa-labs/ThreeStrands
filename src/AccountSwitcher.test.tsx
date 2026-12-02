import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AccountSwitcher } from "./AccountSwitcher";
import { mailClient } from "./data/client";

describe("AccountSwitcher", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("shows unread inbox totals on each account and the combined account icon", async () => {
    const primary = {
      email: "demo@example.com",
      displayName: null,
      color: "#4285F4",
      status: "connected" as const,
      provider: "gmail" as const,
      labelModel: "gmailLabels" as const,
      sortOrder: 0,
      connectedAt: "2026-03-04T00:00:00Z",
      lastSyncedAt: null,
      onThisDevice: true,
    };
    render(
      <AccountSwitcher
        accounts={[
          primary,
          {
        ...primary,
        email: "work@example.com",
        displayName: "Work",
        color: "#34A853",
        status: "needs_reauth" as const,
        sortOrder: 1,
          },
        ]}
        inboxCounts={{ [primary.email]: { total: 8, unread: 3 }, "work@example.com": { total: 120, unread: 120 } }}
        activeAccountId={null}
        onSwitch={() => {}}
        onShowAll={() => {}}
        onReselect={() => {}}
        onReorder={() => {}}
      />,
    );

    expect(screen.getByRole("radio", { name: "All accounts, 123 unread" })).toHaveTextContent("99+");
    expect(screen.getByRole("radio", { name: `${primary.email}, 3 unread` })).toHaveTextContent("3");
    expect(screen.getByRole("tooltip", { name: "work@example.com · Needs reconnect in Mail Accounts" })).toBeInTheDocument();
    const disconnectedAccount = screen.getByRole("radio", { name: "Work, 120 unread, Needs reconnect" });
    expect(disconnectedAccount).toHaveTextContent("99+");
    expect(disconnectedAccount.querySelector(".account-reconnect-badge")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: `${primary.email}, 3 unread` }).querySelector(".account-reconnect-badge")).not.toBeInTheDocument();
  });

  it("shows total Inbox counts, with gray for all-read and accent for unread", async () => {
    const [account] = await mailClient.listAccounts();
    const accounts = [
      { ...account!, email: "work@example.com", nickname: "Work" },
      { ...account!, email: "personal@example.com", nickname: "Personal" },
      { ...account!, email: "empty@example.com", nickname: "Empty" },
    ];
    const inboxCounts = {
      "work@example.com": { total: 8, unread: 0 },
      "personal@example.com": { total: 3, unread: 1 },
    };
    const props = { accounts, inboxCounts, activeAccountId: null, onSwitch: vi.fn(), onShowAll: vi.fn(), onReselect: vi.fn(), onReorder: vi.fn() };
    const { rerender } = render(<AccountSwitcher {...props} />);
    const badge = (name: string) => screen.getByRole("radio", { name }).querySelector(".account-inbox-badge");

    expect(badge("Work")).toBeNull();
    expect(badge("Personal, 1 unread")).toHaveAttribute("data-unread", "true");
    rerender(<AccountSwitcher {...props} showTotalInboxCount />);
    const work = badge("Work, 8 Inbox conversations, 0 unread");
    expect(work).toHaveTextContent("8");
    expect(work).toHaveAttribute("data-unread", "false");
    expect(badge("Personal, 3 Inbox conversations, 1 unread")).toHaveAttribute("data-unread", "true");
    expect(badge("All accounts, 11 Inbox conversations, 1 unread")).toHaveTextContent("11");
    expect(badge("Empty")).toBeNull();

    rerender(<AccountSwitcher {...props} inboxCounts={{ ...inboxCounts, "personal@example.com": { total: 3, unread: 0 } }} showTotalInboxCount />);
    const all = badge("All accounts, 11 Inbox conversations, 0 unread");
    expect(all).toHaveTextContent("11");
    expect(all).toHaveAttribute("data-unread", "false");
  });

  it("shows a lone account as checked, with its email tooltip and no All accounts option", async () => {
    const [account] = await mailClient.listAccounts();
    render(
      <AccountSwitcher
        accounts={[account!]}
        inboxCounts={{}}
        activeAccountId={null}
        onSwitch={() => {}}
        onShowAll={() => {}}
        onReselect={() => {}}
        onReorder={() => {}}
      />,
    );

    expect(screen.getByRole("radio", { name: account!.email })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("tooltip", { name: account!.email, hidden: true })).toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: /^All accounts/i })).not.toBeInTheDocument();
  });

  it("uses the logo for an explicitly linked account and falls back to the nickname initial", async () => {
    const [account] = await mailClient.listAccounts();
    const accounts = [
      { ...account!, email: "team@example.com", nickname: "Team", provider: "imap" as const },
      { ...account!, email: "personal@example.com", nickname: "Personal" },
    ];
    const logo = "data:image/png;base64,dGVzdA==";
    render(<AccountSwitcher accounts={accounts} accountLogos={new Map([[accounts[0]!.email, logo]])}
      inboxCounts={{ "team@example.com": { total: 8, unread: 3 } }} activeAccountId="team@example.com"
      onSwitch={vi.fn()} onShowAll={vi.fn()} onReselect={vi.fn()} onReorder={vi.fn()} />);

    const team = screen.getByRole("radio", { name: "Team, 3 unread" });
    const image = team.querySelector("img")!;
    expect(image).toHaveAttribute("src", logo);
    expect(team).toHaveTextContent("3");
    expect(screen.getByRole("radio", { name: "Personal" })).toHaveTextContent("P");

    fireEvent.error(image);
    expect(team).toHaveTextContent("T3");
    expect(team.querySelector("img")).not.toBeInTheDocument();
  });

  it("keeps All accounts selectable for saved views with only one connected account", async () => {
    const [account] = await mailClient.listAccounts();
    const onShowAll = vi.fn();
    const props = { accounts: [account!], inboxCounts: {}, onSwitch: vi.fn(), onShowAll, onReselect: vi.fn(), onReorder: vi.fn(), showAllAccounts: true };
    const { rerender } = render(<AccountSwitcher {...props} activeAccountId={account!.email} />);
    const all = screen.getByRole("radio", { name: /^All accounts/i });
    expect(all).toHaveAttribute("aria-checked", "false");
    fireEvent.click(all);
    expect(onShowAll).toHaveBeenCalledOnce();
    rerender(<AccountSwitcher {...props} activeAccountId={null} />);
    expect(all).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: account!.email })).toHaveAttribute("aria-checked", "false");
  });

  it("uses nickname initials and email tooltips for accounts with the same sender name", async () => {
    const [account] = await mailClient.listAccounts();
    const onSwitch = vi.fn();
    const accounts = [
      { ...account!, email: "work@example.com", displayName: "Sam Rivera", nickname: "Work" },
      { ...account!, email: "sam.personal@example.net", displayName: "Sam Rivera", nickname: "Personal", status: "needs_reauth" as const },
    ];
    const { rerender } = render(<AccountSwitcher accounts={accounts} inboxCounts={{ "work@example.com": { total: 10, unread: 10 } }}
      activeAccountId="work@example.com" onSwitch={onSwitch} onShowAll={vi.fn()} onReselect={vi.fn()} onReorder={vi.fn()} />);
    const work = screen.getByRole("radio", { name: "Work, 10 unread" });
    expect(work).toHaveTextContent("W10");
    expect(work).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "Personal, Needs reconnect" })).toHaveTextContent("P");
    expect(screen.getByRole("tooltip", { name: "Work (work@example.com)", hidden: true })).toBeInTheDocument();
    expect(screen.getByRole("tooltip", { name: "Personal (sam.personal@example.net) · Needs reconnect in Mail Accounts", hidden: true })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("radio", { name: "Personal, Needs reconnect" }));
    expect(onSwitch).toHaveBeenCalledWith("sam.personal@example.net");
    rerender(<AccountSwitcher accounts={[{ ...accounts[0]!, nickname: null }]} inboxCounts={{}}
      activeAccountId={null} onSwitch={onSwitch} onShowAll={vi.fn()} onReselect={vi.fn()} onReorder={vi.fn()} />);
    expect(screen.getByRole("radio", { name: "Sam Rivera" })).toHaveTextContent("S");
  });

  describe("clicking the selected account", () => {
    const accounts = async () => {
      const [account] = await mailClient.listAccounts();
      return [
        { ...account!, email: "work@example.com", displayName: "Sam", nickname: "Work" },
        { ...account!, email: "sam.personal@example.net", displayName: "Sam", nickname: "Personal", sortOrder: 1 },
      ];
    };
    const handlers = () => ({ onSwitch: vi.fn(), onShowAll: vi.fn(), onReselect: vi.fn(), onReorder: vi.fn() });

    it("reselects instead of switching, and switches without reselecting for another account", async () => {
      const h = handlers();
      render(<AccountSwitcher accounts={await accounts()} inboxCounts={{}} activeAccountId="work@example.com" {...h} />);
      fireEvent.click(screen.getByRole("radio", { name: "Work" }));
      expect(h.onReselect).toHaveBeenCalledOnce();
      expect(h.onSwitch).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole("radio", { name: "Personal" }));
      expect(h.onSwitch).toHaveBeenCalledWith("sam.personal@example.net");
      expect(h.onReselect).toHaveBeenCalledOnce();
    });

    it("treats All accounts the same way", async () => {
      const h = handlers();
      const { rerender } = render(<AccountSwitcher accounts={await accounts()} inboxCounts={{}} activeAccountId={null} {...h} />);
      fireEvent.click(screen.getByRole("radio", { name: /^All accounts/i }));
      expect(h.onReselect).toHaveBeenCalledOnce();
      expect(h.onShowAll).not.toHaveBeenCalled();
      rerender(<AccountSwitcher accounts={await accounts()} inboxCounts={{}} activeAccountId="work@example.com" {...h} />);
      fireEvent.click(screen.getByRole("radio", { name: /^All accounts/i }));
      expect(h.onShowAll).toHaveBeenCalledOnce();
      expect(h.onReselect).toHaveBeenCalledOnce();
    });

    it("reselects the implicitly selected only account", async () => {
      const h = handlers();
      render(<AccountSwitcher accounts={[(await accounts())[0]!]} inboxCounts={{}} activeAccountId={null} {...h} />);
      fireEvent.click(screen.getByRole("radio", { name: "Work" }));
      expect(h.onReselect).toHaveBeenCalledOnce();
      expect(h.onSwitch).not.toHaveBeenCalled();
    });

    it("describes the click-again hint only on the selected account outside Mail", async () => {
      const h = handlers();
      const props = { accounts: await accounts(), inboxCounts: {}, activeAccountId: "work@example.com", ...h };
      const { rerender } = render(<AccountSwitcher {...props} mailInView={false} />);
      expect(screen.getByRole("radio", { name: "Work" })).toHaveAccessibleDescription();
      expect(screen.getByRole("radio", { name: "Personal" })).not.toHaveAccessibleDescription();
      expect(screen.getByRole("radio", { name: /^All accounts/i })).not.toHaveAccessibleDescription();
      rerender(<AccountSwitcher {...props} mailInView />);
      expect(screen.getByRole("radio", { name: "Work" })).not.toHaveAccessibleDescription();
      rerender(<AccountSwitcher {...props} activeAccountId={null} mailInView={false} />);
      expect(screen.getByRole("radio", { name: /^All accounts/i })).toHaveAccessibleDescription();
    });

    it("pops the newly selected avatar only after the selection changes", async () => {
      const h = handlers();
      const props = { accounts: await accounts(), inboxCounts: {}, ...h };
      const { rerender } = render(<AccountSwitcher {...props} activeAccountId="work@example.com" />);
      expect(screen.getByRole("radio", { name: "Work" })).not.toHaveClass("just-selected");
      rerender(<AccountSwitcher {...props} activeAccountId="sam.personal@example.net" />);
      expect(screen.getByRole("radio", { name: "Personal" })).toHaveClass("just-selected");
      expect(screen.getByRole("radio", { name: "Work" })).not.toHaveClass("just-selected");
    });
  });
});

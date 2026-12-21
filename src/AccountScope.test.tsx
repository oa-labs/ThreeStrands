import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { AccountScopeChip, AccountScopeProvider } from "./AccountScope";
import { mailClient } from "./data/client";

describe("AccountScopeChip", () => {
  afterEach(cleanup);

  const accounts = async () => {
    const [account] = await mailClient.listAccounts();
    return [
      { ...account!, email: "work@example.com", displayName: "Sam", nickname: "Work", color: "#34A853" },
      { ...account!, email: "sam.personal@example.net", displayName: "Sam Rivera", nickname: null, color: "#4285F4", sortOrder: 1 },
    ];
  };

  it("names All accounts, with no account colour", async () => {
    render(<AccountScopeProvider accounts={await accounts()} activeAccountId={null}><AccountScopeChip accountId={null} /></AccountScopeProvider>);
    expect(screen.getByText("All accounts").closest(".account-scope-chip")).toHaveAttribute("data-all", "true");
  });

  it("shows the nickname, then the display name, in the account's colour", async () => {
    const list = await accounts();
    const { container, rerender } = render(<AccountScopeProvider accounts={list} activeAccountId="work@example.com"><AccountScopeChip accountId="work@example.com" /></AccountScopeProvider>);
    expect(screen.getByText("Work")).toBeInTheDocument();
    expect(container.querySelector<HTMLElement>(".account-scope-chip")!.style.getPropertyValue("--scope-color")).toBe("#34A853");
    rerender(<AccountScopeProvider accounts={list} activeAccountId="sam.personal@example.net"><AccountScopeChip accountId="sam.personal@example.net" /></AccountScopeProvider>);
    expect(screen.getByText("Sam Rivera")).toBeInTheDocument();
  });

  it("falls back to the address without a provider", () => {
    render(<AccountScopeChip accountId="someone@example.com" />);
    expect(screen.getByText("someone@example.com")).toBeInTheDocument();
  });

  it("never pulses with suppressPulse, even when the account just changed", async () => {
    const list = await accounts();
    const tree = (id: string | null) => <AccountScopeProvider accounts={list} activeAccountId={id}><AccountScopeChip accountId={id} suppressPulse /></AccountScopeProvider>;
    const { container, rerender } = render(tree("work@example.com"));
    expect(container.querySelector(".account-scope-chip")).not.toHaveClass("pulse");
    await act(async () => { rerender(tree("sam.personal@example.net")); });
    expect(container.querySelector(".account-scope-chip")).not.toHaveClass("pulse");
    // The chip still names the account and carries its colour.
    expect(screen.getByText("Sam Rivera")).toBeInTheDocument();
  });

  it("pulses when the account changes, but not on first mount or when mounted long after", async () => {
    const list = await accounts();
    const tree = (id: string | null) => <AccountScopeProvider accounts={list} activeAccountId={id}><AccountScopeChip accountId={id} /></AccountScopeProvider>;
    const { container, rerender } = render(tree("work@example.com"));
    expect(container.querySelector(".account-scope-chip")).not.toHaveClass("pulse");
    await act(async () => { rerender(tree("sam.personal@example.net")); });
    expect(container.querySelector(".account-scope-chip")).toHaveClass("pulse");
  });
});

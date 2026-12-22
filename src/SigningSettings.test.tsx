import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SIGNING_ENCRYPTED_REPLY_NOTE, SigningSettingsList } from "./SigningSettings";
import { mailClient } from "./data/client";
import type { SigningCandidate } from "./domain";

const account = "me@example.com";

function candidate(overrides: Partial<SigningCandidate> = {}): SigningCandidate {
  return {
    fingerprint: "aa".repeat(32),
    subject: "CN=Alice Example",
    issuer: "CN=Example Signing CA",
    notBefore: "2026-01-01T00:00:00.000Z",
    notAfter: "2027-06-05T00:00:00.000Z",
    keyKind: "rsa",
    ...overrides,
  };
}

function mockSigning(candidates: SigningCandidate[], signByDefault = false, certificateFingerprint: string | null = null) {
  vi.spyOn(mailClient, "signingIdentities").mockResolvedValue({ storeAvailable: true, candidates });
  // Stateful so the refetch after a save (on the preferences-changed
  // event) sees the value the save stored, like the real backend.
  let stored = { accountId: account, address: account, signByDefault, certificateFingerprint };
  vi.spyOn(mailClient, "getSigningPreferences").mockImplementation(async () => stored);
  return vi.spyOn(mailClient, "setSigningPreferences").mockImplementation(async (_account, _address, nextSignByDefault, nextFingerprint) => {
    stored = { accountId: account, address: account, signByDefault: nextSignByDefault, certificateFingerprint: nextFingerprint };
    return stored;
  });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("SigningSettingsList", () => {
  it("shows the found certificate's subject, issuer, and expiry with the encrypted-reply note", async () => {
    mockSigning([candidate()]);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    expect(await screen.findByText("CN=Alice Example")).toBeVisible();
    const expiry = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" })
      .format(new Date("2027-06-05T00:00:00.000Z"));
    expect(screen.getByText(`Issued by CN=Example Signing CA · Expires ${expiry}`)).toBeVisible();
    expect(screen.getByText(SIGNING_ENCRYPTED_REPLY_NOTE)).toBeVisible();
    expect(screen.getByText(SIGNING_ENCRYPTED_REPLY_NOTE)).toHaveTextContent(/can't open yet/);
    expect(screen.queryByRole("combobox", { name: /Signing Certificate/ })).not.toBeInTheDocument();
  });

  it("shows the plain no-certificate state when the store has none for the address", async () => {
    mockSigning([]);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    expect(await screen.findByText("No signing certificate for this address.")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: /Signing Certificate/ })).not.toBeInTheDocument();
  });

  it("saves the sign-by-default toggle through setSigningPreferences", async () => {
    const set = mockSigning([candidate()]);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const toggle = await screen.findByRole("checkbox", { name: `Sign by Default for ${account}` });
    expect(toggle).not.toBeChecked();
    await act(async () => { fireEvent.click(toggle); });
    await waitFor(() => expect(set).toHaveBeenCalledWith(account, account, true, null));
    await waitFor(() => expect(toggle).toBeChecked());
  });

  it("offers a certificate picker only when several candidates match and pins the choice", async () => {
    const first = candidate();
    const second = candidate({
      fingerprint: "bb".repeat(32),
      subject: "CN=Alice Example (renewed)",
      notAfter: "2028-01-05T00:00:00.000Z",
    });
    const set = mockSigning([first, second]);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const picker = await screen.findByRole("combobox", { name: `Signing Certificate for ${account}` });
    expect(picker).toHaveValue("");
    await act(async () => { fireEvent.change(picker, { target: { value: first.fingerprint } }); });
    await waitFor(() => expect(set).toHaveBeenCalledWith(account, account, false, first.fingerprint));
    await waitFor(() => expect(picker).toHaveValue(first.fingerprint));
  });

  it("shows the pinned certificate from the saved preference", async () => {
    const first = candidate();
    const second = candidate({ fingerprint: "bb".repeat(32), subject: "CN=Other" });
    mockSigning([first, second], true, first.fingerprint);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    expect(await screen.findByText("CN=Alice Example")).toBeVisible();
    expect(screen.getByRole("checkbox", { name: `Sign by Default for ${account}` })).toBeChecked();
    expect(screen.getByRole("combobox", { name: `Signing Certificate for ${account}` })).toHaveValue(first.fingerprint);
  });
});

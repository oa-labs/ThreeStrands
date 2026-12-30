import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SIGNING_ENCRYPTED_REPLY_NOTE, SigningSettingsList } from "./SigningSettings";
import { mailClient } from "./data/client";
import type { SigningCandidate, SigningPreference } from "./domain";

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

function mockSigning(candidates: SigningCandidate[], signByDefault = false, certificateFingerprint: string | null = null, managesIdentities = false) {
  vi.spyOn(mailClient, "signingIdentities").mockResolvedValue({ storeAvailable: true, managesIdentities, candidates });
  // Stateful so the refetch after a save (on the preferences-changed
  // event) sees the value the save stored, like the real backend.
  let stored = { accountId: account, address: account, signByDefault, certificateFingerprint };
  vi.spyOn(mailClient, "getSigningPreferences").mockImplementation(async () => stored);
  return vi.spyOn(mailClient, "setSigningPreferences").mockImplementation(async (_account, _address, nextSignByDefault, nextFingerprint) => {
    stored = { accountId: account, address: account, signByDefault: nextSignByDefault, certificateFingerprint: nextFingerprint };
    return stored;
  });
}

/**
 * A managed (Linux-style) store whose candidates tests can change,
 * like a real import or removal would, plus spies for the three
 * identity-management calls.
 */
function mockManagedStore(initial: SigningCandidate[]) {
  let current = initial;
  vi.spyOn(mailClient, "signingIdentities").mockImplementation(async () => ({
    storeAvailable: true,
    managesIdentities: true,
    candidates: current,
  }));
  let stored: SigningPreference = { accountId: account, address: account, signByDefault: false, certificateFingerprint: null };
  vi.spyOn(mailClient, "getSigningPreferences").mockImplementation(async () => stored);
  vi.spyOn(mailClient, "setSigningPreferences").mockImplementation(async (_account, _address, signByDefault, certificateFingerprint) => {
    stored = { accountId: account, address: account, signByDefault, certificateFingerprint };
    return stored;
  });
  return {
    setCandidates(next: SigningCandidate[]) {
      current = next;
    },
    choose: vi.spyOn(mailClient, "chooseSigningIdentityFile"),
    importIdentity: vi.spyOn(mailClient, "importSigningIdentity"),
    remove: vi.spyOn(mailClient, "removeSigningIdentity"),
  };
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

  it.each(["possibleBridge", "protonBridge"] as const)("warns for %s and blocks only confirmed Bridge", async (signingRoute) => {
    const save = mockSigning([candidate()]);
    vi.mocked(mailClient.getSigningPreferences).mockResolvedValue({
      accountId: account, address: account, signByDefault: true, certificateFingerprint: null, signingRoute,
    });
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const toggle = await screen.findByRole("checkbox", { name: /Sign by Default/ });
    expect(toggle).toBeChecked();
    expect(toggle).toHaveAccessibleDescription(/Proton Mail Bridge/);
    expect(toggle).toHaveProperty("disabled", signingRoute === "protonBridge");
    expect(save).not.toHaveBeenCalled();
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

  it("offers no import or remove on a store that does not manage identities", async () => {
    mockSigning([candidate()]);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    expect(await screen.findByText("CN=Alice Example")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Import Certificate…" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove Certificate" })).not.toBeInTheDocument();
  });

  it("imports a certificate file, refreshes every row, and shows the addresses it signs for", async () => {
    const alias = "alias@example.com";
    const store = mockManagedStore([]);
    store.choose.mockResolvedValue({ token: "token-1", fileName: "alice.p12" });
    store.importIdentity.mockImplementation(async () => {
      store.setCandidates([candidate()]);
      return { ...candidate(), addresses: [account, alias] };
    });
    render(<SigningSettingsList account={account} addresses={[account, alias]} />);
    const importButtons = await screen.findAllByRole("button", { name: "Import Certificate…" });
    expect(importButtons).toHaveLength(2);
    expect(screen.queryByRole("button", { name: "Remove Certificate" })).not.toBeInTheDocument();

    const firstImport = importButtons[0];
    expect(firstImport).toBeDefined();
    if (!firstImport) throw new Error("expected import button");
    await act(async () => { fireEvent.click(firstImport); });
    expect(await screen.findByRole("dialog", { name: "Import Signing Certificate" })).toBeVisible();
    expect(screen.getByText(/alice\.p12/)).toBeVisible();
    const password = screen.getByLabelText("Password");
    expect(password).toHaveAttribute("type", "password");
    expect(password).toHaveAttribute("autocomplete", "off");
    await act(async () => { fireEvent.change(password, { target: { value: "s3cret" } }); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Import" })); });

    await waitFor(() => expect(store.importIdentity).toHaveBeenCalledWith("token-1", "s3cret"));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Import Signing Certificate" })).not.toBeInTheDocument());
    // The changed event refreshed the alias row too, though the
    // import started from the first row.
    expect(await screen.findAllByText("CN=Alice Example")).toHaveLength(2);
    const status = await screen.findByText(/Imported a certificate for/);
    expect(status).toHaveTextContent(account);
    expect(status).toHaveTextContent(alias);
  });

  it("keeps the import dialog open with its error on a wrong password so the user can retry", async () => {
    const store = mockManagedStore([]);
    store.choose.mockResolvedValue({ token: "token-1", fileName: "alice.p12" });
    let attempts = 0;
    store.importIdentity.mockImplementation(async (_token, password) => {
      attempts += 1;
      if (password === "wrong") throw new Error("The password is wrong, or the file is damaged.");
      store.setCandidates([candidate()]);
      return { ...candidate(), addresses: [account] };
    });
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const importButton = await screen.findByRole("button", { name: "Import Certificate…" });
    await act(async () => { fireEvent.click(importButton); });
    const password = await screen.findByLabelText("Password");

    await act(async () => { fireEvent.change(password, { target: { value: "wrong" } }); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Import" })); });

    expect(await screen.findByText("The password is wrong, or the file is damaged.")).toBeVisible();
    expect(screen.getByRole("dialog", { name: "Import Signing Certificate" })).toBeVisible();
    // The entered password stays put for correction, and the retry
    // reuses the same held pick.
    expect(password).toHaveValue("wrong");

    await act(async () => { fireEvent.change(password, { target: { value: "right" } }); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Import" })); });

    await waitFor(() => expect(attempts).toBe(2));
    expect(store.importIdentity).toHaveBeenLastCalledWith("token-1", "right");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Import Signing Certificate" })).not.toBeInTheDocument());
    expect(await screen.findByText("CN=Alice Example")).toBeVisible();
  });

  it("does nothing when the file pick is cancelled", async () => {
    const store = mockManagedStore([]);
    store.choose.mockResolvedValue(null);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const importButton = await screen.findByRole("button", { name: "Import Certificate…" });
    await act(async () => { fireEvent.click(importButton); });
    await waitFor(() => expect(store.choose).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog", { name: "Import Signing Certificate" })).not.toBeInTheDocument();
    expect(store.importIdentity).not.toHaveBeenCalled();
  });

  it("clears the password when the import dialog is cancelled", async () => {
    const store = mockManagedStore([]);
    store.choose.mockResolvedValue({ token: "token-1", fileName: "alice.p12" });
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const openDialog = async () => {
      const importButton = await screen.findByRole("button", { name: "Import Certificate…" });
      await act(async () => { fireEvent.click(importButton); });
      return screen.findByLabelText("Password");
    };

    const password = await openDialog();
    await act(async () => { fireEvent.change(password, { target: { value: "draft-secret" } }); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Cancel" })); });
    expect(screen.queryByRole("dialog", { name: "Import Signing Certificate" })).not.toBeInTheDocument();
    expect(store.importIdentity).not.toHaveBeenCalled();

    expect(await openDialog()).toHaveValue("");
  });

  it("removes the shown certificate only after confirming", async () => {
    const store = mockManagedStore([candidate()]);
    store.remove.mockImplementation(async () => {
      store.setCandidates([]);
    });
    render(<SigningSettingsList account={account} addresses={[account]} />);
    expect(await screen.findByText("CN=Alice Example")).toBeVisible();

    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Remove Certificate" })); });
    expect(await screen.findByText("Remove this certificate from ThreeStrands? Mail you sign later needs it imported again.")).toBeVisible();
    expect(store.remove).not.toHaveBeenCalled();

    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Remove Certificate" })); });
    await waitFor(() => expect(store.remove).toHaveBeenCalledWith(candidate().fingerprint));
    expect(await screen.findByText("No signing certificate for this address.")).toBeVisible();
  });

  it("keeps the certificate when removal is cancelled", async () => {
    const store = mockManagedStore([candidate()]);
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const removeButton = await screen.findByRole("button", { name: "Remove Certificate" });
    await act(async () => { fireEvent.click(removeButton); });
    const cancelButton = await screen.findByRole("button", { name: "Cancel" });
    await act(async () => { fireEvent.click(cancelButton); });
    expect(screen.queryByText(/Remove this certificate from ThreeStrands/)).not.toBeInTheDocument();
    expect(store.remove).not.toHaveBeenCalled();
    expect(screen.getByText("CN=Alice Example")).toBeVisible();
  });

  it("shows a removal failure in the confirmation and keeps the certificate", async () => {
    const store = mockManagedStore([candidate()]);
    store.remove.mockRejectedValue(new Error("The secret store is unavailable."));
    render(<SigningSettingsList account={account} addresses={[account]} />);
    const removeButton = await screen.findByRole("button", { name: "Remove Certificate" });
    await act(async () => { fireEvent.click(removeButton); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Remove Certificate" })); });
    expect(await screen.findByText("The secret store is unavailable.")).toBeVisible();
    expect(screen.getByText("CN=Alice Example")).toBeVisible();
    expect(screen.getByText(/Remove this certificate from ThreeStrands/)).toBeVisible();
  });
});

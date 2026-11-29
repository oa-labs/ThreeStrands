import { saveWritingProfiles } from "./writingProfiles";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { createRef } from "react";
import DOMPurify from "dompurify";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer, type ComposerHandle } from "./Composer";
import type { Draft, OutboxItem } from "./correspondence";
import { mailClient } from "./data/client";
import type { Account, Snippet } from "./domain";
import { draftSignatureSnapshot, sanitizeSignatureHtml, signatureBody, type SignatureState } from "./signatures";
import {
  clearAiApiKey,
  DEFAULT_AI_FEATURES,
  saveAiFeatures,
  saveAiProvider,
  setAiApiKey,
} from "./aiSettings";
import { readStylesheet } from "./test/readStylesheet";

const draft: Draft = {
  id: "draft-1",
  revision: 0,
  account: "first@example.com",
  mode: "new",
  sourceId: null,
  threadId: null,
  replyId: null,
  references: [],
  to: "",
  cc: "",
  bcc: "",
  subject: "",
  body: "",
  attachments: [],
  updatedAt: 0,
};

const accounts: Account[] = ["first@example.com", "second@example.com"].map((email, sortOrder) => ({
  email,
  displayName: null,
  color: "#4285F4",
  status: "connected",
  provider: "gmail",
  labelModel: "gmailLabels",
  sortOrder,
  connectedAt: "2026-01-01T00:00:00Z",
  lastSyncedAt: null,
  onThisDevice: true,
}));

const snippetProps = {
  snippets: [] as Snippet[],
  onCreateSnippet: vi.fn(),
  onUpdateSnippet: vi.fn(),
  onDeleteSnippet: vi.fn(),
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

describe("Composer signatures", () => {
  const full = { id: "full", name: "Full", html: "<p>Alex Example</p>", text: "Alex Example" };
  const short = { id: "short", name: "Short", html: "<p>Alex</p>", text: "Alex" };
  const signatures: SignatureState = { signatures: [full, short], defaults: [], refresh: vi.fn(), save: vi.fn(), remove: vi.fn(), saveDefaults: vi.fn(), inheritDefaults: vi.fn() };
  beforeEach(() => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });
  it.each(["new", "reply", "replyAll", "forward"] as const)("keeps signature management below the editor without changing the %s draft", async (mode) => {
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, mode, body: "Keep this message", signature: draftSignatureSnapshot(full, true) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const picker = screen.getByRole("combobox", { name: "Signature" });
    const body = screen.getByRole("textbox", { name: "Message Body" });
    expect(body.compareDocumentPosition(picker) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Manage Signatures/i })).not.toBeInTheDocument();
    fireEvent.change(picker, { target: { value: "__manage_signatures__" } });
    const manager = screen.getByRole("dialog", { name: "Manage Signatures" });
    expect(within(manager).getByRole("button", { name: "Add Signature" })).toBeInTheDocument();
    expect(picker).toHaveValue("full");
    fireEvent.click(within(manager).getByRole("button", { name: "Close" }));
    let saved!: Draft;
    await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature?.id).toBe("full");
    expect(saved.body).toBe("Keep this message");
  });

  it("never adds the caret line to the signature, so a cleared signature saves empty", async () => {
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, body: "Hello", signature: draftSignatureSnapshot(full, true) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const signature = screen.getByRole("textbox", { name: "Message Signature" });
    signature.focus();
    signature.innerHTML = "";
    fireEvent.input(signature);

    expect(signature).toBeEmptyDOMElement();
    const saved = await ref.current!.flush();
    expect(saved.signature?.html).toBe("");
  });

  it("keeps the signature separate from authored text and quotes, including AI replacement and draft reopening", async () => {
    const ref = createRef<ComposerHandle>();
    const initial = { ...draft, mode: "reply" as const, body: "\n\nOn Monday, Ann wrote:\n> Quoted", signature: draftSignatureSnapshot(full, true) };
    const view = render(<Composer ref={ref} draft={initial} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const body = screen.getByRole("textbox", { name: "Message Body" });
    const signature = screen.getByRole("textbox", { name: "Message Signature" });
    const quote = document.querySelector('[aria-label="Quoted Text"]')!;
    expect(body.compareDocumentPosition(signature) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(signature.compareDocumentPosition(quote) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    let saved!: Draft;
    await act(async () => {
      const review = ref.current!.draftReview.readDraft();
      expect(review.body).not.toContain("Alex Example");
      ref.current!.draftReview.replaceDraft(review, { subject: "Reply", body: "Hi 😀" });
      saved = await ref.current!.flush();
    });
    expect(signature).toHaveTextContent("Alex Example");
    expect(signatureBody(saved).text).toMatch(/Hi 😀[\s\S]*Alex Example[\s\S]*On Monday/);
    expect(saved.signature?.automatic).toBe(true);
    expect(saved.signature?.textOffset).toBe(5);
    view.unmount();
    render(<Composer draft={saved} accounts={accounts} signatures={{ ...signatures, signatures: [] }} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(screen.getAllByRole("textbox", { name: "Message Signature" })).toHaveLength(1);
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent("Hi 😀");
    expect(screen.getByRole("textbox", { name: "Message Body" })).not.toHaveTextContent("Alex Example");
    expect(screen.getByRole("combobox", { name: "Signature" })).toHaveValue("full");
  });

  it("replaces and removes signatures without appending or changing the written message", async () => {
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, body: "Written message", signature: draftSignatureSnapshot(full, true) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.change(screen.getByRole("combobox", { name: "Signature" }), { target: { value: "short" } });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Message Signature" })).toHaveTextContent(/^Alex$/));
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.body).toBe("Written message"); expect(saved.signature?.automatic).toBe(false);
    expect(signatureBody(saved).text).toBe("Written message\n\nAlex");
    fireEvent.change(screen.getByRole("combobox", { name: "Signature" }), { target: { value: "" } });
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Message Signature" })).toBeNull());
    await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature).toEqual(expect.objectContaining({ id: null, automatic: false, html: "" }));
    expect(saved.body).toBe("Written message");
  });

  it.each(["reply", "replyAll"] as const)("hides the picker for a %s with no applied signature", (mode) => {
    render(<Composer draft={{ ...draft, mode, signature: draftSignatureSnapshot(null, true) }} accounts={accounts} signatures={{ ...signatures, defaults: [{ id: "account", account: draft.account, address: "", newSignatureId: full.id, replySignatureId: null }] }} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(screen.queryByRole("combobox", { name: "Signature" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Writing tools" })).toBeNull();
    expect(screen.queryByRole("textbox", { name: "Message Signature" })).toBeNull();
  });

  it.each(["new", "forward"] as const)("retains the picker for %s messages with no applied signature", (mode) => {
    render(<Composer draft={{ ...draft, mode, signature: draftSignatureSnapshot(null, true) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(screen.getByRole("combobox", { name: "Signature" })).toHaveValue("");
  });

  it.each([
    '<table><tr><td><img src="https://images.example/logo.png" width="32" alt="Logo"></td><td>Alex</td><td></td></tr></table>',
    '<div style="display:flex"><img src="https://images.example/logo.png" alt="Logo" height="32"><p>Alex</p></div>',
  ])("loads only the user's selected signature images, keeping layout and automatic defaults intact: %s", async (html) => {
    const fetch = vi.spyOn(mailClient, "fetchRemoteImage").mockResolvedValue("data:image/png;base64,aA==");
    const ref = createRef<ComposerHandle>();
    const canonical = sanitizeSignatureHtml(html);
    const snapshot = draftSignatureSnapshot({ ...full, html: canonical, text: "Custom plain text" }, true);
    render(<Composer ref={ref} draft={{ ...draft, mode: "reply", signature: snapshot, bodyHtml: '<p>Hello<img src="https://images.example/body.png"></p>' }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const root = screen.getByRole("textbox", { name: "Message Signature" });
    await waitFor(() => expect(root.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,aA=="));
    expect(root.querySelector("button,[role=slider],[data-compose-image]")).toBeNull();
    expect(fetch.mock.calls).toEqual([["https://images.example/logo.png"]]);
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature).toEqual(expect.objectContaining({ html: canonical, text: "Custom plain text", automatic: true }));
  });

  it.each(["data:image/svg+xml;base64,PHN2Zz4=", "https://images.example/redirect.png"])("keeps unsupported proxy results blocked in the signature: %s", async (data) => {
    vi.spyOn(mailClient, "fetchRemoteImage").mockResolvedValue(data);
    const snapshot = draftSignatureSnapshot({ ...full, html: '<p>Alex<img src="https://images.example/logo.png"></p>' }, true);
    render(<Composer draft={{ ...draft, signature: snapshot }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("did not return a supported image");
    expect(screen.getByRole("textbox", { name: "Message Signature" }).querySelector("img")).not.toHaveAttribute("src");
  });

  it("keeps the signature above plain forwarded history when a written draft is reopened", async () => {
    const ref = createRef<ComposerHandle>();
    const initial = { ...draft, mode: "forward" as const, body: "\n\n---------- Forwarded message ----------\nFrom: Ann <ann@example.com>\n\nOriginal plain message", signature: draftSignatureSnapshot(full, true) };
    const view = render(<Composer ref={ref} draft={initial} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const body = screen.getByRole("textbox", { name: "Message Body" }); body.innerHTML = "Take a look"; fireEvent.input(body);
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    view.unmount();
    render(<Composer ref={ref} draft={saved} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent(/^Take a look$/);
    expect(document.querySelector('[aria-label="Quoted Text"]')).toHaveTextContent("Original plain message");
    await act(async () => { saved = await ref.current!.flush(); });
    expect(signatureBody(saved).text).toMatch(/Take a look[\s\S]*Alex Example[\s\S]*Forwarded message[\s\S]*Original plain message/);
  });

  it("snapshots inline signature edits without modifying the saved template", async () => {
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, signature: draftSignatureSnapshot(full, true) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const editor = screen.getByRole("textbox", { name: "Message Signature" });
    editor.innerHTML = "<b>Cheers, Alex</b>"; fireEvent.input(editor);
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature).toEqual(expect.objectContaining({ html: "<b>Cheers, Alex</b>", text: "Cheers, Alex", automatic: false }));
    expect(signatures.save).not.toHaveBeenCalled(); expect(full.text).toBe("Alex Example");
  });

  it("preserves custom signature plain text through composing and draft reopening", async () => {
    const ref = createRef<ComposerHandle>();
    const snapshot = draftSignatureSnapshot({ ...full, html: "<p>Alex Example</p>", text: "Alex — custom plain text" }, true);
    const view = render(<Composer ref={ref} draft={{ ...draft, signature: snapshot }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const body = screen.getByRole("textbox", { name: "Message Body" }); body.innerHTML = "Hello"; fireEvent.input(body);
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature?.text).toBe(snapshot.text); expect(saved.signature?.automatic).toBe(true);
    view.unmount();
    render(<Composer ref={ref} draft={saved} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const visual = screen.getByRole("textbox", { name: "Message Signature" }); visual.innerHTML = "<p>Alex Updated</p>"; fireEvent.input(visual);
    await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature?.text).toBe(snapshot.text); expect(saved.signature?.automatic).toBe(false);
    expect(signatureBody(saved).text).toContain("Alex — custom plain text");
  });

  it("automatically previews hosted signature images and preserves their URLs through draft saving and reopening", async () => {
    const ref = createRef<ComposerHandle>();
    const fetch = vi.spyOn(mailClient, "fetchRemoteImage").mockResolvedValue("data:image/png;base64,aA==");
    const snapshot = draftSignatureSnapshot({ ...full, html: '<p>Alex<img src="https://images.example/large.png" alt="Logo" width="120"></p>', text: "AlexLogo" }, true);
    const view = render(<Composer ref={ref} draft={{ ...draft, signature: snapshot }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const editor = screen.getByRole("textbox", { name: "Message Signature" });
    await waitFor(() => expect(editor.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,aA=="));
    expect(editor.querySelector("[data-compose-image]" )).toBeNull();
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature?.html).toContain('src="https://images.example/large.png"');
    expect(saved.signature?.html).not.toMatch(/data-compose|<button/);
    expect(saved.signature?.text).toBe("AlexLogo");
    expect(saved.signature?.automatic).toBe(true);
    view.unmount();
    render(<Composer ref={ref} draft={saved} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Message Signature" }).querySelector("img")).toHaveAttribute("src", "data:image/png;base64,aA=="));
    let reopened!: Draft; await act(async () => { reopened = await ref.current!.flush(); });
    expect(reopened.signature?.html).toContain('src="https://images.example/large.png"');
    expect(reopened.signature?.automatic).toBe(true);
    expect(fetch).toHaveBeenCalledWith("https://images.example/large.png");
  });

  it("resolves a signature's pasted image after reopening and keeps its native CID when saving", async () => {
    const ref = createRef<ComposerHandle>();
    const read = vi.spyOn(mailClient, "readInlineImage").mockResolvedValue("data:image/png;base64,aA==");
    const snapshot = draftSignatureSnapshot({ ...full, html: '<p>Alex<img src="cid:logo@local" alt="Logo" width="24"></p>', text: "AlexLogo" }, true);
    render(<Composer ref={ref} draft={{ ...draft, signature: snapshot, attachments: [{ id: "inline", name: "logo.png", mime: "image/png", size: 1, ready: true, inline: true, contentId: "logo@local", messageId: null, providerId: null }] }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const editor = screen.getByRole("textbox", { name: "Message Signature" });
    await waitFor(() => expect(editor.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,aA=="));
    expect(read).toHaveBeenCalledWith(draft.id, "inline");
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature?.html).toContain('src="cid:logo@local"');
    expect(saved.signature?.html).not.toMatch(/data-compose|<button|data:image/);
    expect(saved.signature?.text).toBe("AlexLogo");
  });

  it("allows deleting a signature image as a per-message edit without overlay controls", async () => {
    const ref = createRef<ComposerHandle>();
    const snapshot = draftSignatureSnapshot({ ...full, html: '<p>Alex<img src="data:image/png;base64,aA==" alt="Logo"></p>', text: "AlexLogo" }, true);
    render(<Composer ref={ref} draft={{ ...draft, signature: snapshot }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const editor = screen.getByRole("textbox", { name: "Message Signature" });
    expect(within(editor).queryByRole("button", { name: "Remove Pasted Image" })).toBeNull();
    editor.querySelector("img")!.remove(); fireEvent.input(editor);
    let saved!: Draft; await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.signature).toEqual(expect.objectContaining({ html: "<p>Alex</p>", text: "Alex", automatic: false }));
  });

  it("reflects the native automatic signature when changing From and preserves body edits", async () => {
    const ref = createRef<ComposerHandle>();
    vi.spyOn(mailClient, "setDraftAccount").mockImplementation(async (_id, account) => ({ ...draft, account, body: "My message", bodyHtml: "My message", signature: draftSignatureSnapshot(short, true), revision: 3 }));
    render(<Composer ref={ref} draft={{ ...draft, body: "My message", signature: draftSignatureSnapshot(full, true) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.change(screen.getByRole("combobox", { name: "Send From" }), { target: { value: accounts[1].email } });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Message Signature" })).toHaveTextContent(/^Alex$/));
    await act(async () => { await ref.current!.flush(); });
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent("My message");
  });

  it.each((["new", "reply", "replyAll", "forward"] as const).flatMap((mode) => [true, false].map((automatic) => ({ mode, automatic }))))("closing a signature-only $mode discards it only when automatic=$automatic", async ({ mode, automatic }) => {
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue(undefined);
    const onClose = vi.fn();
    render(<Composer draft={{ ...draft, mode, to: mode === "new" || mode === "forward" ? "" : "sender@example.com", subject: mode === "new" ? "" : "Original subject", signature: draftSignatureSnapshot(full, automatic) }} accounts={accounts} signatures={signatures} {...snippetProps} onClose={onClose} onQueued={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(discard).toHaveBeenCalledTimes(automatic ? 1 : 0);
  });
});

describe("Composer linked task", () => {
  const openTask = { id: "task-1", accountId: "first@example.com", threadId: null, subjectSnapshot: null, title: "Send the contract", kind: "action", dueKind: "none", status: "open", createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z" } as const;
  beforeEach(() => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });
  const linked = { ...draft, completesTaskId: "task-1" };

  it("says which open task sending completes, under the header", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([openTask, { ...openTask, id: "other", title: "Other task" }]);
    render(<Composer draft={linked} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const line = await screen.findByText(/^Completes:/);
    expect(line).toHaveTextContent("Completes: Send the contract");
    expect(screen.queryByText(/Other task/)).not.toBeInTheDocument();
    expect(screen.getByRole("banner")).not.toContainElement(line);
  });

  it.each([
    ["missing", []],
    ["done", [{ ...openTask, status: "completed" as const }]],
    ["cancelled", [{ ...openTask, status: "cancelled" as const }]],
  ])("shows nothing when the task is %s", async (_name, tasks) => {
    const list = vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    render(<Composer draft={linked} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    await waitFor(() => expect(list).toHaveBeenCalled());
    expect(screen.queryByText(/^Completes:/)).not.toBeInTheDocument();
  });

  it("shows nothing for a draft with no link, without reading tasks", () => {
    const list = vi.spyOn(mailClient, "listTasks").mockResolvedValue([openTask]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(screen.queryByText(/^Completes:/)).not.toBeInTheDocument();
    expect(list).not.toHaveBeenCalled();
  });

  it("unlinks the task and saves the draft without the link", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([openTask]);
    const save = vi.mocked(mailClient.saveDraft);
    render(<Composer draft={linked} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Unlink Send the contract" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ id: "draft-1", completesTaskId: null })));
    await waitFor(() => expect(screen.queryByText(/^Completes:/)).not.toBeInTheDocument());
  });
});

describe("Composer offered times", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("adds the times inserted from the meeting card to the draft's offered times, once each", async () => {
    const save = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    const ref = createRef<ComposerHandle>();
    const lunch = { start: "2099-12-03T18:00:00Z", end: "2099-12-03T19:00:00Z" };
    const earlier = { start: "2099-12-02T18:00:00Z", end: "2099-12-02T19:00:00Z" };
    render(<Composer ref={ref} draft={{ ...draft, body: "Hi Stan,", offeredTimes: [earlier] }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    act(() => {
      ref.current!.insertText("Thu, Dec 3 · 1:00 – 2:00 PM");
      // The same instant written with another offset counts once.
      ref.current!.offerTimes([lunch, { start: "2099-12-02T13:00:00-05:00", end: "2099-12-02T14:00:00-05:00" }]);
    });
    let saved!: Draft;
    await act(async () => { saved = await ref.current!.flush(); });
    expect(saved.offeredTimes).toEqual([earlier, lunch]);
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ offeredTimes: [earlier, lunch] }));
  });
});

describe("Composer From selector", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("keeps native pointer interaction and changes the sending account inline", async () => {
    vi.spyOn(mailClient, "setDraftAccount").mockResolvedValue({
      ...draft,
      revision: 1,
      account: "second@example.com",
    });

    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const selector = screen.getByRole("combobox", { name: "Send From" });

    expect(fireEvent.pointerDown(selector, { button: 0, pointerId: 1 })).toBe(true);
    fireEvent.change(selector, { target: { value: "second@example.com" } });

    await waitFor(() => expect(selector).toHaveValue("second@example.com"));
    expect(mailClient.setDraftAccount).toHaveBeenCalledWith("draft-1", "second@example.com");
  });

  it("keeps the From selector inside the composer's keyboard focus loop", () => {
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const selector = screen.getByRole("combobox", { name: "Send From" });

    selector.focus();
    fireEvent.keyDown(selector, { key: "Tab", shiftKey: true });

    expect(screen.getByRole("button", { name: "Discard Draft" })).toHaveFocus();
  });

  it("gives a new message a taller body than a reply", () => {
    const { unmount } = render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("dialog", { name: "New Message" })).toHaveClass("composer-new");
    unmount();
    render(<Composer draft={{ ...draft, mode: "reply" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("dialog", { name: "Reply Message" })).not.toHaveClass("composer-new");

    const css = readStylesheet("src/styles.css");
    expect(css).toContain(".composer-new .compose-authored { min-height: max(200px, min(45vh + 90px, 600px, 100vh - 400px)); }");
  });
});

describe("Composer recipient visibility and shortcuts", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("shows populated copy fields by default and toggles only blank fields from the To label", () => {
    render(<Composer draft={{ ...draft, cc: "copy@example.com" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    expect(screen.getByRole("textbox", { name: "Cc" })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Bcc" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Cc / Bcc" })).not.toBeInTheDocument();

    const toLabel = screen.getByRole("button", { name: "To" });
    expect(toLabel).toHaveAttribute("title", "Click to show Cc/Bcc");

    fireEvent.click(toLabel);
    expect(screen.getByRole("textbox", { name: "Bcc" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "To" })).toHaveAttribute("title", "Click to hide Cc/Bcc");

    fireEvent.click(screen.getByRole("button", { name: "To" }));
    expect(screen.getByRole("textbox", { name: "Cc" })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Bcc" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "To" })).toHaveAttribute("title", "Click to show Cc/Bcc");
  });

  it.each([
    ["o", "To"],
    ["c", "Cc"],
    ["b", "Bcc"],
  ])("focuses the %s recipient using its shortcut", (key, label) => {
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    fireEvent.keyDown(screen.getByRole("dialog"), { key, metaKey: true, shiftKey: true });

    expect(screen.getByRole("textbox", { name: label })).toHaveFocus();
  });
});

describe("Composer formatting hints", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    window.getSelection()?.removeAllRanges();
  });

  const select = (node: Node, start: number, end: number) => {
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, end);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(range);
    act(() => { document.dispatchEvent(new Event("selectionchange")); });
  };

  it("trades the undo reminder for formatting shortcuts only while body text is selected", () => {
    render(<Composer draft={{ ...draft, body: "Hello there" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    expect(screen.getByText(/Send has a 10-second undo window/)).toBeInTheDocument();
    // Plain t types into the draft, so the idle line names the shortcuts that work from it.
    const composeHints = screen.getByLabelText("Compose shortcuts");
    expect(composeHints).toHaveTextContent("Calendar Ctrl+Shift+T");
    expect(composeHints).toHaveTextContent("Context Panel Ctrl+Shift+P");

    select(editor.firstChild!, 0, 5);
    expect(screen.queryByLabelText("Compose shortcuts")).not.toBeInTheDocument();
    const hints = screen.getByLabelText("Formatting shortcuts");
    expect(hints).toHaveTextContent("Bold Ctrl+B");
    expect(hints).toHaveTextContent("Italics Ctrl+I");
    expect(hints).toHaveTextContent("Strikethrough Ctrl+Shift+X");
    expect(hints).toHaveTextContent("Code Block Ctrl+Shift+0");
    expect(hints).toHaveTextContent("Bulleted List Ctrl+Shift+8");
    expect(hints).not.toHaveTextContent("Underline");
    expect(screen.queryByText(/Send has a 10-second undo window/)).not.toBeInTheDocument();

    select(editor.firstChild!, 2, 2);
    expect(screen.queryByLabelText("Formatting shortcuts")).not.toBeInTheDocument();
    expect(screen.getByText(/Send has a 10-second undo window/)).toBeInTheDocument();
  });

  it("asks for a link in-app, since the desktop webview has no window.prompt", () => {
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    const nativePrompt = vi.spyOn(window, "prompt");
    render(<Composer draft={{ ...draft, body: "Hello there" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    const text = editor.firstChild!;

    select(text, 0, 5);
    fireEvent.keyDown(editor, { key: "k", metaKey: true });
    fireEvent.click(within(screen.getByRole("dialog", { name: "Insert Link" })).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "Insert Link" })).not.toBeInTheDocument();
    expect(execute).not.toHaveBeenCalled();

    select(text, 0, 5);
    fireEvent.keyDown(editor, { key: "k", metaKey: true });
    const dialog = screen.getByRole("dialog", { name: "Insert Link" });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Link URL" }), { target: { value: "example.com" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Insert Link" }));

    expect(execute).toHaveBeenCalledWith("createLink", false, "https://example.com");
    const range = window.getSelection()!.getRangeAt(0);
    expect([range.startContainer, range.startOffset, range.endOffset]).toEqual([text, 0, 5]);
    expect(nativePrompt).not.toHaveBeenCalled();
  });

  it("keeps the undo reminder for selections outside the message body", () => {
    render(<Composer draft={{ ...draft, subject: "Status", body: "Hello there" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    select(screen.getByText(/Send has a 10-second undo window/).firstChild!, 0, 6);
    expect(screen.queryByLabelText("Formatting shortcuts")).not.toBeInTheDocument();
  });
});

describe("Composer list marker shortcuts", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it.each([
    ["*", "ul > li"],
    ["1.", "ol > li"],
  ])("starts a list when space follows %s", (marker, selector) => {
    render(<Composer draft={{ ...draft, body: marker }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    const text = editor.firstChild!;
    const range = document.createRange();
    range.setStart(text, marker.length);
    range.collapse(true);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);

    fireEvent.keyDown(editor, { key: " " });

    expect(editor.querySelector(selector)).toBeInTheDocument();
    expect(editor).not.toHaveTextContent(marker);
  });
});

describe("Composer pasted links", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  const renderWithSelection = (collapsed: boolean, quoted = false) => {
    const initial = quoted
      ? { ...draft, mode: "reply" as const, bodyHtml: 'Answer<br><br>On Monday, Sender wrote:<blockquote type="cite">Read the docs</blockquote>' }
      : { ...draft, body: "Read the docs" };
    render(<Composer draft={initial} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    if (quoted) fireEvent.click(screen.getByRole("button", { name: "Show Quoted Text" }));
    const editor = screen.getByRole("textbox", { name: quoted ? "Quoted Text" : "Message Body" });
    const text = quoted ? editor.querySelector("blockquote")!.firstChild! : editor.firstChild!;
    const range = document.createRange();
    range.setStart(text, 9);
    range.setEnd(text, collapsed ? 9 : 13);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    // Simulate a browser that performs the edit without emitting `input`.
    const execute = vi.fn((command: string, _ui: boolean, value: string) => {
      const range = selection.getRangeAt(0);
      if (command === "createLink") {
        const link = document.createElement("a");
        link.href = value;
        link.append(range.extractContents());
        range.insertNode(link);
      } else {
        range.deleteContents();
        range.insertNode(range.createContextualFragment(value));
      }
      return true;
    });
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    return { editor, execute };
  };

  it("links the selected text and saves without a native input event", async () => {
    const { editor, execute } = renderWithSelection(false);

    fireEvent.paste(editor, { clipboardData: { files: [], getData: () => "https://example.com/docs" } });

    expect(execute).toHaveBeenCalledWith("createLink", false, "https://example.com/docs");
    expect(execute).not.toHaveBeenCalledWith("insertHTML", expect.anything(), expect.anything());
    expect(editor.querySelector("a")).toHaveTextContent("docs");
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(mailClient.saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      body: "Read the docs",
      bodyHtml: 'Read the <a href="https://example.com/docs">docs</a>',
    }));
  });

  it.each([false, true])("pastes literal text over the selection without links or images (quoted: %s)", async (quoted) => {
    const text = '<b>Plain</b>\nhttps://example.com/docs';
    const readText = vi.fn().mockResolvedValue(text);
    vi.stubGlobal("navigator", new Proxy(navigator, { get: (target, key) => key === "clipboard" ? { readText } : Reflect.get(target, key, target) }));
    const { editor, execute } = renderWithSelection(false, quoted);
    editor.focus();
    fireEvent.keyDown(editor, { key: "V", metaKey: true, shiftKey: true });
    await act(async () => {});
    expect(execute).toHaveBeenCalledWith("insertHTML", false, '&lt;b&gt;Plain&lt;/b&gt;<br>https://example.com/docs');
    expect(editor.querySelector("a, img, b")).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(mailClient.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ bodyHtml: expect.stringContaining('&lt;b&gt;Plain&lt;/b&gt;<br>https://example.com/docs') }));
  });

  it("inserts and saves a pasted URL as a link when nothing is selected", async () => {
    const { editor, execute } = renderWithSelection(true);

    fireEvent.paste(editor, { clipboardData: { files: [], getData: () => "https://example.com/docs" } });

    expect(execute).toHaveBeenCalledWith("insertHTML", false, '<a href="https://example.com/docs">https://example.com/docs</a>');
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(mailClient.saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      bodyHtml: 'Read the <a href="https://example.com/docs">https://example.com/docs</a>docs',
    }));
  });

  it("replaces and saves the selection with pasted text that is not a lone URL", async () => {
    const { editor, execute } = renderWithSelection(false);

    fireEvent.paste(editor, { clipboardData: { files: [], getData: () => "see https://example.com/docs" } });

    expect(execute).not.toHaveBeenCalledWith("createLink", expect.anything(), expect.anything());
    expect(execute).toHaveBeenCalledWith("insertHTML", false, 'see <a href="https://example.com/docs">https://example.com/docs</a>');
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(mailClient.saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      body: "Read the see https://example.com/docs",
      bodyHtml: 'Read the see <a href="https://example.com/docs">https://example.com/docs</a>',
    }));
  });

  it.each([false, "throw"])("reports a failed paste (%s) without marking the draft saved", async (failure) => {
    const { editor, execute } = renderWithSelection(false);
    execute.mockImplementation(() => {
      if (failure === "throw") throw new Error("Command unavailable");
      return false;
    });
    fireEvent.paste(editor, { clipboardData: { files: [], getData: () => "https://example.com/docs" } });
    expect(screen.getByRole("alert")).toHaveTextContent(/paste/i);
    expect(editor).toHaveTextContent("Read the docs");
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(mailClient.saveDraft).not.toHaveBeenCalled();
  });

  it("saves pasted markup as text and rejects unsafe link destinations", async () => {
    const { editor } = renderWithSelection(false);
    fireEvent.paste(editor, { clipboardData: { files: [], getData: () => '<img src=x onerror=alert(1)> javascript:alert(1)' } });
    expect(editor.querySelector("img, a, script")).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(mailClient.saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      body: 'Read the <img src=x onerror=alert(1)> javascript:alert(1)',
      bodyHtml: 'Read the &lt;img src=x onerror=alert(1)&gt; javascript:alert(1)',
    }));
  });

  it("persists a link pasted into quoted history without changing the authored body", async () => {
    const { editor } = renderWithSelection(false, true);
    fireEvent.paste(editor, { clipboardData: { files: [], getData: () => "https://example.com/docs" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent("Answer");
    expect(mailClient.saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      body: "Answer\n\nOn Monday, Sender wrote:\n> Read the docs",
      bodyHtml: expect.stringMatching(/^Answer<br><br>On Monday, Sender wrote:<blockquote type="cite"[^>]*>Read the <a href="https:\/\/example.com\/docs">docs<\/a><\/blockquote>$/),
    }));
  });
});

describe("Composer body input responsiveness", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("defers cloning and sanitizing the message body until the autosave boundary", async () => {
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    const cloneNode = vi.spyOn(editor, "cloneNode");

    for (const text of ["A", "A longer", "A longer message"]) {
      editor.innerHTML = text;
      fireEvent.input(editor);
    }

    expect(cloneNode).not.toHaveBeenCalled();
    expect(saveDraft).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(300);

    // One copy of the body per autosave: HTML and plain text share it.
    expect(cloneNode).toHaveBeenCalledTimes(1);
    expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      body: "A longer message",
      bodyHtml: "A longer message",
    }));
  });

  it("does not re-sanitize the quoted thread when the composer re-renders during input", async () => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const quoted = Array.from({ length: 200 }, (_, index) => `> Quoted line ${index}`).join("\n");
    const reply: Draft = { ...draft, mode: "replyAll", to: "a@example.com", body: `\n\nOn Monday, A wrote:\n${quoted}` };
    const props = { draft: reply, accounts, ...snippetProps, onClose: () => {}, onQueued: () => {} };
    const { rerender } = render(<Composer {...props} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    expect(screen.getByLabelText("Quoted Text").textContent).toContain("Quoted line 199");
    const sanitize = vi.spyOn(DOMPurify, "sanitize");

    // The first input flips the status to "Unsaved changes", and a parent
    // re-render (e.g. App state) renders the composer again. Neither may do
    // work proportional to the quoted thread before the text is painted.
    editor.insertAdjacentText("afterbegin", "Dictated reply. ");
    fireEvent.input(editor);
    rerender(<Composer {...props} />);

    expect(screen.getByRole("status")).toHaveTextContent("Unsaved changes");
    expect(sanitize).not.toHaveBeenCalled();
    expect(editor.textContent).toMatch(/^Dictated reply\. /);
  });

  it("captures the latest body immediately when a send or close flushes the draft", async () => {
    const ref = createRef<ComposerHandle>();
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer ref={ref} draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });

    editor.innerHTML = "<strong>Send this text</strong>";
    fireEvent.input(editor);
    await ref.current?.flush();

    expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      body: "Send this text",
      bodyHtml: "<strong>Send this text</strong>",
    }));
  });

  it("serializes saves and makes concurrent flushes wait for edits made during saving", async () => {
    const first = deferred<Draft>();
    const second = deferred<Draft>();
    const saveDraft = vi.spyOn(mailClient, "saveDraft")
      .mockImplementationOnce(() => first.promise)
      .mockImplementationOnce(() => second.promise);
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "First version";
    fireEvent.input(editor);
    let firstFlush!: Promise<Draft>;
    act(() => { firstFlush = ref.current!.flush(); });

    editor.innerHTML = "<b>Latest version</b>";
    fireEvent.input(editor);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Latest subject" } });
    const secondFlush = ref.current!.flush();
    const thirdFlush = ref.current!.flush();
    const finished = vi.fn();
    void Promise.all([firstFlush, secondFlush, thirdFlush]).then(finished);
    expect(saveDraft).toHaveBeenCalledTimes(1);

    await act(async () => { first.resolve({ ...saveDraft.mock.calls[0][0], revision: 1, updatedAt: 10 }); });
    expect(saveDraft).toHaveBeenCalledTimes(2);
    expect(saveDraft.mock.calls[1][0]).toMatchObject({
      revision: 1, updatedAt: 10, subject: "Latest subject", body: "Latest version", bodyHtml: "<b>Latest version</b>",
    });
    expect(finished).not.toHaveBeenCalled();

    await act(async () => { second.resolve({ ...saveDraft.mock.calls[1][0], revision: 2, updatedAt: 20 }); });
    const results = await Promise.all([firstFlush, secondFlush, thirdFlush]);
    expect(results.every((saved) => saved.revision === 2 && saved.body === "Latest version")).toBe(true);
    expect(screen.getByRole("status")).toHaveTextContent("Draft saved");
    await ref.current!.flush();
    expect(saveDraft).toHaveBeenCalledTimes(2);
  });

  it("keeps failed saves dirty, blocks closing, and retries with the latest edits", async () => {
    const first = deferred<Draft>();
    const saveDraft = vi.spyOn(mailClient, "saveDraft")
      .mockImplementationOnce(() => first.promise)
      .mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const onClose = vi.fn();
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={() => {}} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Keep me" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => { first.reject(new Error("Disk unavailable")); });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent("Not saved");
    expect(screen.getByRole("alert")).toHaveTextContent("Disk unavailable");
    const unload = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(unload);
    expect(unload.defaultPrevented).toBe(true);

    const editor = screen.getByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "Edits after failure";
    fireEvent.input(editor);
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    await act(async () => {});
    expect(saveDraft.mock.calls[1][0]).toMatchObject({ revision: 0, subject: "Keep me", body: "Edits after failure" });
    expect(screen.queryByRole("alert")).toBeNull();
    const savedUnload = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(savedUnload);
    expect(savedUnload.defaultPrevented).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));
    await act(async () => {});
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(saveDraft).toHaveBeenCalledTimes(2);
  });

  it("waits for the latest revision before sending once during an outstanding autosave", async () => {
    const first = deferred<Draft>();
    const second = deferred<Draft>();
    const saveDraft = vi.spyOn(mailClient, "saveDraft")
      .mockImplementationOnce(() => first.promise)
      .mockImplementationOnce(() => second.promise);
    const item: OutboxItem = { id: "queued-1", draft, state: "undo_pending", deadline: 10, error: null };
    const queueDraft = vi.spyOn(mailClient, "queueDraft").mockResolvedValue(item);
    const onQueued = vi.fn();
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={onQueued} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "Autosaved text";
    fireEvent.input(editor);
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    editor.innerHTML = "Final text";
    fireEvent.input(editor);
    act(() => { ref.current!.send(); ref.current!.send(); });
    expect(queueDraft).not.toHaveBeenCalled();
    await act(async () => { first.resolve({ ...saveDraft.mock.calls[0][0], revision: 1 }); });
    expect(saveDraft.mock.calls[1][0]).toMatchObject({ revision: 1, body: "Final text" });
    expect(queueDraft).not.toHaveBeenCalled();
    await act(async () => { second.resolve({ ...saveDraft.mock.calls[1][0], revision: 2 }); });
    expect(queueDraft).toHaveBeenCalledExactlyOnceWith("draft-1", 2);
    expect(onQueued).toHaveBeenCalledExactlyOnceWith(item);
  });

  it("saves during continuous input and cancels autosave timers on unmount", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: false });
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const { unmount } = render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    for (let index = 0; index < 15; index++) {
      editor.textContent = `Continuous input ${index}`;
      fireEvent.input(editor);
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
    }
    expect(saveDraft).toHaveBeenCalledTimes(1);
    expect(saveDraft.mock.calls[0][0].body).toBe("Continuous input 14");
    editor.textContent = "Unmounted change";
    fireEvent.input(editor);
    unmount();
    await vi.advanceTimersByTimeAsync(6_000);
    expect(saveDraft).toHaveBeenCalledTimes(1);
  });

  it("discards a completely empty draft when the composer closes", async () => {
    const onClose = vi.fn();
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    const saveDraft = vi.spyOn(mailClient, "saveDraft");
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={() => {}} />);

    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(discardDraft).toHaveBeenCalledWith("draft-1");
    expect(saveDraft).not.toHaveBeenCalled();
    expect(pushDraft).not.toHaveBeenCalled();
  });

  const responseDrafts: Draft[] = [
    { ...draft, mode: "reply", to: "sender@example.com", subject: "Hello", body: "\n\nOn Monday, Sender wrote:\n> Original message" },
    { ...draft, mode: "replyAll", to: "sender@example.com, other@example.com", cc: "copy@example.com", subject: "Hello", body: "\n\nOn Monday, Sender wrote:\n> Original message" },
    { ...draft, mode: "forward", subject: "Fwd: Hello", body: "\n\n---------- Forwarded message ----------\nFrom: sender@example.com\n\nOriginal message" },
    { ...draft, mode: "forward", subject: "Fwd: HTML", forwardedContent: { html: "<table><tbody><tr><td>Original message</td></tr></tbody></table>", text: "Original message" },
      attachments: [{ id: "inherited", name: "original.pdf", mime: "application/pdf", size: 12, ready: true, messageId: "source", providerId: "original" }] },
  ];

  it.each(responseDrafts)("discards an untouched $mode draft with generated history ($subject)", async (initial) => {
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const push = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    const onClose = vi.fn();
    render(<Composer draft={initial} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(discard).toHaveBeenCalledWith(initial.id);
    expect(push).not.toHaveBeenCalled();
  });

  it.each(["body", "image", "quote", "recipient", "subject", "attachment", "saved"])("keeps a reply with intentional %s content", async (change) => {
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const push = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    const initial = { ...responseDrafts[0], revision: change === "saved" ? 1 : 0 };
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    vi.spyOn(mailClient, "attachFiles").mockResolvedValue({ ...initial, attachments: [{ id: "added", name: "notes.txt", mime: "text/plain", size: 12, ready: true, messageId: null, providerId: null }] });
    const ref = createRef<ComposerHandle>();
    const onClose = vi.fn();
    render(<Composer ref={ref} draft={initial} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={vi.fn()} />);
    if (["body", "image", "quote"].includes(change)) {
      if (change === "quote") fireEvent.click(screen.getByRole("button", { name: "Show Quoted Text" }));
      const editor = change === "quote" ? screen.getByRole("textbox", { name: "Quoted Text" }) : screen.getByRole("textbox", { name: "Message Body" });
      editor.innerHTML = change === "image" ? '<img src="cid:authored">' : "My changes";
      fireEvent.input(editor);
    }
    if (change === "recipient") act(() => ref.current!.replaceRecipient("sender@example.com", "chosen@example.com"));
    if (change === "subject") fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "My subject" } });
    if (change === "attachment") await act(async () => ref.current!.attach());
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(discard).not.toHaveBeenCalled();
    expect(push).toHaveBeenCalledWith(initial.id);
  });

  it("keeps a draft with authored content when the composer closes", async () => {
    const onClose = vi.fn();
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={() => {}} />);

    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Keep this draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({ subject: "Keep this draft" }));
    expect(discardDraft).not.toHaveBeenCalled();
  });

  it("pushes a kept draft to the server without waiting when the composer closes", async () => {
    const onClose = vi.fn();
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={() => {}} />);

    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Keep this draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(pushDraft).toHaveBeenCalledWith("draft-1");
  });

  it("closes even when the push request fails", async () => {
    const onClose = vi.fn();
    vi.spyOn(mailClient, "pushDraft").mockRejectedValue(new Error("offline"));
    vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={() => {}} />);

    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Keep this draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });
});

describe("Composer body caret", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    delete (Range.prototype as Partial<Range>).getBoundingClientRect;
    window.getSelection()?.removeAllRanges();
  });

  function mockContentBounds(top: number, bottom: number) {
    Range.prototype.getBoundingClientRect = () => ({ top, bottom, left: 0, right: 40, width: 40, height: bottom - top, x: 0, y: top, toJSON() { return {}; } }) as DOMRect;
  }
  function select(node: Node, offset: number, focusNode = node, focusOffset = offset) {
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.setBaseAndExtent(node, offset, focusNode, focusOffset);
  }
  function caretIsAtEnd(body: HTMLElement) {
    const end = document.createRange();
    end.selectNodeContents(body);
    end.collapse(false);
    const selection = window.getSelection()!;
    return selection.isCollapsed && selection.rangeCount === 1 && selection.getRangeAt(0).compareBoundaryPoints(Range.START_TO_START, end) === 0;
  }
  function renderBody(props: Partial<Draft> = {}) {
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, ...props }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    return { ref, body: screen.getByRole("textbox", { name: "Message Body" }) };
  }

  it("puts a caret in an empty message body when its blank area is clicked", () => {
    const { body } = renderBody();

    fireEvent.click(body, { button: 0, clientY: 240 });

    expect(body).toHaveFocus();
    expect(body.querySelector("br[data-caret-anchor]")).toBeInTheDocument();
    const selection = window.getSelection();
    expect(selection?.isCollapsed).toBe(true);
    expect(selection?.anchorNode && body.contains(selection.anchorNode)).toBe(true);
  });

  it("moves the caret to the end when the click falls below the text", () => {
    const { body } = renderBody({ body: "Hello" });
    mockContentBounds(10, 30);

    fireEvent.click(body, { button: 0, clientY: 200 });

    expect(caretIsAtEnd(body)).toBe(true);
  });

  it("leaves a click on existing text alone", () => {
    const { body } = renderBody({ body: "Hello" });
    // The press has already focused the body and placed the caret by click time.
    body.focus();
    select(body.firstChild!, 1);
    mockContentBounds(10, 30);

    fireEvent.click(body, { button: 0, clientY: 20 });

    expect(window.getSelection()?.anchorOffset).toBe(1);
  });

  it("keeps a drag or Shift-click selection that ends in the blank area", () => {
    const { body } = renderBody({ body: "Hello" });
    mockContentBounds(10, 30);
    const text = body.firstChild!;
    body.focus();

    expect(fireEvent.pointerDown(body, { button: 0, clientY: 200 })).toBe(true);
    select(text, 0, text, 5);
    fireEvent.click(body, { button: 0, clientY: 200 });
    expect(window.getSelection()?.toString()).toBe("Hello");

    select(text, 2);
    fireEvent.click(body, { button: 0, clientY: 200, shiftKey: true });
    expect(window.getSelection()?.anchorOffset).toBe(2);
  });

  it("brings the caret line back after the body is cleared and does not save it", async () => {
    const { ref, body } = renderBody({ body: "Hello" });
    body.focus();
    body.innerHTML = "";
    fireEvent.input(body);

    expect(body.querySelector("br[data-caret-anchor]")).toBeInTheDocument();
    await ref.current?.flush();
    expect(vi.mocked(mailClient.saveDraft)).toHaveBeenCalledWith(expect.objectContaining({ body: "", bodyHtml: "" }));
  });

  it("drops the caret line once the body has content, so what is shown is what is saved", async () => {
    const { ref, body } = renderBody();
    body.focus();
    expect(body.querySelector("br[data-caret-anchor]")).toBeInTheDocument();

    act(() => ref.current!.insertText("Hello"));
    expect(body.querySelector("br[data-caret-anchor]")).toBeNull();

    // Typing lands beside the anchor before the input event arrives.
    body.innerHTML = '<br data-caret-anchor="true">';
    body.append("World");
    fireEvent.input(body);
    expect(body.innerHTML).toBe("World");
    const saved = await ref.current!.flush();
    expect(saved.body).toBe("World");
  });

  it("keeps the caret line as a real break once it holds a line inside a block", () => {
    const { body } = renderBody();
    body.focus();
    body.innerHTML = '<div><br data-caret-anchor="true"></div><div>Next</div>';
    fireEvent.input(body);

    expect(body.querySelector("br[data-caret-anchor]")).toBeNull();
    expect(body.querySelectorAll("div > br")).toHaveLength(1);
  });

  it("returns the caret to where it was when focus comes back to the body", () => {
    const { body } = renderBody({ body: "Hello there" });
    body.focus();
    select(body.firstChild!, 5);
    screen.getByRole("textbox", { name: "Subject" }).focus();

    body.focus();

    expect(window.getSelection()?.anchorNode).toBe(body.firstChild);
    expect(window.getSelection()?.anchorOffset).toBe(5);
  });

  it("does not move the caret when focus lands on a control inside the body", () => {
    const { body } = renderBody();
    const slider = document.createElement("span");
    slider.tabIndex = 0;
    slider.contentEditable = "false";
    body.append(slider);

    slider.focus();

    expect(slider).toHaveFocus();
    expect(body.querySelector("br[data-caret-anchor]")).toBeNull();
    expect(window.getSelection()?.anchorNode).not.toBe(body);
  });
});

describe("Composer pasted images", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("inserts, resizes, and removes an image pasted into the message body", async () => {
    const inlineAttachment = { id: "inline-1", name: "screenshot.png", mime: "image/png", size: 4, ready: true, messageId: null, providerId: null, inline: true, contentId: "inline-1@threestrands.local" };
    const attachInline = vi.spyOn(mailClient, "attachInlineImage").mockResolvedValue({ ...draft, revision: 1, attachments: [inlineAttachment] });
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const removeAttachment = vi.spyOn(mailClient, "removeAttachment").mockResolvedValue({ ...draft, revision: 3 });
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    Object.defineProperty(editor, "clientWidth", { configurable: true, value: 800 });
    const imageFile = new File([new Uint8Array([137, 80, 78, 71])], "screenshot.png", { type: "image/png" });

    fireEvent.paste(editor, {
      clipboardData: { files: [imageFile], getData: () => "" },
    });

    const image = await waitFor(() => {
      const pasted = editor.querySelector<HTMLImageElement>('img[alt="screenshot.png"]');
      expect(pasted).toBeInTheDocument();
      return pasted!;
    });
    expect(attachInline).toHaveBeenCalledWith("draft-1", "screenshot.png", "image/png", expect.any(String));
    const handle = screen.getByRole("slider", { name: "Resize Pasted Image" });
    fireEvent.pointerDown(handle, { clientX: 100 });
    fireEvent.pointerMove(window, { clientX: 160 });
    fireEvent.pointerUp(window);
    expect(image).toHaveAttribute("width", "380");
    await waitFor(() => expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({
      bodyHtml: expect.stringContaining('src="cid:inline-1@threestrands.local"'),
    })));

    fireEvent.click(screen.getByRole("button", { name: "Remove Pasted Image" }));
    expect(editor.querySelector("img")).not.toBeInTheDocument();
    await waitFor(() => expect(removeAttachment).toHaveBeenCalledWith("draft-1", "inline-1"));
  });

  it("restores an inline image preview when a saved draft is reopened", async () => {
    const savedDraft = {
      ...draft,
      bodyHtml: '<p>See below</p><img src="cid:inline-1@threestrands.local" alt="Screenshot" width="320">',
      attachments: [{ id: "inline-1", name: "screenshot.png", mime: "image/png", size: 4, ready: true, messageId: null, providerId: null, inline: true, contentId: "inline-1@threestrands.local" }],
    };
    const readInline = vi.spyOn(mailClient, "readInlineImage").mockResolvedValue("data:image/png;base64,iVBORw==");

    render(<Composer draft={savedDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    const image = screen.getByRole("img", { name: "Screenshot" });
    await waitFor(() => expect(image).toHaveAttribute("src", "data:image/png;base64,iVBORw=="));
    expect(readInline).toHaveBeenCalledWith("draft-1", "inline-1");
    expect(screen.getByRole("button", { name: "Remove Pasted Image" })).toBeInTheDocument();
  });
});

describe("Composer forwarded content and attachments", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it.each(["new", "reply"] as const)("lists file attachments beside the Attach button instead of below the %s signature and quote", (mode) => {
    const file = { id: "file", name: "plan.pdf", mime: "application/pdf", size: 2048, ready: true, messageId: null, providerId: null };
    const { container } = render(<Composer draft={{ ...draft, mode, attachments: [file] }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const list = screen.getByRole("list", { name: "Attachments" });
    expect(within(list).getByText("plan.pdf")).toBeInTheDocument();
    expect(list.closest(".composer-content")).toBeNull();
    expect(list.nextElementSibling).toBe(container.querySelector(".composer > footer"));
    expect(within(list.nextElementSibling as HTMLElement).getByRole("button", { name: "Attach Files" })).toBeInTheDocument();
  });

  it.each([
    '<p><strong>Golf Monday</strong></p><a href="https://example.com/profile?one=1&amp;two=2">Profile</a><img src="https://images.example.com/forward-paragraph.png" alt="Invitation">',
    '<table cellspacing="4"><tr><td></td><td style="padding:8px"><em>Golf Monday</em><a href="https://example.com/profile?one=1&amp;two=2">Profile</a><img src="https://images.example.com/forward-table.png" alt="Invitation"></td></tr></table>',
  ])("preserves forwarded markup through editing and reopening in an isolated preview (%s)", async (html) => {
    const forwardedContent = { html: `<div>---------- Forwarded message ----------<br>From: Other &lt;other@example.com&gt;<br><br></div>${html}`, text: "Golf Monday [Profile] and [image]" };
    const forwarded: Draft = { ...draft, mode: "forward", subject: "Fwd: Golf Monday", forwardedContent };
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const proxy = vi.spyOn(mailClient, "fetchRemoteImage");
    const ref = createRef<ComposerHandle>();
    const { unmount } = render(<Composer ref={ref} draft={forwarded} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    expect(editor).toBeEmptyDOMElement();
    const frame = within(screen.getByRole("region", { name: "Forwarded message" })).getByLabelText("Message content") as HTMLIFrameElement;
    const preview = new DOMParser().parseFromString(frame.srcdoc, "text/html");
    expect(preview.querySelector("strong, em")?.textContent).toBe("Golf Monday");
    expect(preview.querySelector('a[href^="https:"]')?.getAttribute("href")).toBe("https://example.com/profile?one=1&two=2");
    expect(preview.querySelector("img")?.hasAttribute("src")).toBe(false);
    if (html.startsWith("<table")) {
      expect(preview.querySelector("table")?.getAttribute("cellspacing")).toBe("4");
      expect(preview.querySelectorAll("td")).toHaveLength(2);
      expect(preview.querySelector("td")?.innerHTML).toBe("");
    }
    expect(proxy).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Show quoted content" })).not.toBeInTheDocument();
    editor.innerHTML = "<b>See below.</b>";
    fireEvent.input(editor);
    let saved!: Draft;
    await act(async () => { saved = await ref.current!.flush(); });
    expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({ bodyHtml: "<b>See below.</b>", body: "See below.", forwardedContent }));
    unmount();
    render(<Composer draft={saved} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent("See below.");
    expect(screen.getByLabelText("Message content")).toHaveAttribute("srcdoc", frame.srcdoc);
  });

  it("keeps sender capabilities out of the editor and loads remote images only through the proxy", async () => {
    const url = "https://images.example.com/forward-security.png";
    const proxy = vi.spyOn(mailClient, "fetchRemoteImage").mockResolvedValue("data:image/png;base64,cG5n");
    const forwardedContent = { html: `<p onclick="parent.compromised=true" style="position:fixed;background-image:url(${url})">Invitation</p><img src="${url}" onerror="parent.compromised=true" srcset="https://tracker.invalid/a 2x"><script>parent.compromised=true</script><iframe src="https://tracker.invalid"></iframe><a href="javascript:alert(1)">Unsafe</a>`, text: "Invitation" };
    render(<Composer draft={{ ...draft, mode: "forward", forwardedContent }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} messageAppearance={{ theme: "light" }} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    expect(editor).toBeEmptyDOMElement();
    const frame = screen.getByLabelText("Message content") as HTMLIFrameElement;
    const preview = new DOMParser().parseFromString(frame.srcdoc, "text/html");
    expect(frame).toHaveAttribute("sandbox", "allow-same-origin allow-scripts");
    expect(frame).toHaveAttribute("referrerpolicy", "no-referrer");
    expect(frame.srcdoc).toContain("script-src 'none'");
    expect(frame.srcdoc).toContain("img-src data:");
    expect(preview.documentElement.getAttribute("data-theme")).toBe("light");
    expect(preview.querySelector("script, iframe, [onclick], [onerror], [srcset]")).toBeNull();
    expect(preview.querySelector("a")?.hasAttribute("href")).toBe(false);
    expect(preview.querySelector("img")?.hasAttribute("src")).toBe(false);
    expect(preview.querySelector("p")!.style.position).toBe("");
    expect(preview.querySelector("p")!.style.backgroundImage).toBe("");
    expect(proxy).not.toHaveBeenCalled();
    frame.contentDocument!.body.innerHTML = preview.body.innerHTML;
    fireEvent.load(frame);
    fireEvent.click(screen.getByRole("button", { name: "Load images" }));
    await waitFor(() => expect(proxy).toHaveBeenCalledWith(url));
    await waitFor(() => expect(frame.contentDocument!.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,cG5n"));
  });

  it("retries embedded image previews after the forwarded attachment finishes downloading", async () => {
    const attachment = { id: "embedded-forward", name: "photo.png", mime: "image/png", size: 3, ready: false, messageId: "source", providerId: "part", inline: true, contentId: "photo@example.com" };
    const forwarded: Draft = { ...draft, mode: "forward", attachments: [attachment], forwardedContent: { html: '<p>Photos</p><img src="cid:photo%40example.com" alt="Photo">', text: "Photos" } };
    const ready = { ...forwarded, revision: 1, attachments: [{ ...attachment, ready: true }] };
    const downloaded = deferred<Draft>();
    vi.spyOn(mailClient, "fetchAttachment").mockReturnValue(downloaded.promise);
    const readImage = vi.spyOn(mailClient, "readInlineImage")
      .mockRejectedValueOnce(new Error("Inline image is unavailable"))
      .mockResolvedValue("data:image/png;base64,cG5n");
    const proxy = vi.spyOn(mailClient, "fetchRemoteImage");
    render(<Composer draft={forwarded} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const frame = screen.getByLabelText("Message content") as HTMLIFrameElement;
    frame.contentDocument!.body.innerHTML = new DOMParser().parseFromString(frame.srcdoc, "text/html").body.innerHTML;
    fireEvent.load(frame);
    await waitFor(() => expect(readImage).toHaveBeenCalledTimes(1));
    expect(frame.contentDocument!.querySelector("img")).not.toHaveAttribute("src");
    await act(async () => { downloaded.resolve(ready); });
    await waitFor(() => expect(frame.contentDocument!.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,cG5n"));
    expect(readImage).toHaveBeenCalledWith("draft-1", "embedded-forward");
    expect(proxy).not.toHaveBeenCalled();
  });

  it.each([
    '<span style="display:none">Preview text for inboxes</span><p><strong>Golf Monday</strong> at <a href="https://example.com/tee">the club</a></p><p>Bring clubs.</p>',
    '<div hidden>Preview text for inboxes</div><table cellspacing="4"><tr><td style="padding:8px"><em>Golf Monday</em> at <a href="https://example.com/tee">the club</a></td></tr><tr><td>Bring clubs.</td></tr></table>',
  ])("edits a forwarded message as a sanitized copy and keeps the original (%s)", async (html) => {
    const forwardedContent = { html: `<div>---------- Forwarded message ----------<br>From: Other &lt;other@example.com&gt;<br><br></div>${html}`, text: "Golf Monday at the club\nBring clubs." };
    const forwarded: Draft = { ...draft, mode: "forward", subject: "Fwd: Golf Monday", forwardedContent };
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const ref = createRef<ComposerHandle>();
    const { unmount } = render(<Composer ref={ref} draft={forwarded} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const region = screen.getByRole("region", { name: "Forwarded message" });
    expect(within(region).getByText("Forwarded message")).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Forwarded Message" })).not.toBeInTheDocument();

    fireEvent.click(within(region).getByRole("button", { name: "Edit Forwarded Message" }));
    const editable = screen.getByRole("textbox", { name: "Forwarded Message" });
    expect(within(region).queryByLabelText("Message content")).not.toBeInTheDocument();
    expect(within(region).getByText(/Some formatting may be simplified/)).toBeInTheDocument();
    expect(editable).toHaveAttribute("contenteditable", "true");
    expect(editable).toHaveTextContent("Golf Monday at the club");
    expect(editable).toHaveTextContent("Bring clubs.");
    expect(editable).not.toHaveTextContent("Preview text");
    expect(editable.querySelector("a")).toHaveAttribute("href", "https://example.com/tee");
    expect(editable.querySelector("table, [style*=padding]")).toBeNull();

    editable.querySelector("a")!.parentElement!.append(" (dress code: casual)");
    fireEvent.input(editable);
    let saved!: Draft;
    await act(async () => { saved = await ref.current!.flush(); });
    const savedDraft = saveDraft.mock.lastCall![0];
    expect(savedDraft.forwardedContent).toEqual(forwardedContent);
    expect(savedDraft.forwardedEdit?.html).toContain("(dress code: casual)");
    expect(savedDraft.forwardedEdit?.html).not.toContain("Preview text");
    expect(savedDraft.forwardedEdit?.text).toContain("Golf Monday at the club (dress code: casual)");
    expect(savedDraft.forwardedEdit?.text).toContain("Bring clubs.");

    unmount();
    render(<Composer draft={saved} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("textbox", { name: "Forwarded Message" })).toHaveTextContent("(dress code: casual)");
    expect(screen.getByRole("button", { name: "Restore Original" })).toBeInTheDocument();
  });

  it("keeps sender capabilities and remote images out of an edited forward", () => {
    const url = "https://images.example.com/forward-edit-security.png";
    const proxy = vi.spyOn(mailClient, "fetchRemoteImage");
    const forwardedContent = { html: `<p onclick="parent.compromised=true" style="position:fixed;background-image:url(${url})">Invitation</p><img src="${url}" onerror="parent.compromised=true" srcset="https://tracker.invalid/a 2x"><style>p{background:url(https://tracker.invalid/css)}</style><script>parent.compromised=true</script><iframe src="https://tracker.invalid"></iframe><a href="javascript:alert(1)">Unsafe</a>`, text: "Invitation" };
    render(<Composer draft={{ ...draft, mode: "forward", forwardedContent }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Edit Forwarded Message" }));
    const editable = screen.getByRole("textbox", { name: "Forwarded Message" });
    expect(editable).toHaveTextContent("Invitation");
    expect(editable.querySelector("img, style, script, iframe, [onclick], [onerror], [srcset]")).toBeNull();
    expect(editable.querySelector("p")!.getAttribute("style")).toBeNull();
    expect(editable.querySelector("a")?.hasAttribute("href")).toBe(false);
    expect(editable.innerHTML).not.toContain("tracker.invalid");
    expect(editable.innerHTML).not.toContain(url);
    expect(proxy).not.toHaveBeenCalled();
  });

  it("asks before Restore Original discards edits to a forwarded message", async () => {
    const forwardedContent = { html: "<p>Original agenda</p>", text: "Original agenda" };
    const edited: Draft = { ...draft, mode: "forward", forwardedContent, forwardedEdit: { html: "<p>Edited agenda</p>", text: "Edited agenda" } };
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={edited} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("textbox", { name: "Forwarded Message" })).toHaveTextContent("Edited agenda");

    fireEvent.click(screen.getByRole("button", { name: "Restore Original" }));
    const confirm = screen.getByRole("group", { name: "Restore original forwarded message confirmation" });
    expect(within(confirm).getByRole("button", { name: "Keep Changes" })).toHaveFocus();
    fireEvent.click(within(confirm).getByRole("button", { name: "Keep Changes" }));
    expect(screen.getByRole("textbox", { name: "Forwarded Message" })).toHaveTextContent("Edited agenda");

    fireEvent.click(screen.getByRole("button", { name: "Restore Original" }));
    fireEvent.click(within(screen.getByRole("group", { name: "Restore original forwarded message confirmation" })).getByRole("button", { name: "Restore Original" }));
    expect(screen.queryByRole("textbox", { name: "Forwarded Message" })).not.toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Forwarded message" })).getByLabelText("Message content")).toBeInTheDocument();
    await act(async () => { await ref.current!.flush(); });
    expect(saveDraft).toHaveBeenLastCalledWith(expect.objectContaining({ forwardedContent, forwardedEdit: null }));
  });

  it("keeps a forwarded embedded image's attachment when the image is removed from the edited copy", async () => {
    const attachment = { id: "embedded-edit", name: "photo.png", mime: "image/png", size: 3, ready: true, messageId: "source", providerId: "part", inline: true, contentId: "photo@example.com" };
    const forwarded: Draft = { ...draft, mode: "forward", attachments: [attachment], forwardedContent: { html: '<p>Photos</p><img src="cid:photo@example.com" alt="Photo">', text: "Photos" } };
    vi.spyOn(mailClient, "readInlineImage").mockResolvedValue("data:image/png;base64,cG5n");
    const removeAttachment = vi.spyOn(mailClient, "removeAttachment");
    render(<Composer draft={forwarded} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Edit Forwarded Message" }));
    const editable = screen.getByRole("textbox", { name: "Forwarded Message" });
    await waitFor(() => expect(editable.querySelector("img")).toHaveAttribute("src", "data:image/png;base64,cG5n"));
    fireEvent.click(within(editable).getByRole("button", { name: "Remove Pasted Image" }));
    expect(editable.querySelector("img")).toBeNull();
    expect(removeAttachment).not.toHaveBeenCalled();
  });

  // A forward and an Edit as New copy both carry the source message's files.
  it.each(["forward", "new"] as const)("downloads unresolved source attachments automatically before sending a %s draft", async (mode) => {
    const image = {
      id: "forwarded-image",
      name: "image003.jpg",
      mime: "image/jpeg",
      size: 4096,
      ready: false,
      messageId: "source-message",
      providerId: "provider-image",
      inline: false,
      contentId: null,
    };
    const forwarded = {
      ...draft,
      mode,
      to: "friend@example.com",
      attachments: [image],
    };
    const ready = {
      ...forwarded,
      revision: 1,
      attachments: [{ ...image, ready: true }],
    };
    const fetchAttachment = vi.spyOn(mailClient, "fetchAttachment").mockResolvedValue(ready);
    const queued = {
      id: "queued-forward",
      draft: ready,
      state: "undo_pending" as const,
      deadline: Date.now() + 10_000,
      error: null,
    };
    const queueDraft = vi.spyOn(mailClient, "queueDraft").mockResolvedValue(queued);
    const onQueued = vi.fn();

    render(<Composer draft={forwarded} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={onQueued} />);

    await waitFor(() => expect(fetchAttachment).toHaveBeenCalledWith("draft-1", "forwarded-image"));
    await waitFor(() => expect(screen.getByText(/Ready/)).toBeInTheDocument());
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(queueDraft).toHaveBeenCalledWith("draft-1", 1));
    expect(onQueued).toHaveBeenCalledWith(queued);
  });
});

describe("Composer drafts synced from other devices", () => {
  beforeEach(() => { vi.spyOn(mailClient, "getDraft").mockResolvedValue(elsewhere); });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });
  const saved = { ...draft, revision: 3, subject: "Plans", body: "Typed here" };
  const elsewhere = { ...saved, revision: 4, body: "Typed on the laptop" };

  it("follows a newer version when nothing here is unsaved", async () => {
    const onRemoteVersion = vi.fn();
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={saved} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} onRemoteVersion={onRemoteVersion} />);
    act(() => { ref.current!.remoteChanged(saved); });
    act(() => { ref.current!.remoteChanged({ ...saved, revision: 2 }); });
    await act(async () => {});
    expect(onRemoteVersion).not.toHaveBeenCalled();
    act(() => { ref.current!.remoteChanged(elsewhere); });
    await waitFor(() => expect(onRemoteVersion).toHaveBeenCalledWith(elsewhere));
    expect(screen.queryByText(/edited on another device/)).not.toBeInTheDocument();
  });

  it("asks before replacing unsaved edits, and can keep them over the other version", async () => {
    const saveDraft = vi.spyOn(mailClient, "saveDraft")
      .mockRejectedValueOnce(new Error("Draft changed elsewhere. Reopen it before editing."))
      .mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const onRemoteVersion = vi.fn();
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={saved} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} onRemoteVersion={onRemoteVersion} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Plans, revised" } });
    await expect(ref.current!.flush()).rejects.toThrow("changed elsewhere");
    act(() => { ref.current!.remoteChanged(elsewhere); });
    const notice = await screen.findByText("This draft was edited on another device or in another app.");
    expect(onRemoteVersion).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Try Again" })).not.toBeInTheDocument();
    fireEvent.click(within(notice.parentElement!).getByRole("button", { name: "Keep This Version" }));
    await waitFor(() => expect(saveDraft).toHaveBeenLastCalledWith(expect.objectContaining({ revision: 4, subject: "Plans, revised" })));
    expect(screen.queryByText("This draft was edited on another device or in another app.")).not.toBeInTheDocument();
  });

  it("can switch to the other version instead", async () => {
    vi.spyOn(mailClient, "saveDraft").mockRejectedValue(new Error("Draft changed elsewhere. Reopen it before editing."));
    const onRemoteVersion = vi.fn();
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={saved} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} onRemoteVersion={onRemoteVersion} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Mine" } });
    act(() => { ref.current!.remoteChanged(elsewhere); });
    fireEvent.click(await screen.findByRole("button", { name: "Use Other Version" }));
    expect(onRemoteVersion).toHaveBeenCalledWith(elsewhere);
  });

  it("says so when the draft was sent or discarded elsewhere, after checking a fresh list", async () => {
    const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValueOnce([saved]).mockResolvedValue([]);
    const onClose = vi.fn();
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={saved} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={vi.fn()} onRemoteVersion={vi.fn()} />);
    act(() => { ref.current!.remoteChanged(null); });
    await waitFor(() => expect(listDrafts).toHaveBeenCalledTimes(1));
    expect(screen.queryByText(/on another device/)).not.toBeInTheDocument();
    act(() => { ref.current!.remoteChanged(null); });
    fireEvent.click(await screen.findByRole("button", { name: "Close" }));
    expect(screen.getByText(/sent or discarded on another device/)).toBeInTheDocument();
    expect(onClose).toHaveBeenCalled();
  });

  it("asks for a file attached on another device instead of downloading it", async () => {
    const fetchAttachment = vi.spyOn(mailClient, "fetchAttachment");
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const file = { id: "file", name: "plan.pdf", mime: "application/pdf", size: 2048, ready: false, messageId: null, providerId: null };
    render(<Composer draft={{ ...saved, attachments: [file] }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    expect(screen.getByText(/Attached on another device · Attach it again here/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Download" })).not.toBeInTheDocument();
    await act(async () => {});
    expect(fetchAttachment).not.toHaveBeenCalled();
  });

  it("opens a draft written in another app without its unsafe markup", () => {
    const imported = { ...saved, body: "Hello", bodyHtml: '<p onclick="parent.compromised=true">Hello <b>there</b></p><img src="x" onerror="parent.compromised=true"><script>parent.compromised=true</script><iframe src="https://tracker.invalid"></iframe><a href="javascript:alert(1)">link</a>' };
    render(<Composer draft={imported} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    expect(editor).toHaveTextContent("Hello there");
    expect(editor.querySelector("b")).not.toBeNull();
    expect(editor.querySelector("script, iframe, [onclick], [onerror], a[href^='javascript']")).toBeNull();
  });
  it("no longer mentions a device sync size limit", async () => {
    // Drafts now reach other devices through the account's server drafts.
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1, tooLargeToSync: true } as Draft));
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={saved} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Huge" } });
    await act(async () => { await ref.current!.flush(); });
    expect(screen.getByRole("status")).toHaveTextContent(/^Draft saved$/);
  });
  it("asks which version to keep when the draft also changed in another app", async () => {
    const onRemoteVersion = vi.fn();
    const other = { ...saved, revision: 9, body: "Edited on my phone", serverDraft: { state: "saved" as const } };
    const resolve = vi.spyOn(mailClient, "resolveDraftConflict").mockResolvedValue(other);
    render(<Composer draft={{ ...saved, serverDraft: { state: "conflict" } }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} onRemoteVersion={onRemoteVersion} />);
    expect(screen.getByRole("status")).toHaveTextContent("Draft saved · Also changed in another app");
    expect(screen.getByText("This draft was also changed in another app.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Use Other Version" }));
    await waitFor(() => expect(onRemoteVersion).toHaveBeenCalledWith(other));
    expect(resolve).toHaveBeenCalledWith(saved.id, true);
  });
  it("keeps this version and saves it over the other one", async () => {
    const resolve = vi.spyOn(mailClient, "resolveDraftConflict").mockResolvedValue({ ...saved, serverDraft: { state: "pending" } });
    render(<Composer draft={{ ...saved, serverDraft: { state: "conflict" } }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Keep This Version" }));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Saving…"));
    expect(resolve).toHaveBeenCalledWith(saved.id, false);
    expect(screen.queryByText("This draft was also changed in another app.")).not.toBeInTheDocument();
  });
  it.each([
    [{ state: "pending" as const }, "Saving…", null],
    [{ state: "saved" as const }, "Draft saved", null],
    [{ state: "retrying" as const, error: "The server couldn't be reached." }, "Draft saved · Will sync when online", "The server couldn't be reached."],
    [{ state: "failed" as const, error: "Reconnect you@example.com to save this draft to the server." }, "Draft saved · Couldn't sync", "Reconnect you@example.com to save this draft to the server."],
  ])("says where the server copy stands after a save (%o)", async (serverDraft, text, detail) => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1, serverDraft }));
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={saved} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Plans for Friday" } });
    await act(async () => { await ref.current!.flush(); });
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(text);
    if (detail) expect(status).toHaveAttribute("title", detail);
    else expect(status).not.toHaveAttribute("title");
  });
});

describe("Composer Reply Assist", () => {
  const replyDraft: Draft = {
    ...draft,
    mode: "reply",
    sourceId: "source-message",
    threadId: "provider-thread",
    to: "sender@example.com",
    subject: "Project timing",
    body: "\n\nOn Sep 16, Sender wrote:\n> Can we meet Friday?",
  };
  const context = {
    subject: "Project timing",
    messages: [{
      sender: "Sender <sender@example.com>",
      sentAt: "2026-09-16T12:00:00Z",
      bodyText: "Can we meet Friday?",
    }],
  };

  beforeEach(async () => {
    saveWritingProfiles({});
    saveAiProvider("openai");
    saveAiFeatures({ ...DEFAULT_AI_FEATURES, draftAssist: true });
    await setAiApiKey("test-key");
  });

  afterEach(async () => {
    cleanup();
    vi.restoreAllMocks();
    await clearAiApiKey();
    saveAiProvider("none");
    saveAiFeatures(DEFAULT_AI_FEATURES);
    saveWritingProfiles({});
  });

  it.each(["reply", "replyAll"] as const)("groups writing tools with the quote toggle below the %s body", async (mode) => {
    render(<Composer draft={{ ...replyDraft, mode }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} review={{ enabled: true, available: true }} />);
    const tools = await screen.findByRole("group", { name: "Writing tools" });
    const trigger = await within(tools).findByRole("button", { name: "Draft Reply" });
    const review = within(tools).getByRole("button", { name: "Review" });
    const toggle = screen.getByRole("button", { name: "Show Quoted Text" });
    expect(toggle.parentElement).toBe(tools.parentElement);
    expect(screen.getByRole("textbox", { name: "Message Body" }).compareDocumentPosition(toggle) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(tools.closest(".composer-content")).not.toBeNull();
    const quote = screen.getByLabelText("Quoted Text");
    expect(quote).not.toBeVisible();
    fireEvent.click(toggle);
    expect(quote).toBeVisible();
    expect(screen.getByRole("button", { name: "Hide Quoted Text" }).parentElement).toBe(tools.parentElement);
    expect(trigger).toBeEnabled();
    fireEvent.click(review);
    expect(screen.getByRole("region", { name: "Draft Review" })).toBeVisible();
    expect(quote).toBeVisible();
  });

  it("offers Draft Reply once Draft Assist is on, and explains a missing key instead of doing nothing", async () => {
    await clearAiApiKey();
    const replyAssistContext = vi.spyOn(mailClient, "replyAssistContext");
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const trigger = await screen.findByRole("button", { name: /Draft Reply/ });
    expect(trigger.querySelector("svg.lucide-sparkles")).not.toBeNull();
    expect(trigger).toHaveAttribute("title", "Draft a reply with AI (Ctrl+J)");
    expect(trigger.querySelector("kbd")).toBeNull();
    expect(within(screen.getByRole("group", { name: "Writing tools" })).getByRole("button", { name: "Draft Reply" })).toBe(trigger);

    act(() => ref.current?.draftReplyWithAI());
    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    expect(within(assist).getByRole("alert")).toHaveTextContent("Set up an AI provider and API key in AI settings to draft replies with AI.");
    const generate = within(assist).getByRole("button", { name: "Generate Draft" });
    expect(generate).toBeDisabled();
    expect(generate.querySelector("svg.lucide-sparkles")).not.toBeNull();
    expect(replyAssistContext).not.toHaveBeenCalled();
  });

  it("leaves Draft Reply out when no AI provider is chosen", async () => {
    saveAiProvider("none");
    render(<Composer draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    await screen.findByRole("textbox", { name: "Message Body" });
    await act(async () => { await Promise.resolve(); });
    expect(screen.queryByRole("button", { name: /Draft Reply/ })).not.toBeInTheDocument();
  });

  it("shows the exact reviewed context and inserts provider output only as plain text", async () => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const generate = vi.spyOn(mailClient, "generateReply").mockResolvedValue({
      body: '<img src=x onerror="alert(1)">Friday works for me.',
    });
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));

    // Settle the initial asynchronous API-key check before activating the tool.
    await act(async () => {
      render(<Composer draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    });
    fireEvent.click(await screen.findByRole("button", { name: /Draft Reply/ }));

    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    expect(await within(assist).findByText("Project timing")).toBeInTheDocument();
    expect(within(assist).getByText("Can we meet Friday?")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Optional Short Instruction" }), {
      target: { value: "Accept and ask what time." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Generate Draft" }));

    await waitFor(() => expect(generate).toHaveBeenCalledWith(
      context,
      "Accept and ask what time.",
      "openai",
      "gpt-4o",
      null,
      "default",
      undefined,
      replyDraft.id,
    ));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Assist" })).not.toBeInTheDocument());
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    await waitFor(() => expect(editor).toHaveTextContent('<img src=x onerror="alert(1)">Friday works for me.'));
    expect(editor.querySelector("img")).toBeNull();
    expect(screen.getByLabelText("Quoted Text")).toHaveTextContent("Can we meet Friday?");
  });

  it.each([true, false])("previews and sends the account profile snapshot when storage is available: %s", async (storageAvailable) => {
    const profile = { aboutYou: "I run a design studio.", reviewInstructions: "Keep replies warm and brief." };
    if (!storageAvailable) vi.spyOn(Storage.prototype, "setItem").mockImplementationOnce(() => { throw new Error("Storage unavailable"); });
    saveWritingProfiles({
      [replyDraft.account]: profile,
      "other@example.com": { aboutYou: "Private other account", reviewInstructions: "Other instructions" },
    });
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const generate = vi.spyOn(mailClient, "generateReply").mockResolvedValue({ body: "Thanks for the update." });
    await act(async () => {
      render(<Composer draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    });
    fireEvent.click(await screen.findByRole("button", { name: /Draft Reply/ }));
    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    expect(await within(assist).findByText(profile.aboutYou)).toBeVisible();
    expect(within(assist).getByText(profile.reviewInstructions)).toBeVisible();
    expect(within(assist).queryByText("Private other account")).not.toBeInTheDocument();
    expect(generate).not.toHaveBeenCalled();
    // A settings update after preview must not silently send different material.
    act(() => saveWritingProfiles({ [replyDraft.account]: { aboutYou: "Changed profile", reviewInstructions: "" } }));
    fireEvent.click(within(assist).getByRole("button", { name: "Generate Draft" }));
    await waitFor(() => expect(generate).toHaveBeenCalledWith(context, "", "openai", "gpt-4o", null, "default", profile, replyDraft.id));
  });

  it("opens a reply with the quoted source as a citation and saves a quoted text alternative", async () => {
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    const editor = screen.getByRole("textbox", { name: "Message Body" });
    const quoted = screen.getByLabelText("Quoted Text");
    const citation = quoted.querySelector('blockquote[type="cite"]');
    expect(citation).toHaveTextContent("Can we meet Friday?");
    expect(citation?.textContent).not.toContain(">");

    editor.insertBefore(document.createTextNode("Friday works."), editor.firstChild);
    fireEvent.input(editor);

    await waitFor(() => expect(saveDraft).toHaveBeenCalled());
    const saved = saveDraft.mock.calls.at(-1)![0];
    expect(saved.bodyHtml).toContain('<blockquote type="cite"');
    expect(saved.body).toBe("Friday works.\n\nOn Sep 16, Sender wrote:\n> Can we meet Friday?");
  });

  it("inserts selected availability text above the editable quoted reply", async () => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(
      <Composer
        draft={replyDraft}
        accounts={accounts} {...snippetProps}
        onClose={() => {}}
        onQueued={() => {}}
        availabilityText={'Here are some times that work for me:\n\n- Tuesday, September 22, 2026 · 9:00 AM–9:30 AM EDT'}
      />,
    );

    const editor = screen.getByRole("textbox", { name: "Message Body" });
    await waitFor(() => expect(editor).toHaveTextContent("September 22, 2026"));
    expect(editor).not.toHaveTextContent("Can we meet Friday?");
    expect(screen.getByLabelText("Quoted Text")).toHaveTextContent("Can we meet Friday?");
  });

  it("shows a task-derived instruction in Reply Assist without generating automatically", async () => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const generate = vi.spyOn(mailClient, "generateReply");
    render(
      <Composer
        draft={replyDraft}
        accounts={accounts} {...snippetProps}
        onClose={() => {}}
        onQueued={() => {}}
        replyAssistInstruction="Draft a concise follow-up about the launch date."
      />,
    );

    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    expect(within(assist).getByText(/Task-derived instruction:/)).toBeInTheDocument();
    expect(generate).not.toHaveBeenCalled();
  });

  it.each(["Provider unavailable", "The AI model ran out of output space before answering."])("preserves the editable draft when Reply Assist fails: %s", async (failure) => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    vi.spyOn(mailClient, "generateReply").mockRejectedValue(new Error(failure));
    render(
      <Composer
        draft={replyDraft}
        accounts={accounts} {...snippetProps}
        onClose={() => {}}
        onQueued={() => {}}
        replyAssistInstruction="Draft a concise follow-up."
      />,
    );

    fireEvent.click(await screen.findByRole("button", { name: "Generate Draft" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(failure);
    expect(screen.getByLabelText("Quoted Text")).toHaveTextContent("Can we meet Friday?");
  });

  it("requires confirmation before adding a suggestion above existing authored text", async () => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const generate = vi.spyOn(mailClient, "generateReply").mockResolvedValue({ body: "Suggested reply." });
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const existing = { ...replyDraft, body: `My existing words.${replyDraft.body}` };

    render(<Composer draft={existing} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: /Draft Reply/ }));
    await screen.findByText("Can we meet Friday?");
    fireEvent.click(screen.getByRole("button", { name: "Generate Draft" }));

    expect(generate).not.toHaveBeenCalled();
    expect(screen.getByText(/already contains text/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add Anyway" }));

    await waitFor(() => expect(generate).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Assist" })).not.toBeInTheDocument());
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    await waitFor(() => expect(editor).toHaveTextContent("Suggested reply."));
    expect(editor).toHaveTextContent("My existing words.");
  });

  it("opens Reply Assist through the exposed handle, the same way the Mod+J shortcut does", async () => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const ref = createRef<ComposerHandle>();

    render(<Composer ref={ref} draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    await screen.findByRole("button", { name: /Draft Reply/ });

    ref.current?.draftReplyWithAI();

    expect(await screen.findByText("Can we meet Friday?")).toBeInTheDocument();
  });

  it("opens over the composer, focuses the instruction, and restores focus when dismissed", async () => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const { container } = render(<Composer draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const trigger = await screen.findByRole("button", { name: /Draft Reply/ });
    trigger.focus();

    fireEvent.click(trigger);

    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    expect(assist).toHaveAttribute("aria-modal", "true");
    expect(assist).toHaveClass("reply-assist-modal");
    expect(assist.parentElement).toHaveClass("reply-assist-backdrop");
    expect(assist.parentElement?.parentElement).toBe(document.body);
    expect(container).toHaveAttribute("aria-hidden", "true");
    expect(screen.getByRole("textbox", { name: "Optional Short Instruction" })).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });

    expect(screen.queryByRole("dialog", { name: "Reply Assist" })).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Reply Message" })).toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(container).not.toHaveAttribute("aria-hidden");
  });

  it("keeps a dismissed task-opened assist closed until the user opens it again", async () => {
    vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} replyAssistInstruction="Ask for available times." />);

    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    fireEvent.click(within(assist).getByRole("button", { name: "Close" }));

    expect(screen.queryByRole("dialog", { name: "Reply Assist" })).not.toBeInTheDocument();
    ref.current?.draftReplyWithAI();
    expect(await screen.findByRole("dialog", { name: "Reply Assist" })).toBeInTheDocument();
  });

  it("does nothing when Reply Assist is unavailable", async () => {
    saveAiProvider("none");
    const replyAssistContext = vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const ref = createRef<ComposerHandle>();

    render(<Composer ref={ref} draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    ref.current?.draftReplyWithAI();

    expect(screen.queryByText("Reply Assist")).not.toBeInTheDocument();
    expect(replyAssistContext).not.toHaveBeenCalled();
  });

  it("does not reopen or reload Reply Assist when it is already open", async () => {
    const replyAssistContext = vi.spyOn(mailClient, "replyAssistContext").mockResolvedValue(context);
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={replyDraft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    await screen.findByRole("button", { name: /Draft Reply/ });

    act(() => ref.current?.draftReplyWithAI());
    const assist = await screen.findByRole("dialog", { name: "Reply Assist" });
    expect(await within(assist).findByText("Can we meet Friday?")).toBeInTheDocument();
    fireEvent.change(within(assist).getByRole("textbox", { name: "Optional Short Instruction" }), { target: { value: "Keep it short" } });

    act(() => ref.current?.draftReplyWithAI());

    expect(screen.getAllByRole("dialog", { name: "Reply Assist" })).toHaveLength(1);
    expect(within(assist).getByText("Can we meet Friday?")).toBeInTheDocument();
    expect(within(assist).getByRole("textbox", { name: "Optional Short Instruction" })).toHaveValue("Keep it short");
    expect(replyAssistContext).toHaveBeenCalledTimes(1);
  });
});

describe("Composer quoted history", () => {
  const reply: Draft = {
    ...draft,
    mode: "reply",
    sourceId: "source-message",
    to: "sender@example.com",
    subject: "Project timing",
    body: "\n\nOn Sep 16, Sender wrote:\n> Can we meet Friday?",
  };

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("keeps a reply's quoted history out of the body editor, collapsed until shown", () => {
    render(<Composer draft={reply} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const body = screen.getByRole("textbox", { name: "Message Body" });
    const quoted = screen.getByLabelText("Quoted Text");
    const toggle = screen.getByRole("button", { name: "Show Quoted Text" });

    expect(body).toHaveFocus();
    expect(body).toHaveTextContent("");
    expect(body.querySelector("br[data-caret-anchor]")).toBeInTheDocument();
    expect(quoted).not.toBeVisible();
    expect(quoted.querySelector('blockquote[type="cite"]')).toHaveTextContent("Can we meet Friday?");
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).toHaveAttribute("aria-controls", quoted.id);

    fireEvent.click(toggle);
    expect(quoted).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Quoted Text" })).toBe(quoted);
    expect(screen.getByRole("button", { name: "Hide Quoted Text" })).toHaveAttribute("aria-expanded", "true");

    fireEvent.click(screen.getByRole("button", { name: "Hide Quoted Text" }));
    expect(quoted).not.toBeVisible();
  });

  it("saves edits to the shown quoted history after the authored text", async () => {
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    render(<Composer draft={reply} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const body = screen.getByRole("textbox", { name: "Message Body" });
    fireEvent.click(screen.getByRole("button", { name: "Show Quoted Text" }));
    const quoted = screen.getByRole("textbox", { name: "Quoted Text" });

    body.textContent = "Friday works.";
    fireEvent.input(body);
    quoted.querySelector("blockquote")!.textContent = "Can we meet Saturday?";
    fireEvent.input(quoted);

    await waitFor(() => expect(saveDraft).toHaveBeenCalled());
    const saved = saveDraft.mock.calls.at(-1)![0];
    expect(saved.body).toBe("Friday works.\n\nOn Sep 16, Sender wrote:\n> Can we meet Saturday?");
    expect(saved.bodyHtml).toMatch(/^Friday works\.<br><br>On Sep 16, Sender wrote:<blockquote type="cite"/);
  });

  it("shows an explicitly selected quote immediately and keeps focus in the reply body", () => {
    render(<Composer draft={reply} accounts={accounts} {...snippetProps} expandQuotedText onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveFocus();
    expect(screen.getByRole("textbox", { name: "Quoted Text" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Hide Quoted Text" })).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(screen.getByRole("button", { name: "Hide Quoted Text" }));
    expect(screen.getByLabelText("Quoted Text")).not.toBeVisible();
  });

  it("splits a reopened reply draft's saved HTML back into authored text and collapsed history", async () => {
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const reopened: Draft = {
      ...reply,
      body: "Friday works.\n\nOn Sep 16, Sender wrote:\n> Can we meet Friday?",
      bodyHtml: 'Friday <b>works</b>.<br><br>On Sep 16, Sender wrote:<blockquote type="cite">Can we meet Friday?</blockquote>',
    };
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={reopened} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent(/^Friday works\.$/);
    expect(screen.getByLabelText("Quoted Text")).not.toBeVisible();

    fireEvent.input(screen.getByRole("textbox", { name: "Message Body" }));
    await ref.current?.flush();
    expect(saveDraft.mock.calls.at(-1)![0]).toEqual(expect.objectContaining({ body: reopened.body }));
    expect(saveDraft.mock.calls.at(-1)![0].bodyHtml).toMatch(/^Friday <b>works<\/b>\.<br><br>On Sep 16, Sender wrote:<blockquote type="cite"/);
  });

  it("leaves new messages and inline answers in a single body editor", () => {
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.queryByRole("button", { name: "Show Quoted Text" })).toBeNull();
    cleanup();

    const inline: Draft = { ...reply, bodyHtml: 'On Sep 16, Sender wrote:<blockquote type="cite">Can we meet Friday?</blockquote>Yes, Friday.' };
    render(<Composer draft={inline} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.queryByRole("button", { name: "Show Quoted Text" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message Body" })).toHaveTextContent("Can we meet Friday?");
  });
});

describe("Composer recipient autocomplete", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  const contact = {
    email: "jane@example.com",
    displayName: "Jane Doe",
    sentCount: 4,
    receivedCount: 1,
    lastInteractedAt: "2026-03-05T00:00:00Z",
    pinned: false,
  };

  it("ignores outdated autocomplete responses during debounce and after clearing", async () => {
    const old = deferred<typeof contact[]>();
    const current = deferred<typeof contact[]>();
    const suggest = vi.spyOn(mailClient, "listContactSuggestions")
      .mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.change(to, { target: { value: "ja" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(150); });
    fireEvent.change(to, { target: { value: "jo" } });
    await act(async () => { old.resolve([contact]); });
    expect(screen.queryByRole("option", { name: /Jane Doe/ })).not.toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(150); });
    expect(suggest).toHaveBeenCalledTimes(2);
    fireEvent.change(to, { target: { value: "" } });
    await act(async () => { current.resolve([contact]); });
    expect(screen.queryByRole("option", { name: /Jane Doe/ })).not.toBeInTheDocument();
  });

  it("shares visible recipient context across fields, excludes Bcc seeds, and refreshes on account changes", async () => {
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    const initial = { ...draft, to: "Alice <alice@example.com>, ", cc: "carol@example.com, ", bcc: "secret@example.com, " };
    vi.spyOn(mailClient, "setDraftAccount").mockResolvedValue({ ...initial, account: "second@example.com", revision: 1 });
    render(<Composer draft={initial} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const bcc = screen.getByRole("textbox", { name: "Bcc" });
    await act(async () => { bcc.focus(); await vi.advanceTimersByTimeAsync(150); });
    const context = { seeds: ["alice@example.com", "carol@example.com"], excluded: ["alice@example.com", "carol@example.com", "secret@example.com"] };
    expect(lookup).toHaveBeenLastCalledWith("first@example.com", "", 8, context);
    fireEvent.change(screen.getByRole("combobox", { name: "Send From" }), { target: { value: "second@example.com" } });
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Send From" })).toHaveValue("second@example.com"));
    await act(async () => { bcc.focus(); await vi.advanceTimersByTimeAsync(150); });
    expect(lookup).toHaveBeenLastCalledWith("second@example.com", "", 8, context);
  });

  it("keeps a fully typed address searchable until it is committed as a recipient", async () => {
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([contact]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.change(to, { target: { value: "jane@example.com" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(150); });
    expect(lookup).toHaveBeenLastCalledWith("first@example.com", "jane@example.com", 8);
    fireEvent.mouseDown(screen.getByRole("option", { name: /Jane Doe/ }));
    await act(async () => { await vi.advanceTimersByTimeAsync(150); });
    expect(lookup).toHaveBeenLastCalledWith("first@example.com", "", 8, { seeds: ["jane@example.com"], excluded: ["jane@example.com"] });
    expect(screen.getByRole("button", { name: "Remove Jane Doe" })).toBeInTheDocument();
  });

  it("loads contact groups once while a composer remains open", async () => {
    const groups = vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });
    await act(async () => { to.focus(); });
    const subject = screen.getByRole("textbox", { name: "Subject" });
    await act(async () => { subject.focus(); to.focus(); });
    expect(groups).toHaveBeenCalledTimes(1);
  });

  it("suggests a past correspondent from local history and fills the field on selection", async () => {
    const suggest = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([contact]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "ja" } });
    await vi.advanceTimersByTimeAsync(150);
    expect(suggest).toHaveBeenCalledWith("first@example.com", "ja", 8);

    const option = await screen.findByRole("option", { name: /Jane Doe/ });
    fireEvent.mouseDown(option);
    expect(screen.getByRole("button", { name: "Remove Jane Doe" })).toBeInTheDocument();
    expect(to).toHaveValue("");
  });

  const board = {
    id: "group-board",
    name: "Board",
    members: [
      { contactId: "contact:ada", displayName: "Ada Park", email: "ada@home.example", addresses: ["ada@home.example", "ada@work.example"] },
      { contactId: "contact:jane", displayName: "Jane Doe", email: "jane@example.com", addresses: ["jane@example.com"] },
      { contactId: "contact:sam", displayName: null, email: "sam@example.com", addresses: ["sam@example.com"] },
    ],
  };

  it("offers a matching group first and adds each member's primary address as a chip", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([contact]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([board, { id: "empty", name: "Boardgames", members: [] }]);
    const onDraftChange = vi.fn();
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    render(<Composer draft={{ ...draft, to: "Jane Doe <jane@example.com>, " }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} onDraftChange={onDraftChange} />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.focus(to);
    fireEvent.change(to, { target: { value: "boa" } });
    await vi.advanceTimersByTimeAsync(150);

    const options = within(await screen.findByRole("listbox", { name: "To suggestions" })).getAllByRole("option");
    // A group with no members is not offered.
    expect(options[0]).toHaveAccessibleName("Board, group of 3 members");
    expect(screen.queryByRole("option", { name: /Boardgames/ })).not.toBeInTheDocument();
    expect(to).toHaveAttribute("aria-activedescendant", "to-group-0");
    fireEvent.keyDown(to, { key: "Enter" });

    expect(screen.getByRole("button", { name: "Remove Ada Park" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove sam@example.com" })).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Remove Jane Doe" })).toHaveLength(1);
    expect(screen.getByText(/^Added 2 people/)).toHaveTextContent("Added 2 people from Board · 1 already in To");
    expect(screen.getByText(/^Added 2 people/)).toHaveAttribute("role", "status");
    // The note sits under the field's row, not inside it, so it can't push the chips off the label's line.
    expect(screen.getByText(/^Added 2 people/).closest(".recipient-field")).toBeNull();
    expect(to.closest(".recipient-field")?.nextElementSibling).toBe(screen.getByText(/^Added 2 people/));
    expect(onDraftChange).toHaveBeenLastCalledWith(expect.objectContaining({ to: "Jane Doe <jane@example.com>, Ada Park <ada@home.example>, sam@example.com, " }));
    fireEvent.change(to, { target: { value: "x" } });
    expect(screen.queryByText(/^Added 2 people/)).not.toBeInTheDocument();
  });

  it("quotes a group member whose name holds a comma, so the draft saves as one recipient", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([{ id: "eo", name: "EO", members: [
      { contactId: "contact:justin", displayName: "Fischgrund, Justin", email: "justin@example.com", addresses: ["justin@example.com"] },
      { contactId: "contact:kelly", displayName: "Kelly Sjol", email: "kelly@example.com", addresses: ["kelly@example.com"] },
    ] }]);
    const save = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.focus(to);
    fireEvent.change(to, { target: { value: "eo" } });
    await vi.advanceTimersByTimeAsync(150);
    fireEvent.mouseDown(await screen.findByRole("option", { name: /EO, group/ }));
    expect(screen.getByRole("button", { name: "Remove Fischgrund, Justin" })).toBeInTheDocument();
    await act(async () => { await ref.current!.flush(); });
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ to: '"Fischgrund, Justin" <justin@example.com>, Kelly Sjol <kelly@example.com>, ' }));
  });

  it("reads an older draft's unquoted comma as one recipient and saves it quoted", async () => {
    const save = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, to: "Fischgrund, Justin <justin@example.com>, Kelly Sjol <kelly@example.com>, " }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    expect(screen.getByRole("button", { name: "Remove Fischgrund, Justin" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove Fischgrund" })).not.toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "EO All Chapter Event" } });
    await act(async () => { await ref.current!.flush(); });
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ to: '"Fischgrund, Justin" <justin@example.com>, Kelly Sjol <kelly@example.com>, ' }));
  });

  it("moves through group and contact suggestions with the arrow keys", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([{ ...contact, displayName: "Board Chair", email: "chair@example.com" }]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([board]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.focus(to);
    fireEvent.change(to, { target: { value: "board" } });
    await vi.advanceTimersByTimeAsync(150);
    await screen.findByRole("option", { name: /Board Chair/ });
    fireEvent.keyDown(to, { key: "ArrowDown" });
    expect(to).toHaveAttribute("aria-activedescendant", "to-suggestion-0");
    fireEvent.keyDown(to, { key: "Enter" });
    expect(screen.getByRole("button", { name: "Remove Board Chair" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove Ada Park" })).not.toBeInTheDocument();
  });

  it("pins a suggested contact without inserting it into the field", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([contact]);
    const pin = vi.spyOn(mailClient, "pinContact").mockResolvedValue();
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "ja" } });
    await vi.advanceTimersByTimeAsync(150);
    await screen.findByRole("option", { name: /Jane Doe/ });

    fireEvent.click(screen.getByRole("button", { name: "Pin jane@example.com" }));
    expect(pin).toHaveBeenCalledWith("first@example.com", "jane@example.com", "Jane Doe");
    expect(to).toHaveValue("ja");
  });

  it("offers to pin a brand-new address that has no mail history at all", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    const pin = vi.spyOn(mailClient, "pinContact").mockResolvedValue();
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "wife@example.com" } });
    await vi.advanceTimersByTimeAsync(150);

    const option = await screen.findByRole("option", { name: /Pin wife@example.com as a contact/ });
    fireEvent.mouseDown(option);

    expect(pin).toHaveBeenCalledWith("first@example.com", "wife@example.com", null);
    expect(screen.getByRole("button", { name: "Remove wife@example.com" })).toBeInTheDocument();
    expect(to).toHaveValue("");
  });

  it("shows a prefilled reply recipient as a badge immediately, with no mail history query needed", () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    const prefilled = { ...draft, to: "hello@threestrands.local" };
    render(<Composer draft={prefilled} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    expect(screen.getByRole("button", { name: "Remove hello@threestrands.local" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "To" })).toHaveValue("");
  });

  it("removes a recipient badge via its remove button and via Backspace on an empty field", () => {
    const prefilled = { ...draft, to: "a@example.com, b@example.com" };
    render(<Composer draft={prefilled} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);

    fireEvent.click(screen.getByRole("button", { name: "Remove a@example.com" }));
    expect(screen.queryByRole("button", { name: "Remove a@example.com" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove b@example.com" })).toBeInTheDocument();

    fireEvent.keyDown(screen.getByRole("textbox", { name: "To" }), { key: "Backspace" });
    expect(screen.queryByRole("button", { name: "Remove b@example.com" })).not.toBeInTheDocument();
  });

  it("removes a newly added recipient without activating the first recipient's remove button", () => {
    const prefilled = { ...draft, to: "original@example.com" };
    render(<Composer draft={prefilled} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "added@example.com" } });
    fireEvent.keyDown(to, { key: "Enter" });

    // The chip buttons must not be descendants of the input's label. Native
    // label activation would otherwise forward a click to the first button.
    expect(to.closest("label")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Remove added@example.com" }));

    expect(screen.getByRole("button", { name: "Remove original@example.com" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove added@example.com" })).not.toBeInTheDocument();
  });

  it("keeps typed text that isn't an address out of the badges, with a hint until it's edited", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "Jane Doe" } });
    fireEvent.keyDown(to, { key: "," });
    expect(screen.queryByRole("button", { name: "Remove Jane Doe" })).not.toBeInTheDocument();
    expect(to).toHaveValue("Jane Doe");
    expect(to).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent("“Jane Doe” isn't an email address. Choose a contact or type a full address.");

    fireEvent.change(to, { target: { value: "Jane Doe <jane@example.com>" } });
    expect(to).not.toHaveAttribute("aria-invalid");
    fireEvent.keyDown(to, { key: "Enter" });
    expect(screen.getByRole("button", { name: "Remove Jane Doe" })).toBeInTheDocument();
    expect(to).toHaveValue("");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    // Leaving the field keeps what was typed.
    fireEvent.change(to, { target: { value: "bob" } });
    fireEvent.blur(to);
    expect(to).toHaveValue("bob");
    expect(screen.getByRole("alert")).toHaveTextContent("“bob” isn't an email address.");
  });

  it("adds the addresses in a pasted list and leaves the rest to fix", () => {
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.paste(to, { clipboardData: { getData: () => "a@example.com, bob\nc@example.com" } });
    expect(screen.getByRole("button", { name: "Remove a@example.com" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove c@example.com" })).toBeInTheDocument();
    expect(to).toHaveValue("bob");
    expect(screen.getByRole("alert")).toHaveTextContent("“bob” isn't an email address.");
  });

  it("won't send or schedule while a recipient isn't an address, and points at the field", async () => {
    const queue = vi.spyOn(mailClient, "queueDraft");
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    // A saved draft's malformed badge and leftover text, as they come back.
    render(<Composer draft={{ ...draft, to: "a@example.com", cc: "bob, c@example.com" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const cc = screen.getByRole("textbox", { name: "Cc" });
    expect(screen.getByText("bob").closest(".recipient-chip")).toHaveClass("invalid");
    expect(screen.getByText("a@example.com").closest(".recipient-chip")).not.toHaveClass("invalid");
    expect(screen.getByRole("alert")).toHaveTextContent("“bob” isn't an email address. Remove it or type a full address.");

    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(cc).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Send Later…" }));
    expect(screen.queryByRole("dialog", { name: "Send Later" })).not.toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    expect(queue).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Remove bob" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Send Later…" }));
    expect(screen.getByRole("dialog", { name: "Send Later" })).toBeInTheDocument();
  });

  it("allows frontend badge drops in the desktop webview", () => {
    const config = JSON.parse(readFileSync(resolve("src-tauri/tauri.conf.json"), "utf8"));
    expect(config.app.windows.every((window: { dragDropEnabled?: boolean }) => window.dragDropEnabled === false)).toBe(true);
  });

  it.each([
    ["to", "cc"], ["to", "bcc"], ["cc", "to"],
    ["cc", "bcc"], ["bcc", "to"], ["bcc", "cc"],
  ] as const)("moves a badge from %s to %s through the label or input without losing other recipients", (from, to) => {
    const labels = { to: "To", cc: "Cc", bcc: "Bcc" };
    const prefilled = { ...draft, to: "", cc: "", bcc: "", [from]: '"Doe, Jane" <jane@example.com>, keep@example.com', [to]: "existing@example.com" };
    render(<Composer draft={prefilled} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "To" }));
    const source = screen.getByRole("textbox", { name: labels[from] }).closest(".compose-field") as HTMLElement;
    const destination = screen.getByRole("textbox", { name: labels[to] }).closest(".compose-field") as HTMLElement;
    const store = new Map<string, string>();
    const dataTransfer = {
      setData: (type: string, val: string) => store.set(type, val),
      getData: (type: string) => store.get(type) ?? "",
      dropEffect: "move", effectAllowed: "move",
    };
    for (const target of [destination.firstElementChild!, within(destination).getByRole("textbox")]) {
      const chip = within(source).getByRole("button", { name: "Remove Doe, Jane" }).closest(".recipient-chip")!;
      fireEvent.change(within(destination).getByRole("textbox"), { target: { value: "unfinished" } });
      fireEvent.dragStart(chip, { dataTransfer });
      fireEvent.dragOver(target, { dataTransfer });
      expect(destination).not.toHaveClass("drag-over");
      fireEvent.dragEnter(target, { dataTransfer });
      expect(destination).toHaveClass("drag-over");
      fireEvent.drop(target, { dataTransfer });
      fireEvent.dragEnd(chip, { dataTransfer });
      expect(destination).not.toHaveClass("drag-over");
      expect(within(source).queryByRole("button", { name: "Remove Doe, Jane" })).not.toBeInTheDocument();
      expect(within(source).getByRole("button", { name: "Remove keep@example.com" })).toBeInTheDocument();
      expect(within(destination).getByRole("button", { name: "Remove Doe, Jane" })).toBeInTheDocument();
      expect(within(destination).getByRole("button", { name: "Remove existing@example.com" })).toBeInTheDocument();
      expect(within(destination).getByRole("textbox")).toHaveValue("unfinished");
      // Move back to exercise the second target with the same badge.
      const moved = within(destination).getByRole("button", { name: "Remove Doe, Jane" }).closest(".recipient-chip")!;
      fireEvent.dragStart(moved, { dataTransfer });
      fireEvent.drop(source, { dataTransfer });
      fireEvent.dragEnd(moved, { dataTransfer });
    }
  });

  describe("recipient badge selection and clipboard", () => {
    function renderRecipients(to: string) {
      render(<Composer draft={{ ...draft, to, cc: "", bcc: "" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
      fireEvent.click(screen.getByRole("button", { name: "To" }));
      return { to: screen.getByRole("textbox", { name: "To" }), bcc: screen.getByRole("textbox", { name: "Bcc" }) };
    }
    const fieldOf = (input: HTMLElement) => input.closest(".compose-field") as HTMLElement;
    const badge = (input: HTMLElement, name: string) => within(fieldOf(input)).getByRole("button", { name: `Remove ${name}` }).closest(".recipient-chip")!;
    const hasBadge = (input: HTMLElement, name: string) => within(fieldOf(input)).queryByRole("button", { name: `Remove ${name}` }) !== null;
    function clipboardEventData() {
      const store = new Map<string, string>();
      return {
        store,
        clipboardData: {
          setData: (type: string, value: string) => store.set(type, value),
          // jsdom does not alias "text" to "text/plain" the way browsers do.
          getData: (type: string) => store.get(type) ?? store.get(type === "text" ? "text/plain" : type) ?? "",
        },
      };
    }
    function mockSystemClipboard() {
      const writeText = vi.fn(async (_text: string) => {});
      Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
      return writeText;
    }
    afterEach(() => {
      Reflect.deleteProperty(navigator, "clipboard");
    });

    it("cuts selected badges from the Edit menu and pastes them into another field", () => {
      const { to, bcc } = renderRecipients("Ann <ann@example.com>, bob@example.com, keep@example.com");
      fireEvent.click(badge(to, "Ann"));
      fireEvent.click(badge(to, "bob@example.com"), { metaKey: true });
      expect(screen.getByText("2 recipients selected in To")).toBeInTheDocument();

      const { store, clipboardData } = clipboardEventData();
      fireEvent.cut(to, { clipboardData });
      expect(store.get("text/plain")).toBe("Ann <ann@example.com>, bob@example.com");
      expect(hasBadge(to, "Ann")).toBe(false);
      expect(hasBadge(to, "bob@example.com")).toBe(false);
      expect(hasBadge(to, "keep@example.com")).toBe(true);

      fireEvent.paste(bcc, { clipboardData });
      expect(hasBadge(bcc, "Ann")).toBe(true);
      expect(hasBadge(bcc, "bob@example.com")).toBe(true);
    });

    it("copies and cuts with the keyboard shortcuts, removing cut badges only after the clipboard write", async () => {
      const writeText = mockSystemClipboard();
      const { to, bcc } = renderRecipients("a@example.com, b@example.com");
      expect(fireEvent.keyDown(to, { key: "a", metaKey: true })).toBe(false);
      expect(screen.getByText("2 recipients selected in To")).toBeInTheDocument();

      expect(fireEvent.keyDown(to, { key: "c", metaKey: true })).toBe(false);
      expect(writeText).toHaveBeenLastCalledWith("a@example.com, b@example.com");
      await act(async () => {});
      expect(hasBadge(to, "a@example.com")).toBe(true);

      fireEvent.click(badge(to, "a@example.com"));
      expect(fireEvent.keyDown(to, { key: "x", ctrlKey: true })).toBe(false);
      expect(writeText).toHaveBeenLastCalledWith("a@example.com");
      await act(async () => {});
      expect(hasBadge(to, "a@example.com")).toBe(false);
      expect(hasBadge(to, "b@example.com")).toBe(true);

      const { clipboardData } = clipboardEventData();
      clipboardData.setData("text/plain", "a@example.com");
      fireEvent.paste(bcc, { clipboardData });
      expect(hasBadge(bcc, "a@example.com")).toBe(true);
      expect(bcc).toHaveValue("");
    });

    it("keeps the badges when the clipboard write fails", async () => {
      const writeText = mockSystemClipboard();
      writeText.mockRejectedValueOnce(new Error("denied"));
      vi.spyOn(console, "error").mockImplementation(() => {});
      vi.spyOn(console, "warn").mockImplementation(() => {});
      const { to } = renderRecipients("a@example.com, b@example.com");
      fireEvent.click(badge(to, "a@example.com"));
      fireEvent.keyDown(to, { key: "x", metaKey: true });
      await act(async () => {});
      expect(hasBadge(to, "a@example.com")).toBe(true);
    });

    it("leaves copy and cut to the input when it has text selected", () => {
      const writeText = mockSystemClipboard();
      const { to } = renderRecipients("a@example.com, ");
      fireEvent.click(badge(to, "a@example.com"));
      fireEvent.change(to, { target: { value: "typed" } });
      fireEvent.click(badge(to, "a@example.com"));
      (to as HTMLInputElement).setSelectionRange(0, 5);
      const { store, clipboardData } = clipboardEventData();
      expect(fireEvent.keyDown(to, { key: "c", metaKey: true })).toBe(true);
      expect(fireEvent.copy(to, { clipboardData })).toBe(true);
      expect(fireEvent.cut(to, { clipboardData })).toBe(true);
      expect(writeText).not.toHaveBeenCalled();
      expect(store.size).toBe(0);
      expect(hasBadge(to, "a@example.com")).toBe(true);
    });

    it("selects badges with the arrow keys and Shift-click, deletes the selection, and clears it with Escape", () => {
      const { to } = renderRecipients("a@example.com, b@example.com, c@example.com");
      fireEvent.keyDown(to, { key: "ArrowLeft" });
      expect(screen.getByText("c@example.com selected in To")).toBeInTheDocument();
      fireEvent.keyDown(to, { key: "ArrowLeft" });
      expect(screen.getByText("b@example.com selected in To")).toBeInTheDocument();
      fireEvent.keyDown(to, { key: "ArrowLeft", shiftKey: true });
      expect(screen.getByText("2 recipients selected in To")).toBeInTheDocument();
      fireEvent.keyDown(to, { key: "Escape" });
      expect(screen.queryByText(/selected in To/)).not.toBeInTheDocument();

      fireEvent.click(badge(to, "a@example.com"));
      fireEvent.click(badge(to, "c@example.com"), { shiftKey: true });
      expect(screen.getByText("3 recipients selected in To")).toBeInTheDocument();
      fireEvent.click(badge(to, "c@example.com"));
      fireEvent.keyDown(to, { key: "ArrowRight" });
      expect(screen.queryByText(/selected in To/)).not.toBeInTheDocument();

      fireEvent.click(badge(to, "a@example.com"));
      fireEvent.click(badge(to, "b@example.com"), { metaKey: true });
      fireEvent.keyDown(to, { key: "Delete" });
      expect(hasBadge(to, "a@example.com")).toBe(false);
      expect(hasBadge(to, "b@example.com")).toBe(false);
      expect(hasBadge(to, "c@example.com")).toBe(true);
      fireEvent.click(badge(to, "c@example.com"));
      fireEvent.keyDown(to, { key: "Backspace" });
      expect(hasBadge(to, "c@example.com")).toBe(false);
    });

    it("clears the selection on blur, except while a badge is being clicked, without opening suggestions", async () => {
      const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
      const { to } = renderRecipients("a@example.com, b@example.com");
      act(() => to.blur());
      // Let any lookup from the composer's initial focus settle first.
      await act(async () => { vi.advanceTimersByTime(300); });
      lookup.mockClear();
      fireEvent.click(badge(to, "a@example.com"));
      expect(to).toHaveFocus();
      // A real press blurs the input before the click lands.
      fireEvent.mouseDown(badge(to, "b@example.com"));
      act(() => to.blur());
      fireEvent.click(badge(to, "b@example.com"), { metaKey: true });
      fireEvent.mouseUp(window);
      expect(screen.getByText("2 recipients selected in To")).toBeInTheDocument();
      await act(async () => { vi.advanceTimersByTime(300); });
      expect(lookup).not.toHaveBeenCalled();

      act(() => to.blur());
      expect(screen.queryByText(/selected in To/)).not.toBeInTheDocument();
      // Ordinary focus still looks up suggestions.
      act(() => to.focus());
      await act(async () => { vi.advanceTimersByTime(300); });
      expect(lookup).toHaveBeenCalled();
    });

    it("drags every selected badge together", () => {
      const { to, bcc } = renderRecipients("a@example.com, b@example.com, c@example.com");
      fireEvent.click(badge(to, "a@example.com"));
      fireEvent.click(badge(to, "c@example.com"), { metaKey: true });
      const store = new Map<string, string>();
      const dataTransfer = {
        setData: (type: string, val: string) => store.set(type, val),
        getData: (type: string) => store.get(type) ?? "",
        dropEffect: "move", effectAllowed: "move",
      };
      const dragged = badge(to, "c@example.com");
      fireEvent.dragStart(dragged, { dataTransfer });
      expect(store.get("text/plain")).toBe("a@example.com, c@example.com");
      fireEvent.drop(fieldOf(bcc), { dataTransfer });
      fireEvent.dragEnd(dragged, { dataTransfer });
      expect(hasBadge(bcc, "a@example.com")).toBe(true);
      expect(hasBadge(bcc, "c@example.com")).toBe(true);
      expect(hasBadge(to, "a@example.com")).toBe(false);
      expect(hasBadge(to, "b@example.com")).toBe(true);
      expect(hasBadge(to, "c@example.com")).toBe(false);
    });

    it("pastes at the caret, replacing selected text, and leaves a paste inside a word to the input", () => {
      const { to } = renderRecipients("");
      fireEvent.change(to, { target: { value: "old@example.com" } });
      (to as HTMLInputElement).setSelectionRange(0, "old@example.com".length);
      const replace = clipboardEventData();
      replace.clipboardData.setData("text/plain", "new@example.com");
      expect(fireEvent.paste(to, { clipboardData: replace.clipboardData })).toBe(false);
      expect(hasBadge(to, "new@example.com")).toBe(true);
      expect(hasBadge(to, "old@example.com")).toBe(false);
      expect(to).toHaveValue("");

      fireEvent.change(to, { target: { value: "foo" } });
      const inside = clipboardEventData();
      inside.clipboardData.setData("text/plain", "bob@example.com");
      expect(fireEvent.paste(to, { clipboardData: inside.clipboardData })).toBe(true);
      expect(hasBadge(to, "foobob@example.com")).toBe(false);
      expect(to).toHaveValue("foo");

      fireEvent.change(to, { target: { value: "Jane  tail" } });
      (to as HTMLInputElement).setSelectionRange(5, 5);
      const between = clipboardEventData();
      between.clipboardData.setData("text/plain", "<jane@example.com>, x@example.com");
      fireEvent.paste(to, { clipboardData: between.clipboardData });
      expect(hasBadge(to, "Jane")).toBe(true);
      expect(hasBadge(to, "x@example.com")).toBe(true);
      expect(to).toHaveValue("tail");
    });
  });

  it("leaves a cancelled or same-field drag in place and deduplicates a destination address", () => {
    render(<Composer draft={{ ...draft, to: "Jane <jane@example.com>", cc: "JANE@example.com" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const source = screen.getByRole("textbox", { name: "To" }).closest(".compose-field") as HTMLElement;
    const destination = screen.getByRole("textbox", { name: "Cc" }).closest(".compose-field") as HTMLElement;
    const chip = within(source).getByRole("button", { name: "Remove Jane" }).closest(".recipient-chip")!;
    const store = new Map<string, string>();
    const dataTransfer = {
      setData: (type: string, val: string) => store.set(type, val),
      getData: (type: string) => store.get(type) ?? "",
    };
    fireEvent.dragStart(chip, { dataTransfer });
    fireEvent.drop(source, { dataTransfer });
    fireEvent.dragEnd(chip, { dataTransfer });
    expect(within(source).getByRole("button", { name: "Remove Jane" })).toBeInTheDocument();
    fireEvent.dragStart(chip, { dataTransfer });
    fireEvent.dragEnd(chip, { dataTransfer });
    fireEvent.drop(destination, { dataTransfer });
    expect(within(source).getByRole("button", { name: "Remove Jane" })).toBeInTheDocument();
    for (const malformed of ["not json", "null", '{"email":42}', '{"email":"jane@example.com","displayName":42}']) {
      fireEvent.dragStart(chip, { dataTransfer });
      store.set("application/x-threestrands-recipient", malformed);
      fireEvent.drop(destination, { dataTransfer });
      fireEvent.dragEnd(chip, { dataTransfer });
      expect(within(source).getByRole("button", { name: "Remove Jane" })).toBeInTheDocument();
    }
    fireEvent.dragStart(chip, { dataTransfer });
    fireEvent.drop(destination, { dataTransfer });
    fireEvent.dragEnd(chip, { dataTransfer });
    expect(within(source).queryByRole("button", { name: "Remove Jane" })).not.toBeInTheDocument();
    expect(destination.querySelectorAll(".recipient-chip")).toHaveLength(1);
  });
});

describe("Composer context panel actions", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it.each([false, true])("inserts and saves a snippet at the selection after its picker takes focus (quoted=%s)", async (quoted) => {
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const ref = createRef<ComposerHandle>();
    const initial: Draft = { ...draft, mode: "reply", to: "Ann <ann@example.com>", bodyHtml: 'Hello world<br><br>On Monday, Sender wrote:<blockquote type="cite">Quoted words</blockquote>' };
    render(<Composer ref={ref} draft={initial} accounts={accounts} {...snippetProps} snippets={[{ id: "greeting", name: "Greeting", body: "<b>{first_name}</b>", createdAt: "2026-01-01" }]} onClose={() => {}} onQueued={() => {}} />);
    if (quoted) fireEvent.click(screen.getByRole("button", { name: "Show Quoted Text" }));
    const editor = screen.getByRole("textbox", { name: quoted ? "Quoted Text" : "Message Body" });
    editor.focus();
    const text = quoted ? editor.querySelector("blockquote")!.firstChild! : editor.firstChild!;
    const range = document.createRange();
    range.setStart(text, 0);
    range.setEnd(text, quoted ? 6 : 5);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(range);
    fireEvent.keyDown(editor, { key: ";", ctrlKey: true });
    expect(screen.getByRole("combobox", { name: "Find or Create a Snippet" })).toHaveFocus();
    fireEvent.click(screen.getByRole("option", { name: /Greeting/ }));
    expect(screen.queryByRole("dialog", { name: "Insert Snippet" })).toBeNull();
    expect(editor).toHaveFocus();
    expect(editor.querySelector("b")).toHaveTextContent("Ann");
    expect(editor).toHaveTextContent(quoted ? "Ann words" : "Ann world");
    await act(async () => { await ref.current!.flush(); });
    const savedBody = document.createElement("div");
    savedBody.innerHTML = saveDraft.mock.calls.at(-1)![0].bodyHtml!;
    const quote = savedBody.querySelector('blockquote[type="cite"]')!;
    expect(quote.innerHTML).toBe(quoted ? "<b>Ann</b> words" : "Quoted words");
    quote.remove();
    expect(savedBody.innerHTML).toBe(`${quoted ? "Hello world" : "<b>Ann</b> world"}<br><br>On Monday, Sender wrote:`);
  });

  it("inserts a hostile recipient name as text, not markup", () => {
    const name = "<img/src=x/onerror=alert(1)>";
    const initial: Draft = { ...draft, to: `"${name}" <ann@example.com>`, bodyHtml: "Hello" };
    render(<Composer draft={initial} accounts={accounts} {...snippetProps} snippets={[{ id: "greeting", name: "Greeting", body: "<b>{first_name}</b>", createdAt: "2026-01-01" }]} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });
    editor.focus();
    fireEvent.keyDown(editor, { key: ";", ctrlKey: true });
    fireEvent.click(screen.getByRole("option", { name: /Greeting/ }));
    expect(editor.querySelector("b")).toHaveTextContent(name);
    expect(editor.querySelector("img")).toBeNull();
    expect(editor.querySelectorAll("*:not(b, br, div, p)")).toHaveLength(0);
  });

  it("reports recipient edits as they happen and body text at autosave", async () => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const onDraftChange = vi.fn();
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} onDraftChange={onDraftChange} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Lunch" } });
    expect(onDraftChange).toHaveBeenLastCalledWith(expect.objectContaining({ subject: "Lunch" }));

    const editor = screen.getByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "See you there";
    fireEvent.input(editor);
    await waitFor(() => expect(onDraftChange).toHaveBeenLastCalledWith(expect.objectContaining({ body: "See you there" })));
  });

  it("moves the named addresses from To and Cc to Bcc", async () => {
    const onDraftChange = vi.fn();
    const ref = createRef<ComposerHandle>();
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    render(<Composer ref={ref} draft={{ ...draft, to: "Ann <ann@example.com>, bob@example.com, ", cc: "cy@example.com", bcc: "" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} onDraftChange={onDraftChange} />);
    act(() => ref.current!.moveRecipientsToBcc(["ANN@example.com", "cy@example.com"]));
    expect(onDraftChange).toHaveBeenLastCalledWith(expect.objectContaining({ to: "bob@example.com", cc: "", bcc: "Ann <ann@example.com>, cy@example.com" }));
    expect(screen.getByRole("textbox", { name: "Bcc" })).toBeInTheDocument();
  });

  it("swaps one recipient for another and leaves the rest", async () => {
    const onDraftChange = vi.fn();
    const ref = createRef<ComposerHandle>();
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    render(<Composer ref={ref} draft={{ ...draft, to: "Ann <ann@example.com>, jonh@example.com, " }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} onDraftChange={onDraftChange} />);
    act(() => ref.current!.replaceRecipient("JONH@example.com", "John <john@example.com>"));
    expect(onDraftChange).toHaveBeenLastCalledWith(expect.objectContaining({ to: "Ann <ann@example.com>, John <john@example.com>" }));
    expect(screen.getByText("John")).toBeInTheDocument();
  });

  it("returns focus and inserts text where the caret was before the body lost focus, else at the top", () => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    const ref = createRef<ComposerHandle>();
    render(<Composer ref={ref} draft={{ ...draft, body: "Hi Ann,\nBest, Me" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const editor = screen.getByRole("textbox", { name: "Message Body" });

    act(() => ref.current!.insertText("Top line"));
    expect(editor.textContent?.startsWith("Top line")).toBe(true);

    // Put the caret after "Hi Ann," and leave the body.
    const walker = document.createTreeWalker(editor, NodeFilter.SHOW_TEXT);
    let greeting: Node | null = walker.nextNode();
    while (greeting && !greeting.textContent?.includes("Hi Ann,")) greeting = walker.nextNode();
    const caret = document.createRange();
    caret.setStart(greeting!, greeting!.textContent!.indexOf("Hi Ann,") + "Hi Ann,".length);
    caret.collapse(true);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(caret);
    fireEvent.blur(editor);

    act(() => ref.current!.focusBody());
    expect(editor).toHaveFocus();
    expect(window.getSelection()!.getRangeAt(0).startContainer).toBe(greeting);
    expect(window.getSelection()!.getRangeAt(0).startOffset).toBe(greeting!.textContent!.indexOf("Hi Ann,") + "Hi Ann,".length);

    act(() => ref.current!.insertText("Here are some times"));
    const text = editor.textContent ?? "";
    expect(text.indexOf("Hi Ann,")).toBeLessThan(text.indexOf("Here are some times"));
    expect(text.indexOf("Here are some times")).toBeLessThan(text.indexOf("Best, Me"));
  });
});


describe("Composer send options", () => {
  afterEach(() => {cleanup();vi.restoreAllMocks();});
  it("keeps secondary delivery actions in a keyboard-accessible menu and restores focus on Escape", () => {
    const onClose = vi.fn();
    const onSendAndArchive = vi.fn();
    render(<Composer draft={{ ...draft, mode: "reply" }} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={vi.fn()} onSendAndArchive={onSendAndArchive} />);
    const trigger = screen.getByRole("button", { name: "Send Options" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Send Later" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send" })).toHaveTextContent("Send Ctrl+Enter");
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    const later = screen.getByRole("menuitem", { name: "Send Later…" });
    const archive = screen.getByRole("menuitem", { name: "Send & Archive" });
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(later).toHaveFocus();
    expect(later).toHaveTextContent("Ctrl+Shift+L");
    expect(archive).toHaveTextContent("Ctrl+Shift+Enter");
    fireEvent.keyDown(later, { key: "ArrowDown" });
    expect(archive).toHaveFocus();
    fireEvent.keyDown(archive, { key: "Home" });
    expect(later).toHaveFocus();
    fireEvent.keyDown(later, { key: "ArrowUp" });
    expect(archive).toHaveFocus();
    fireEvent.keyDown(archive, { key: "Escape" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("menuitem", { name: "Send & Archive" }));
    expect(onSendAndArchive).toHaveBeenCalledOnce();
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("offers only scheduling when archive is unavailable and dismisses on outside clicks or focus leaving", () => {
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    const trigger = screen.getByRole("button", { name: "Send Options" });
    fireEvent.click(trigger);
    expect(screen.getAllByRole("menuitem")).toHaveLength(1);
    fireEvent.pointerDown(screen.getByRole("textbox", { name: "Subject" }));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    fireEvent.click(trigger);
    act(() => { screen.getByRole("textbox", { name: "Message Body" }).focus(); });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    fireEvent.click(trigger);
    fireEvent.keyDown(screen.getByRole("menuitem"), { key: "Tab" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it.each([false, true])("honors shifted send from the menu with metaKey=%s without activating scheduling", async (metaKey) => {
    const archive = vi.fn();
    const schedule = vi.spyOn(mailClient, "schedulingInfo");
    render(<Composer draft={{ ...draft, mode: "reply" }} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} onSendAndArchive={archive} />);
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Send Later…" }), { key: "Enter", metaKey, ctrlKey: !metaKey, shiftKey: true });
    expect(archive).toHaveBeenCalledOnce();
    expect(schedule).not.toHaveBeenCalled();
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("sends normally from a focused menu item without opening scheduling", async () => {
    const queue = vi.spyOn(mailClient, "queueDraft").mockResolvedValue({ id: "queued", draft, state: "undo_pending", deadline: 10000, error: null });
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Send Later…" }), { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(queue).toHaveBeenCalledWith("draft-1", 0));
    expect(screen.queryByRole("dialog", { name: "Send Later" })).not.toBeInTheDocument();
  });

  it("disables sending and its options while the draft is being saved for delivery", async () => {
    const pending = deferred<Draft>();
    vi.spyOn(mailClient, "saveDraft").mockImplementation(() => pending.promise);
    vi.spyOn(mailClient, "queueDraft").mockResolvedValue({ id: "queued", draft, state: "undo_pending", deadline: 10000, error: null });
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={vi.fn()} onQueued={vi.fn()} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Sending" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Send Options" })).toBeDisabled();
    await act(async () => { pending.resolve({ ...draft, subject: "Sending", revision: 1 }); });
  });

  it("flushes edited content before scheduling and closes only after durable queueing",async () => {
    vi.spyOn(mailClient,"schedulingInfo").mockResolvedValue({deviceName:"MacBook",sharing:true});
    vi.spyOn(mailClient,"scheduleChoices").mockResolvedValue([{scheduledAt:Date.now()+3600000,offsetSeconds:0}]);
    const save=vi.spyOn(mailClient,"saveDraft").mockImplementation(async (next) => ({...next,revision:next.revision+1}));
    const queued:OutboxItem={id:"scheduled",draft,state:"scheduled",deadline:Date.now()+3600000,error:null};
    const schedule=vi.spyOn(mailClient,"scheduleDraft").mockResolvedValue(queued);
    const immediate=vi.spyOn(mailClient,"queueDraft");const onQueued=vi.fn(),onClose=vi.fn();
    render(<Composer draft={{...draft,to:"client@example.com"}} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={onQueued}/>);
    fireEvent.change(screen.getByRole("textbox",{name:"Subject"}),{target:{value:"Saved before scheduling"}});
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Send Later…" }));
    const dialog=screen.getByRole("dialog",{name:"Send Later"});
    await waitFor(() => expect(within(dialog).getByRole("button",{name:"Send Later"})).toBeEnabled());
    expect(within(dialog).getByText(/Recipients, message bodies, and attachments stay/)).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button",{name:"Send Later"}));
    await waitFor(() => expect(onQueued).toHaveBeenCalledWith(queued));
    expect(save.mock.calls.at(-1)?.[0].subject).toBe("Saved before scheduling");expect(schedule.mock.calls[0][1]).toBe(1);expect(immediate).not.toHaveBeenCalled();expect(onClose).not.toHaveBeenCalled();
  });
  it("requires an explicit offset for repeated times and Escape keeps the composer open",async () => {
    vi.spyOn(mailClient,"schedulingInfo").mockResolvedValue({deviceName:"Desktop",sharing:false});
    vi.spyOn(mailClient,"scheduleChoices").mockResolvedValue([{scheduledAt:Date.now()+3600000,offsetSeconds:-14400},{scheduledAt:Date.now()+7200000,offsetSeconds:-18000}]);
    const close=vi.fn();render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={close} onQueued={vi.fn()}/>);
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Send Later…" }));
    await waitFor(() => expect(screen.getByRole("combobox",{name:"UTC Offset"})).toBeInTheDocument());
    expect(screen.getByRole("button",{name:"Send Later"})).toBeDisabled();
    fireEvent.change(screen.getByRole("combobox",{name:"UTC Offset"}),{target:{value:"-18000"}});
    expect(screen.getByRole("button",{name:"Send Later"})).toBeEnabled();
    fireEvent.keyDown(window,{key:"Escape"});
    await waitFor(() => expect(screen.queryByRole("dialog",{name:"Send Later"})).not.toBeInTheDocument());expect(close).not.toHaveBeenCalled();expect(screen.getByRole("dialog",{name:"New Message"})).toBeInTheDocument();
  });
});

describe("Composer send, discard and schedule failures", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });
  const ready = { ...draft, to: "client@example.com", subject: "Quarterly numbers" };

  it("keeps the draft open with its content and shows an error when sending fails", async () => {
    vi.spyOn(mailClient, "queueDraft").mockRejectedValue(new Error("Outbox is unavailable"));
    const onClose = vi.fn(), onQueued = vi.fn();
    render(<Composer draft={ready} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={onQueued} />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Outbox is unavailable");
    expect(onQueued).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "New Message" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Subject" })).toHaveValue("Quarterly numbers");
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  });

  it("discards the draft and closes", async () => {
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue(undefined as never);
    const onClose = vi.fn();
    render(<Composer draft={ready} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Discard Draft" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(discard).toHaveBeenCalledWith("draft-1");
  });

  it("keeps the draft open and says so when discarding fails", async () => {
    vi.spyOn(mailClient, "discardDraft").mockRejectedValue(new Error("Could not delete the draft"));
    const onClose = vi.fn();
    render(<Composer draft={ready} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Discard Draft" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not delete the draft");
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Subject" })).toHaveValue("Quarterly numbers");
  });

  it("keeps the draft and the picker open and shows the error when scheduling fails", async () => {
    vi.spyOn(mailClient, "schedulingInfo").mockResolvedValue({ deviceName: "MacBook", sharing: false });
    vi.spyOn(mailClient, "scheduleChoices").mockResolvedValue([{ scheduledAt: Date.now() + 3600000, offsetSeconds: 0 }]);
    vi.spyOn(mailClient, "scheduleDraft").mockRejectedValue(new Error("Could not schedule"));
    const onClose = vi.fn(), onQueued = vi.fn();
    render(<Composer draft={ready} accounts={accounts} {...snippetProps} onClose={onClose} onQueued={onQueued} />);
    fireEvent.click(screen.getByRole("button", { name: "Send Options" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Send Later…" }));
    const dialog = screen.getByRole("dialog", { name: "Send Later" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Send Later" })).toBeEnabled());
    fireEvent.click(within(dialog).getByRole("button", { name: "Send Later" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Could not schedule");
    expect(onQueued).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(within(dialog).getByRole("button", { name: "Send Later" })).toBeEnabled();
    expect(screen.getByRole("textbox", { name: "Subject", hidden: true })).toHaveValue("Quarterly numbers");
  });
});

describe("Composer sending-address picker", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  const imapAccounts: Account[] = ["me@proton.me"].map((email) => ({
    email,
    displayName: null,
    color: "#6D4AFF",
    status: "connected",
    provider: "imap",
    labelModel: "imapLabelFolders",
    sortOrder: 0,
    connectedAt: "2026-01-01T00:00:00Z",
    lastSyncedAt: null,
    onThisDevice: true,
  }));
  const imapDraft: Draft = { ...draft, account: "me@proton.me" };
  const twoIdentities = [
    { address: "me@proton.me" },
    { address: "work@proton.me", displayName: "Work" },
  ];

  it("hides the picker when the account has a single identity", async () => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: "me@proton.me" }]);
    render(<Composer draft={imapDraft} accounts={imapAccounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    await waitFor(() => expect(mailClient.listIdentities).toHaveBeenCalledWith("me@proton.me"));
    expect(screen.queryByRole("combobox", { name: "Send From" })).not.toBeInTheDocument();
  });

  it.each(["new", "reply"] as const)("shows the picker with several identities (%s mode) and sets from", async (mode) => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue(twoIdentities);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const setDraftFrom = vi.spyOn(mailClient, "setDraftFrom").mockResolvedValue({ ...imapDraft, mode, revision: 5, from: "work@proton.me" });
    render(<Composer draft={{ ...imapDraft, mode }} accounts={imapAccounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const picker = await screen.findByRole("combobox", { name: "Send From" });
    expect(within(picker).getByRole("option", { name: "Work <work@proton.me>" })).toBeInTheDocument();
    await act(async () => { fireEvent.change(picker, { target: { value: "identity:work@proton.me" } }); });
    await waitFor(() => expect(setDraftFrom).toHaveBeenCalledWith("draft-1", "work@proton.me"));
  });

  it("combines accounts and aliases in one From menu and clears the alias when changing accounts", async () => {
    vi.spyOn(mailClient, "listIdentities").mockImplementation(async (account) => account === imapDraft.account ? twoIdentities : [{ address: "other@example.com" }]);
    const setAccount = vi.spyOn(mailClient, "setDraftAccount").mockResolvedValue({ ...imapDraft, account: "other@example.com", from: null, revision: 5 });
    render(<Composer draft={{ ...imapDraft, from: "work@proton.me" }} accounts={[...imapAccounts, { ...imapAccounts[0], email: "other@example.com" }]} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const picker = await screen.findByRole("combobox", { name: "Send From" });
    await waitFor(() => expect(within(picker).getByRole("option", { name: "Work <work@proton.me>" })).toBeInTheDocument());
    expect(screen.getAllByRole("combobox", { name: /From|Sending Address/ })).toHaveLength(1);
    expect(picker).toHaveValue("identity:work@proton.me");
    fireEvent.change(picker, { target: { value: "other@example.com" } });
    await waitFor(() => expect(setAccount).toHaveBeenCalledWith(imapDraft.id, "other@example.com"));
    await waitFor(() => expect(picker).toHaveValue("other@example.com"));
    expect(within(picker).queryByRole("option", { name: "Work <work@proton.me>" })).not.toBeInTheDocument();
  });

  it("stores null when the primary identity is chosen", async () => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue(twoIdentities);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const setDraftFrom = vi.spyOn(mailClient, "setDraftFrom").mockResolvedValue({ ...imapDraft, revision: 5, from: null });
    render(<Composer draft={{ ...imapDraft, from: "work@proton.me" }} accounts={imapAccounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const picker = await screen.findByRole("combobox", { name: "Send From" });
    await act(async () => { fireEvent.change(picker, { target: { value: "me@proton.me" } }); });
    await waitFor(() => expect(setDraftFrom).toHaveBeenCalledWith("draft-1", null));
  });

  it("shows the draft's chosen from in the picker value", async () => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue(twoIdentities);
    render(<Composer draft={{ ...imapDraft, from: "work@proton.me" }} accounts={imapAccounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const picker = await screen.findByRole("combobox", { name: "Send From" }) as HTMLSelectElement;
    expect(picker.value).toBe("identity:work@proton.me");
  });

  it("keeps a removed Gmail alias visible and allows choosing the primary address", async () => {
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
    const setFrom = vi.spyOn(mailClient, "setDraftFrom").mockResolvedValue({ ...draft, from: null, revision: 5 });
    render(<Composer draft={{ ...draft, from: "removed@example.org" }} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    const picker = await screen.findByRole("combobox", { name: "Send From" });
    expect(picker).toHaveValue("identity:removed@example.org");
    expect(screen.getByRole("option", { name: "removed@example.org (unavailable)" })).toBeDisabled();
    fireEvent.change(picker, { target: { value: draft.account } });
    await waitFor(() => expect(setFrom).toHaveBeenCalledWith(draft.id, null));
  });

  it("refreshes an already-open Gmail From picker when aliases are refreshed in settings", async () => {
    const list = vi.spyOn(mailClient, "listIdentities").mockResolvedValue([{ address: draft.account }]);
    render(<Composer draft={draft} accounts={accounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    await waitFor(() => expect(list).toHaveBeenCalled());
    list.mockResolvedValue([{ address: draft.account }, { address: "work@example.org", displayName: "Work" }]);
    act(() => { window.dispatchEvent(new CustomEvent("threestrands:sending-identities-changed", { detail: draft.account })); });
    expect(await screen.findByRole("combobox", { name: "Send From" })).toHaveValue(draft.account);
    expect(screen.getByRole("option", { name: "Work <work@example.org>" })).toBeInTheDocument();
  });

  it("hides the picker when fetching identities fails and never blocks sending", async () => {
    vi.spyOn(mailClient, "listIdentities").mockRejectedValue(new Error("offline"));
    render(<Composer draft={imapDraft} accounts={imapAccounts} {...snippetProps} onClose={() => {}} onQueued={() => {}} />);
    await waitFor(() => expect(mailClient.listIdentities).toHaveBeenCalled());
    expect(screen.queryByRole("combobox", { name: "Send From" })).not.toBeInTheDocument();
    // Send is still available (not disabled by the failed fetch).
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  });
});

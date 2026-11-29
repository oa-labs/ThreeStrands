import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Snippet } from "./domain";
import { SnippetEditor, SnippetPicker } from "./SnippetPicker";
import { expectPrimaryActionLast } from "./test/sharedButtons";

describe("SnippetEditor", () => {
  afterEach(() => {
    cleanup();
    delete (window as { snippetEditorProbe?: boolean }).snippetEditorProbe;
  });

  function renderEditor(body: string, onUpdate = vi.fn().mockResolvedValue(undefined)) {
    const snippet = { id: "snippet-1", name: "Intro", body } as Snippet;
    render(
      <SnippetEditor target={snippet} initialName="Intro" onClose={() => {}} onBack={() => {}} onCreate={vi.fn()} onUpdate={onUpdate} />,
    );
    return { onUpdate, textarea: screen.getByRole("textbox", { name: "Body" }) as HTMLTextAreaElement };
  }

  it("ends its actions with Save as the primary button", () => {
    renderEditor("Hello");
    expectPrimaryActionLast(screen.getByRole("button", { name: "Save" }).parentElement!);
  });

  it("edits an HTML snippet body as plain text with its line breaks and spacing", () => {
    const { textarea } = renderEditor("Hi {first_name},<br>  Thanks &amp; regards<div>Ada</div>");
    expect(textarea.value).toBe("Hi {first_name},\n  Thanks & regards\nAda");
  });

  it("does not run markup from a stored snippet body while loading it", () => {
    const { textarea } = renderEditor('<img src="x" onerror="window.snippetEditorProbe = true">Hello<script>window.snippetEditorProbe = true</script>');
    expect(textarea.value).toBe("Hello");
    expect((window as { snippetEditorProbe?: boolean }).snippetEditorProbe).toBeUndefined();
  });

  it("round-trips an unchanged body back to equivalent HTML", async () => {
    const { onUpdate } = renderEditor("Line one<br>  Line two");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(onUpdate).toHaveBeenCalledWith("snippet-1", "Intro", "Line one<br>  Line two"));
  });
});

describe("SnippetPicker deleting", () => {
  afterEach(cleanup);

  const snippets = [
    { id: "s1", name: "Intro", body: "Hello" },
    { id: "s2", name: "Thanks", body: "Thank you" },
  ] as Snippet[];

  function renderPicker(onDelete = vi.fn().mockResolvedValue(undefined), onClose = vi.fn()) {
    render(
      <SnippetPicker snippets={snippets} onClose={onClose} onInsert={vi.fn()} onCreate={vi.fn()} onUpdate={vi.fn()} onDelete={onDelete} />,
    );
    return { onDelete, onClose };
  }

  it("asks before deleting and does not insert the snippet", () => {
    const { onDelete } = renderPicker();
    fireEvent.click(screen.getByRole("button", { name: "Delete Intro" }));
    expect(screen.getByRole("group", { name: "Confirm Delete Intro" })).toBeInTheDocument();
    expect(onDelete).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  });

  it("keeps the snippet and returns focus to its delete button on Cancel", () => {
    const { onDelete } = renderPicker();
    fireEvent.click(screen.getByRole("button", { name: "Delete Intro" }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onDelete).not.toHaveBeenCalled();
    expect(screen.queryByRole("group")).toBeNull();
    expect(screen.getByRole("button", { name: "Delete Intro" })).toHaveFocus();
  });

  it("cancels the confirmation on Escape without closing the picker", () => {
    const { onDelete, onClose } = renderPicker();
    fireEvent.click(screen.getByRole("button", { name: "Delete Intro" }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("group")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    expect(onDelete).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("deletes once on Confirm, even when pressed twice", async () => {
    let resolve!: () => void;
    const onDelete = vi.fn(() => new Promise<void>((done) => { resolve = done; }));
    renderPicker(onDelete);
    fireEvent.click(screen.getByRole("button", { name: "Delete Intro" }));
    const confirm = screen.getByRole("button", { name: "Delete Snippet" });
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    expect(onDelete).toHaveBeenCalledTimes(1);
    expect(onDelete).toHaveBeenCalledWith("s1");
    resolve();
    await waitFor(() => expect(screen.queryByRole("group")).toBeNull());
    expect(screen.getByRole("combobox", { name: "Find or Create a Snippet" })).toHaveFocus();
  });

  it("keeps the snippet and shows an error when the delete fails", async () => {
    renderPicker(vi.fn().mockRejectedValue(new Error("Disk is read-only")));
    fireEvent.click(screen.getByRole("button", { name: "Delete Intro" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete Snippet" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Disk is read-only");
    expect(screen.queryByRole("group")).toBeNull();
    expect(screen.getByRole("button", { name: "Delete Intro" })).toBeInTheDocument();
  });
});

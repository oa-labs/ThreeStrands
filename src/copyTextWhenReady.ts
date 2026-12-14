/**
 * Copies text that is still being produced, such as a share link that exists
 * only after an upload. WebKit lets a page write the clipboard only during the
 * click that asked for it, so `writeText` after an upload is refused there. A
 * `ClipboardItem` built from a promise claims the clipboard during the click
 * and fills it when the text arrives. Call this synchronously from the click
 * handler, before any `await`.
 *
 * Without `ClipboardItem` or `clipboard.write`, it falls back to `writeText`
 * once the text arrives. If the text promise rejects, nothing is copied and
 * the returned promise rejects with the same reason.
 */
export async function copyTextWhenReady(text: Promise<string>): Promise<void> {
  const clipboard = navigator.clipboard;
  if (typeof ClipboardItem === "function" && typeof clipboard?.write === "function") {
    const blob = text.then((value) => new Blob([value], { type: "text/plain" }));
    await clipboard.write([new ClipboardItem({ "text/plain": blob })]);
    return;
  }
  await clipboard.writeText(await text);
}

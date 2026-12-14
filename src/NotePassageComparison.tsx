import type { Ref } from "react";
import type { noteConflictPreview } from "./noteConflictPreview";

type Side = { heading: string; label: string };

/**
 * Two versions of a note's text, rendered side by side at the passages that
 * differ. Note conflicts and formatting cleanup both use it, so a choice
 * between versions is made on how each one reads rather than on raw Markdown.
 */
export function NotePassageComparison({ preview, label, before, after, regionRef }: {
  preview: ReturnType<typeof noteConflictPreview>;
  /** Accessible name for the scrolling region that holds both sides. */
  label: string;
  before: Side;
  after: Side;
  regionRef?: Ref<HTMLDivElement>;
}) {
  const side = ({ heading, label }: Side, passages: string[]) => <section aria-label={label}>
    <h4>{heading}</h4>
    {passages.length
      ? passages.map((html, index) => <div key={index} className="notes-conflict-excerpt" dangerouslySetInnerHTML={{ __html: html }} />)
      : <p>No text here at the changed passages.</p>}
  </section>;
  return <div className="notes-conflict-compare">
    {preview.changedLinks.length ? <p>Link destinations changed for {preview.changedLinks.map((name) => name ? `“${name}”` : "an unlabeled link").join(", ")}.</p> : null}
    {preview.removed.length || preview.added.length
      ? <div ref={regionRef} className="notes-conflict-passages" role="region" aria-label={label} tabIndex={0}>
        {side(before, preview.removed)}
        {side(after, preview.added)}
      </div>
      : <p>The note looks the same in both versions. The underlying Markdown differs.</p>}
  </div>;
}

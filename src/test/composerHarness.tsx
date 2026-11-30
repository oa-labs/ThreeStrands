import { render } from "@testing-library/react";
import type { ComponentProps } from "react";
import { vi } from "vitest";
import { Composer } from "../Composer";
import type { Account } from "../domain";

export { baseDraft } from "./draftFixture";

type ComposerProps = ComponentProps<typeof Composer>;

/** The props every Composer test passes unchanged; override any of them per test. */
export function composerProps(props: Partial<ComposerProps> & Pick<ComposerProps, "draft">): ComposerProps {
  return {
    accounts: [{ email: props.draft.account }] as Account[],
    snippets: [],
    onCreateSnippet: vi.fn(),
    onUpdateSnippet: vi.fn(),
    onDeleteSnippet: vi.fn(),
    onClose: vi.fn(),
    onQueued: vi.fn(),
    ...props,
  };
}

/** Renders a Composer with no-op callbacks; `props` replaces any default, including `ref`. */
export function renderComposer(props: Partial<ComposerProps> & Pick<ComposerProps, "draft">) {
  return render(<Composer {...composerProps(props)} />);
}

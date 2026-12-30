import { useCallback, useEffect, useLayoutEffect, useRef, type CSSProperties, type ReactNode } from "react";
import { PanelRightClose, PanelRightOpen } from "lucide-react";
import { PanelResizeHandle } from "./PanelResizeHandle";
import { focusContextPanel, handleContextPanelKeyDown } from "./contextPanelFocus";
import { ICON_SIZE } from "./iconSizes";
import { formatShortcut } from "./shortcutLabels";
import { useSidePanel } from "./SidePanel";
import { escapeDismissPending } from "./useEscapeDismiss";
import type { WorkspacePane } from "./workspaceCommands";

const NARROW_LAYOUT = 900;

/**
 * Email-derived panel framing; each workspace owns its selection and content.
 * The panel resizes from its left edge; dragging it well past its narrowest
 * width hides it, leaving a strip whose button (or a drag back out) shows it
 * again. Toggle Side Panel (`\`) does the same from the keyboard. The width
 * is shared by every view and the hidden state is remembered per view. In a
 * narrow window the panel opens over the view, without a divider, and closes
 * from its own button or Escape.
 */
export type WorkspaceContextRailControls = {
  collapse(): void;
};

export function WorkspaceContextRail({
  label,
  pane,
  active = true,
  children,
  onReturn,
  onVisibilityChange,
}: {
  label: string;
  pane: WorkspacePane;
  active?: boolean;
  children: ReactNode | ((controls: WorkspaceContextRailControls) => ReactNode);
  onReturn?(): void;
  onVisibilityChange?(visible: boolean): void;
}) {
  const panel = useRef<HTMLElement>(null);
  const side = useSidePanel({ view: label, pane, active, panel: useCallback(() => panel.current, []), onReturn });
  const { collapsed, setCollapsed, setHidden, size } = side;
  useLayoutEffect(() => {
    onVisibilityChange?.(!collapsed);
    return () => onVisibilityChange?.(false);
  }, [collapsed, onVisibilityChange]);
  useEffect(() => {
    const focus = (event: Event) => {
      if (!(event instanceof CustomEvent) || event.detail!==label) return;
      setCollapsed(false);
      requestAnimationFrame(() => { if (panel.current) focusContextPanel(panel.current); });
    };
    window.addEventListener("threestrands:focus-context",focus);
    return () => window.removeEventListener("threestrands:focus-context",focus);
  }, [label, setCollapsed]);
  const id = `workspace-${label.replaceAll(" ", "-")}`;
  const shortcut = formatShortcut("\\");
  const content = typeof children === "function" ? children({ collapse: () => setHidden(true) }) : children;
  return <div className={`workspace-context-container${collapsed ? " collapsed" : ""}`} style={{ "--workspace-context-width": `${size.width}px` } as CSSProperties}>
    {collapsed
      ? <button type="button" className="btn-icon workspace-context-toggle" aria-label={`Show ${label}`} title={`Show ${label} (${shortcut})`} aria-keyshortcuts="\" aria-expanded={false} aria-controls={id} onClick={() => setHidden(false)}>
        <PanelRightOpen size={ICON_SIZE.lg} />
      </button>
      // A narrow window has no divider to drag, so there the open panel keeps a close button.
      : <button type="button" className="btn-icon workspace-context-toggle workspace-context-close" aria-label={`Hide ${label}`} title={`Hide ${label} (${shortcut})`} aria-keyshortcuts="\" aria-expanded aria-controls={id} onClick={() => setHidden(true)}>
        <PanelRightClose size={ICON_SIZE.lg} />
      </button>}
    <PanelResizeHandle {...size} panelSide="right" label={`Resize ${label}`} controlsId={id}
      title={`Drag to resize the side panel, or past its edge to hide it (${shortcut}). Use arrow keys to adjust; double-click to reset.`}
      collapse={{ collapsed, threshold: side.threshold, onChange: setHidden }} />
    <aside ref={panel} hidden={collapsed} id={id} className="context-panel workspace-context-rail" aria-label={label} tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key === "Escape" && (event.defaultPrevented || escapeDismissPending())) return;
        handleContextPanelKeyDown(event, () => { if (window.innerWidth<=NARROW_LAYOUT) setCollapsed(true); onReturn?.(); });
      }}>{content}</aside>
  </div>;
}

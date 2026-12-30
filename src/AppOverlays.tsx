import { lazy, Suspense, type ComponentProps } from "react";
import { X } from "lucide-react";
import { CommandPalette, ShortcutHelp } from "./AppChrome";
import { AvailableAccountsNotice } from "./AvailableAccountsNotice";
import { EnrollmentRequestNotice } from "./EnrollmentRequestNotice";
import { ErrorBoundary } from "./ErrorBoundary";
import { ICON_SIZE } from "./iconSizes";
import { ImageLightbox } from "./ImageLightbox";
import { LabelManager } from "./LabelManager";
import { labelCapabilities } from "./labels";
import { McpApprovalSheet } from "./McpApprovalSheet";
import { RecordingDialogs } from "./RecordingDialogs";
import { SearchStatusToast } from "./SearchStatusToast";
import { SnoozeDialog } from "./SnoozeDialog";
import { UpdateNotice } from "./UpdateNotice";
import { mailClient } from "./data/client";
import type { Command } from "./commands";
import type { Account, Label, Thread } from "./domain";
import type { SettingsSection } from "./settingsPanelTypes";
import type { useMcpApprovals } from "./useMcpApprovals";
import type { Notice } from "./useNotice";

const Settings = lazy(() => import("./SettingsPanel").then((module) => ({ default: module.Settings })));

type LabelManagerOptions = Pick<ComponentProps<typeof LabelManager>, "onClose" | "onCreate" | "onDelete" | "onRename" | "onToggle"> & {
  folderAccountId: string | null;
  labelTargetAccountId: string | undefined;
  labelTargetIds: string[] | null;
  labelsByAccount: Record<string, Label[]>;
  accounts: Account[];
  threads: Thread[];
};

function AppLabelManager({
  folderAccountId, labelTargetAccountId, labelTargetIds, labelsByAccount,
  accounts, threads, ...actions
}: LabelManagerOptions) {
  const account = accounts.find((item) => item.email === labelTargetAccountId);
  const labels = labelTargetAccountId ? labelsByAccount[labelTargetAccountId] ?? [] : [];
  const checkedLabelIds = new Set(labels.filter((label) =>
    labelTargetIds?.length && labelTargetIds.every((id) =>
      threads.find((thread) => thread.id === id)?.labels.includes(label.id),
    ),
  ).map((label) => label.id));
  return <LabelManager
    foldersOnly={folderAccountId !== null}
    labels={labels}
    accountId={labelTargetAccountId}
    nativeLabels={account?.labelModel === "imapNativeLabels"}
    capabilities={labelCapabilities(account?.labelModel)}
    checkedLabelIds={checkedLabelIds}
    {...actions}
  />;
}

type Props = {
  palette: Omit<ComponentProps<typeof CommandPalette>, "searchNotes" | "extraCommands"> | null;
  extraCommands: Command[];
  closeShortcutHelp?: () => void;
  settings: ComponentProps<typeof Settings> | null;
  labelManager: LabelManagerOptions | null;
  openSettingsAt: (section: SettingsSection) => void;
  availableAccounts: Omit<ComponentProps<typeof AvailableAccountsNotice>, "onReview">;
  notice: Notice | null;
  dismissNotice: () => void;
  approval: ReturnType<typeof useMcpApprovals>;
  onEditApprovedDraft: (draftId: string) => void;
  snooze: Pick<ComponentProps<typeof SnoozeDialog>, "onClose" | "onSave"> & { targets: Thread[] } | null;
  searchStatus: ComponentProps<typeof SearchStatusToast> | null;
  lightbox: ComponentProps<typeof ImageLightbox> | null;
  recording: ComponentProps<typeof RecordingDialogs>;
};

export function AppOverlays({
  palette, extraCommands, closeShortcutHelp, settings, labelManager, openSettingsAt,
  availableAccounts, notice, dismissNotice, approval, onEditApprovedDraft, snooze,
  searchStatus, lightbox, recording,
}: Props) {
  const request = approval.pending[0];
  return <>
    {palette ? <CommandPalette {...palette} extraCommands={extraCommands} searchNotes={mailClient.searchNotes} /> : null}
    {closeShortcutHelp ? <ShortcutHelp extraCommands={extraCommands} onClose={closeShortcutHelp} /> : null}
    {settings ? (
      <ErrorBoundary area="Settings" variant="floating" onDismiss={settings.onClose}>
        <Suspense fallback={null}><Settings {...settings} /></Suspense>
      </ErrorBoundary>
    ) : null}
    {labelManager ? <AppLabelManager key={labelManager.folderAccountId ?? labelManager.labelTargetAccountId} {...labelManager} /> : null}
    <EnrollmentRequestNotice
      suppressed={settings?.section === "replicatedSync"}
      onReview={() => openSettingsAt("replicatedSync")}
    />
    <div className="toast-stack-bottom-left">
      <AvailableAccountsNotice {...availableAccounts} onReview={() => openSettingsAt("accounts")} />
      <UpdateNotice />
    </div>
    {notice ? (
      <div className="toast" role="status">
        {notice.message}
        {notice.action ? <button className="btn-link" onClick={notice.action.run}>{notice.action.label}</button> : null}
        {notice.actions?.map((action) => <button key={action.label} type="button" className="btn-link" onClick={action.run}>{action.label}</button>)}
        {notice.undo ? <button className="btn-link" onClick={notice.undo}>Undo</button> : null}
        <button className="btn-icon btn-icon-sm" aria-label="Dismiss" onClick={dismissNotice}><X size={ICON_SIZE.sm} /></button>
      </div>
    ) : null}
    {request ? (
      <McpApprovalSheet
        request={request}
        onDecide={(decision) => {
          const decided = approval.decide(request.id, decision);
          if (decision === "edit_in_composer" && request.kind === "send") {
            const draftId = request.metadata?.["draftId"];
            if (typeof draftId === "string" && draftId) {
              void decided.then(() => onEditApprovedDraft(draftId)).catch(() => undefined);
            }
          }
          return decided;
        }}
      />
    ) : null}
    {snooze ? <SnoozeDialog
      count={snooze.targets.length}
      initialUntil={snooze.targets.length === 1 ? snooze.targets[0]?.snoozedUntil : undefined}
      onClose={snooze.onClose}
      onSave={snooze.onSave}
    /> : null}
    {searchStatus ? <SearchStatusToast {...searchStatus} /> : null}
    {lightbox ? <ImageLightbox {...lightbox} /> : null}
    <RecordingDialogs {...recording} />
  </>;
}

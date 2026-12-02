import { CircleAlert } from "lucide-react";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import type { Account, AccountInboxCounts, InboxCount } from "./domain";
import { HoverTooltip } from "./AppChrome";
import { AccountMark } from "./AccountMark";
import { ICON_SIZE } from "./iconSizes";
import { EMPTY_INBOX_COUNT } from "./unreadCountDelta";

export function AccountSwitcher({
  accounts,
  accountLogos,
  inboxCounts,
  showTotalInboxCount = false,
  activeAccountId,
  onSwitch,
  onShowAll,
  onReselect,
  onReorder,
  showAllAccounts = false,
  mailInView = true,
}: {
  accounts: Account[];
  accountLogos?: ReadonlyMap<string, string>;
  showAllAccounts?: boolean;
  inboxCounts: AccountInboxCounts;
  showTotalInboxCount?: boolean;
  activeAccountId: string | null;
  onSwitch(email: string): void;
  onShowAll(): void;
  /** Called instead of onSwitch/onShowAll when the already selected account is clicked again. */
  onReselect(): void;
  /** Whether Mail is already open; the click-again hint is only useful elsewhere. */
  mailInView?: boolean;
  onReorder(emails: string[]): void;
}) {
  const [draggedEmail, setDraggedEmail] = useState<string | null>(null);
  const [dragOverEmail, setDragOverEmail] = useState<string | null>(null);
  const draggedEmailRef = useRef<string | null>(null);
  // The newly selected avatar pops once; nothing animates on first mount.
  const selectionKey = activeAccountId ?? "all";
  const previousSelection = useRef(selectionKey);
  const [selectionChanged, setSelectionChanged] = useState(false);
  useEffect(() => {
    if (previousSelection.current === selectionKey) return;
    previousSelection.current = selectionKey;
    setSelectionChanged(true);
  }, [selectionKey]);

  if (accounts.length === 0) return null;

  const combinedCount = accounts.reduce((sum, account) => {
    const count = inboxCounts[account.email] ?? EMPTY_INBOX_COUNT;
    return { total: sum.total + count.total, unread: sum.unread + count.unread };
  }, EMPTY_INBOX_COUNT);
  const combinedCountLabel = countLabel(combinedCount, showTotalInboxCount);

  const clearDragState = () => {
    draggedEmailRef.current = null;
    setDraggedEmail(null);
    setDragOverEmail(null);
  };

  const handleDrop = (targetEmail: string, transferredEmail: string) => {
    const sourceEmail = draggedEmailRef.current ?? transferredEmail;
    if (sourceEmail && sourceEmail !== targetEmail) {
      const from = accounts.findIndex((account) => account.email === sourceEmail);
      const to = accounts.findIndex((account) => account.email === targetEmail);
      if (from !== -1 && to !== -1) {
        const next = [...accounts];
        const [moved] = next.splice(from, 1);
        next.splice(to, 0, moved!);
        onReorder(next.map((account) => account.email));
      }
    }
    clearDragState();
  };

  return (
    <div className="account-rail" role="radiogroup" aria-label="Filter by account">
      {accounts.length > 1 || showAllAccounts ? <HoverTooltip label="All accounts" hint={activeAccountId === null && !mailInView ? RESELECT_HINT : undefined} hintId="account-rail-hint-all">
        <button
          type="button"
          role="radio"
          aria-checked={activeAccountId === null}
          aria-label={combinedCountLabel ? `All accounts, ${combinedCountLabel}` : "All Accounts"}
          aria-describedby={activeAccountId === null && !mailInView ? "account-rail-hint-all" : undefined}
          className={`account-icon all-accounts ${activeAccountId === null ? "active" : ""}${activeAccountId === null && selectionChanged ? " just-selected" : ""}`}
          onClick={activeAccountId === null ? onReselect : onShowAll}
        >
          <InboxBadge count={combinedCount} showTotal={showTotalInboxCount} />
        </button>
      </HoverTooltip> : null}
      {accounts.map((account, index) => {
        const nickname = account.nickname?.trim();
        const name = nickname || account.displayName || account.email;
        const identity = nickname ? `${nickname} (${account.email})` : account.email;
        const count = inboxCounts[account.email] ?? EMPTY_INBOX_COUNT;
        const needsReconnect = account.status === "needs_reauth";
        const selected = activeAccountId === account.email || (accounts.length === 1 && !showAllAccounts && activeAccountId === null);
        const hintId = `account-rail-hint-${index}`;
        const showHint = selected && !mailInView;
        return (
          <HoverTooltip key={account.email} label={needsReconnect ? `${identity} · Needs reconnect in Mail Accounts` : identity} hint={showHint ? RESELECT_HINT : undefined} hintId={hintId}>
            <button
              type="button"
              role="radio"
              aria-checked={selected}
              aria-describedby={showHint ? hintId : undefined}
              aria-label={[name, countLabel(count, showTotalInboxCount), needsReconnect ? "Needs reconnect" : null].filter(Boolean).join(", ")}
              draggable
              className={`account-icon ${selected ? "active" : ""}${selected && selectionChanged ? " just-selected" : ""} ${draggedEmail === account.email ? "dragging" : ""} ${dragOverEmail === account.email && draggedEmail !== account.email ? "drag-over" : ""}`}
              style={{ "--account-mark-background": account.color, "--account-ring": account.color } as CSSProperties}
              onClick={() => (selected ? onReselect() : onSwitch(account.email))}
              onDragStart={(event) => {
                draggedEmailRef.current = account.email;
                setDraggedEmail(account.email);
                event.dataTransfer.effectAllowed = "move";
                event.dataTransfer.setData("text/plain", account.email);
              }}
              onDragEnter={(event) => {
                event.preventDefault();
                if (draggedEmail && draggedEmail !== account.email) setDragOverEmail(account.email);
              }}
              onDragOver={(event) => {
                event.preventDefault();
                event.dataTransfer.dropEffect = "move";
              }}
              onDragLeave={() => setDragOverEmail((current) => (current === account.email ? null : current))}
              onDrop={(event) => {
                event.preventDefault();
                handleDrop(account.email, event.dataTransfer.getData("text/plain"));
              }}
              onDragEnd={clearDragState}
            >
              <AccountMark name={name} logo={accountLogos?.get(account.email)} />
              <InboxBadge count={count} showTotal={showTotalInboxCount} />
              {needsReconnect ? <span className="account-reconnect-badge" aria-hidden="true"><CircleAlert size={ICON_SIZE.sm} strokeWidth={2.5} /></span> : null}
            </button>
          </HoverTooltip>
        );
      })}
    </div>
  );
}

const RESELECT_HINT = "Click again to open Mail";

function countLabel({ total, unread }: InboxCount, showTotal: boolean): string | null {
  if (showTotal && total > 0) {
    return `${total} Inbox ${total === 1 ? "conversation" : "conversations"}, ${unread} unread`;
  }
  return unread > 0 ? `${unread} unread` : null;
}

function InboxBadge({ count, showTotal }: { count: InboxCount; showTotal: boolean }) {
  const displayedCount = showTotal ? count.total : count.unread;
  if (displayedCount === 0) return null;
  return (
    <span className="account-inbox-badge" data-unread={count.unread > 0} aria-hidden="true">
      {displayedCount > 99 ? "99+" : displayedCount}
    </span>
  );
}

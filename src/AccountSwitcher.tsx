import { CircleAlert } from "lucide-react";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import type { Account, UnreadCounts } from "./domain";
import { HoverTooltip } from "./AppChrome";
import { AccountMark } from "./AccountMark";
import { ICON_SIZE } from "./iconSizes";

export function AccountSwitcher({
  accounts,
  accountLogos,
  unreadCounts,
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
  unreadCounts: UnreadCounts;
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

  const totalUnread = accounts.reduce((total, account) => total + (unreadCounts[account.email] ?? 0), 0);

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
          aria-label={totalUnread > 0 ? `All accounts, ${totalUnread} unread` : "All Accounts"}
          aria-describedby={activeAccountId === null && !mailInView ? "account-rail-hint-all" : undefined}
          className={`account-icon all-accounts ${activeAccountId === null ? "active" : ""}${activeAccountId === null && selectionChanged ? " just-selected" : ""}`}
          onClick={activeAccountId === null ? onReselect : onShowAll}
        >
          {totalUnread > 0 ? <UnreadBadge count={totalUnread} /> : null}
        </button>
      </HoverTooltip> : null}
      {accounts.map((account, index) => {
        const nickname = account.nickname?.trim();
        const name = nickname || account.displayName || account.email;
        const identity = nickname ? `${nickname} (${account.email})` : account.email;
        const unreadCount = unreadCounts[account.email] ?? 0;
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
              aria-label={[name, unreadCount > 0 ? `${unreadCount} unread` : null, needsReconnect ? "Needs reconnect" : null].filter(Boolean).join(", ")}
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
              {unreadCount > 0 ? <UnreadBadge count={unreadCount} /> : null}
              {needsReconnect ? <span className="account-reconnect-badge" aria-hidden="true"><CircleAlert size={ICON_SIZE.sm} strokeWidth={2.5} /></span> : null}
            </button>
          </HoverTooltip>
        );
      })}
    </div>
  );
}

const RESELECT_HINT = "Click again to open Mail";

function UnreadBadge({ count }: { count: number }) {
  return <span className="account-unread-badge" aria-hidden="true">{count > 99 ? "99+" : count}</span>;
}

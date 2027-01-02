import { useEffect, useState } from "react";
import { CircleAlert, CircleCheck } from "lucide-react";
import { InlineConfirm } from "./InlineConfirm";
import type { Account, CalendarAccount } from "./domain";
import { ICON_SIZE } from "./iconSizes";
import { logBackgroundFailure } from "./errors";
import { replicatedSyncEnabled, replicatedSyncEnrollmentStatus } from "./replicatedSync";

export function useActiveAccountSyncGroup(): boolean {
  const [enrolled, setEnrolled] = useState(false);
  useEffect(() => {
    let current = true;
    async function load() {
      const enabled = await replicatedSyncEnabled();
      const active = enabled && (await replicatedSyncEnrollmentStatus()).state === "enrolled";
      if (current) setEnrolled(active);
    }
    void load().catch(logBackgroundFailure("Account sync group status"));
    return () => { current = false; };
  }, []);
  return enrolled;
}

export function AccountStatusBadge({ status }: { status: Account["status"] | CalendarAccount["status"] }) {
  return (
    <span className={`account-status ${status}`}>
      {status === "needs_reauth" ? <CircleAlert size={ICON_SIZE.xs} /> : <CircleCheck size={ICON_SIZE.xs} />}
      {status === "needs_reauth" ? "Needs reconnect" : "Connected"}
    </span>
  );
}

/** One confirmation for both removal scopes, so the destructive action is
 * never a single click and the two scopes are compared side by side. The
 * broader "remove on all devices" scope carries a second "are you sure?"
 * step, since it also disconnects the member's other devices. */
export function AccountDisconnectConfirm({
  kind,
  email,
  disabled,
  inSyncGroup,
  provider,
  onCancel,
  onDisconnect,
  onRemoveEverywhere,
}: {
  kind: "mail" | "calendar";
  email: string;
  disabled: boolean;
  inSyncGroup: boolean;
  provider?: string;
  onCancel(): void;
  onDisconnect(): void;
  onRemoveEverywhere(): void;
}) {
  const service = kind === "mail" ? "your mail server" : provider === "microsoft" ? "Microsoft Calendar" : "Google Calendar";
  const [confirmingEverywhere, setConfirmingEverywhere] = useState(false);

  if (inSyncGroup && confirmingEverywhere) {
    return (
      <InlineConfirm
        key="remove-everywhere"
        focusCancel
        ariaLabel={`Remove ${kind} account on all devices confirmation`}
        cancelLabel="Keep connected"
        onCancel={() => setConfirmingEverywhere(false)}
        disabled={disabled}
        actions={[
          { label: "Yes, remove everywhere", className: "btn-danger-strong", onClick: onRemoveEverywhere },
        ]}
      >
        <strong>Are you sure?</strong><br />
        This disconnects {email} from <strong>every device</strong> where it is signed in, not just
        this one. Nothing is deleted from {service}.
      </InlineConfirm>
    );
  }

  return (
    <InlineConfirm
      key="disconnect"
      focusCancel
      ariaLabel={`Disconnect ${kind} account confirmation`}
      cancelLabel="Cancel"
      onCancel={onCancel}
      disabled={disabled}
      actions={inSyncGroup ? [
        { label: "Disconnect this device", className: "btn-danger", onClick: onDisconnect },
        { label: "Remove on all devices", className: "btn-danger-strong", onClick: () => setConfirmingEverywhere(true) },
      ] : [
        { label: "Disconnect Account", className: "btn-danger-strong", onClick: onDisconnect },
      ]}
    >
      <strong>Disconnect {email}?</strong><br />
      {inSyncGroup ? <>
        This device forgets the account{kind === "mail" ? " and its local cache" : ""}. Removing it on all devices also disconnects your other devices.{" "}
      </> : kind === "mail" ? "ThreeStrands clears the account’s local mail cache. " : null}
      Nothing is deleted from {service}.
    </InlineConfirm>
  );
}

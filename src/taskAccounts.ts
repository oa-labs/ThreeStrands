/**
 * The accounts that can own a task or goal: every mail account, plus every
 * calendar account, so a calendar-only user can still add tasks and goals.
 * Addresses are de-duplicated without regard to case, keeping the mail
 * account's spelling when both kinds share an address.
 */
export function taskOwnerAccounts(
  mailAccounts: readonly { readonly email: string }[],
  calendarAccounts: readonly { readonly email: string }[],
): string[] {
  const seen = new Set<string>();
  const owners: string[] = [];
  for (const account of [...mailAccounts, ...calendarAccounts]) {
    const email = account.email;
    const key = email.toLowerCase();
    if (!key.trim() || seen.has(key)) continue;
    seen.add(key);
    owners.push(email);
  }
  return owners;
}

/** Whether `accountId` names one of `owners`, without regard to case. */
export function isTaskOwnerAccount(owners: readonly string[], accountId: string): boolean {
  const key = accountId.toLowerCase();
  return owners.some((owner) => owner.toLowerCase() === key);
}

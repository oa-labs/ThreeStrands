import { parseAddress, splitAddressList } from "../emailAddress";
import { attachmentKind } from "../attachmentKind";
import { isCalendarAttachment } from "../calendarInvitations";
import { MAX_KEEP_IN_TOUCH_DAYS } from "../keepInTouch";
import { MAX_CONTACT_GROUP_MEMBERS, MAX_CONTACT_GROUP_NAME, MAX_CONTACT_GROUPS } from "../contactGroups";
import contactGroupStyles from "../contactGroupStyles.json";
import type {
  Account,
  ContactActivity,
  ContactFile,
  ContactGroup,
  ContactProfile,
  ContactTimelineItem,
  KeepInTouch,
  Message,
  MessageTrust,
  MuteResult,
  SaveContactRequest,
  SenderDeliveryPattern,
  SenderFamiliarity,
  SenderHistory,
  SenderRule,
  Thread,
  ThreadTask,
  UnsubscribeResult,
  WorkspaceFile,
} from "../domain";
import type { MailClient } from "./clientTypes";
import { DEMO_ACCOUNT_ID, type DemoDataset } from "./demoDataset";

type ContactsSources = {
  threads(): Thread[];
  messagesFor(thread: Thread): Message[];
  findMessage(messageId: string): Message | undefined;
  accounts(): Account[];
  getThread: MailClient["getThread"];
  getContactProfile: MailClient["getContactProfile"];
  addContactGroupMembers: MailClient["addContactGroupMembers"];
  listContactGroups: MailClient["listContactGroups"];
  saveContactProfile: MailClient["saveContactProfile"];
  mutateThreads: MailClient["mutateThreads"];
  listTasks: MailClient["listTasks"];
  listAccounts: MailClient["listAccounts"];
};

const NO_KEEP_IN_TOUCH: KeepInTouch = { intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null };

const validDemoBirthday = (value: string) => {
  const match = /^(?:(\d{4})-)?(\d{2})-(\d{2})$/.exec(value.trim());
  if (!match) return false;
  const date = new Date(Number(match[1] ?? 2000), Number(match[2]) - 1, Number(match[3]));
  return date.getMonth() === Number(match[2]) - 1 && date.getDate() === Number(match[3]);
};

/** Mirrors `keep_in_touch_due_at` in `src-tauri/src/db/contacts.rs`. */
function withKeepInTouchDue(profile: ContactProfile): ContactProfile {
  const { intervalDays, startedAt, snoozedUntil, snoozedAt, lastTouchAt } = profile.keepInTouch;
  if (intervalDays === null) return { ...profile, keepInTouchDueAt: null };
  const touches = [profile.lastInteractedAt, lastTouchAt].flatMap((value) => value ? [Date.parse(value)] : []).filter(Number.isFinite);
  const lastTouch = touches.length ? Math.max(...touches) : null;
  if (snoozedUntil && !(lastTouch !== null && snoozedAt && lastTouch > Date.parse(snoozedAt))) return { ...profile, keepInTouchDueAt: snoozedUntil };
  const base = lastTouch ?? (startedAt ? Date.parse(startedAt) : null);
  return { ...profile, keepInTouchDueAt: base === null ? null : new Date(base + intervalDays * 86_400_000).toISOString() };
}

/** In-memory contacts, groups, sender evidence and files for the browser demo. */
export function createDemoContacts(sources: ContactsSources, seed: { contacts: DemoDataset["contacts"]; contactProfiles: DemoDataset["contactProfiles"]; contactGroups?: DemoDataset["contactGroups"] }): Pick<MailClient,
  | "systemContactsStatus" | "discoverSystemContacts" | "refreshSystemContacts" | "rankContactGroupCandidates"
  | "listContactSuggestions" | "listInviteeSuggestions" | "listContactProfiles" | "resolveContactIds"
  | "getContactProfile" | "saveContactProfile" | "getContactTimeZone" | "setContactTimeZone"
  | "previewContactImport" | "exportContacts" | "importContacts" | "mergeContacts" | "listContactSuppressions"
  | "setContactSuppressed" | "deleteContactProfile" | "listContactGroups" | "createContactGroup"
  | "listContactGroupRecipients" | "renameContactGroup" | "updateContactGroup" | "addContactGroupMembers"
  | "removeContactGroupMembers" | "deleteContactGroup" | "listKeepInTouch" | "setKeepInTouch"
  | "snoozeKeepInTouch" | "markContacted" | "listContactTasks" | "contactGroupTimeline" | "contactTimeline"
  | "contactActivity" | "senderHistory" | "listSenderRules" | "muteSender" | "deleteSenderRule" | "cachedMessageTrust" | "messageTrust" | "checkMessageTrust"
  | "senderFamiliarity" | "confirmSenderDelivery" | "forgetSenderDelivery" | "contextCandidates" | "listFiles"
  | "fileStars" | "setFileStar" | "contactFiles" | "enrichContact" | "pinContact" | "unpinContact" | "unsubscribe"> {
  let contacts = seed.contacts;
  const fileStars = new Set<string>();
  try {
    const saved:unknown=JSON.parse(localStorage.getItem("threestrands.demo.fileStars") ?? "[]");
    if (Array.isArray(saved)) for (const item of saved) {
      if (typeof item!=="string") continue;
      try { const pair:unknown=JSON.parse(item); if (Array.isArray(pair) && pair.length===2 && pair.every((value)=>typeof value==="string")) fileStars.add(item); } catch { /* Ignore malformed preview annotations. */ }
    }
  } catch { /* Browser preview also works without storage. */ }
  const suppressedContacts = new Set<string>();
  /** A saved profile for `id`, saving a `derived:<email>` contact first. */
  const ensureSavedContact = async (id: string): Promise<ContactProfile> => {
    const saved = savedContactProfiles.find((item) => item.id === id);
    if (saved) return saved;
    const derived = await sources.getContactProfile(id);
    if (!derived) throw new Error("Contact not found");
    return sources.saveContactProfile({ ...derived, id: derived.id });
  };
  let contactGroups: ContactGroup[] = seed.contactGroups ?? [];
  /** Mirrors the backend: members are listed by name and only while their contact is saved. */
  const presentGroup = (group: ContactGroup): ContactGroup => {
    const name = (id: string) => savedContactProfiles.find((profile) => profile.id === id)?.displayName ?? null;
    const memberIds = group.memberIds
      .filter((id) => savedContactProfiles.some((profile) => profile.id === id))
      .sort((a, b) => (name(a) === null ? 1 : 0) - (name(b) === null ? 1 : 0) || (name(a) ?? "").localeCompare(name(b) ?? "", undefined, { sensitivity: "base" }) || a.localeCompare(b));
    return structuredClone({ ...group, memberIds });
  };
  const validGroupName = (name: string, exceptId?: string) => {
    const trimmed = name.trim();
    if (!trimmed || [...trimmed].length > MAX_CONTACT_GROUP_NAME || /\p{Cc}/u.test(trimmed)) throw new Error(`Group names must be between 1 and ${MAX_CONTACT_GROUP_NAME} characters`);
    const existing = contactGroups.find((group) => group.id !== exceptId && group.name.toLocaleLowerCase() === trimmed.toLocaleLowerCase());
    if (existing) throw new Error(`A group named \u201c${existing.name}\u201d already exists`);
    return trimmed;
  };
  /** Mirrors the backend: only ids from `contactGroupStyles.json`, and an empty id is the default. */
  const validGroupStyle = (color: string | null | undefined, icon: string | null | undefined) => {
    const normalizedColor = color || null;
    const normalizedIcon = icon || null;
    if (normalizedColor !== null && !contactGroupStyles.colors.includes(normalizedColor)) throw new Error("That group color isn't available");
    if (normalizedIcon !== null && !contactGroupStyles.icons.some((option) => option.id === normalizedIcon)) throw new Error("That group icon isn't available");
    return { color: normalizedColor, icon: normalizedIcon };
  };
  const resolveGroupMembers = async (contactIds: string[], emails: string[]) => {
    const resolved: string[] = [];
    for (const id of contactIds) resolved.push((await ensureSavedContact(id)).id);
    for (const raw of emails) {
      const email = raw.trim().toLocaleLowerCase();
      if (!email.includes("@") || /\s/.test(email)) throw new Error(`\u201c${raw.trim()}\u201d isn't a valid email address`);
      const owner = savedContactProfiles.find((profile) => profile.addresses.includes(email));
      resolved.push(owner ? owner.id : (await sources.saveContactProfile({ id: null, displayName: null, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: [email], birthday: null })).id);
    }
    return resolved;
  };
  let savedContactProfiles: ContactProfile[] = seed.contactProfiles.map((profile) => withKeepInTouchDue({ birthday: null, keepInTouch: { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null, ...profile }));
  let senderRules: SenderRule[] = [];
  let deliveryPatterns: (SenderDeliveryPattern & { accountId: string; requester: string })[] = [];
  // Browser fixtures model local header evidence; native ranking lives in Rust.
  // `people` maps lowercase seed addresses to a person key, so one contact's
  // several addresses count as one seed person; unmapped seeds stand alone.
  function relatedContacts(accountId: string | undefined, rawSeeds: string[], people = new Map<string, string>()) {
    const seeds = [...new Set(rawSeeds.map((email) => email.toLowerCase()))];
    const result = new Map<string, { relatedTo: string[]; people: number; coverage: number; strength: number; displayName: string | null }>();
    if (seeds.length > 100) return result;
    const person = (seed: string) => people.get(seed) ?? seed;
    const addressesPerPerson = new Map<string, number>();
    for (const seed of seeds) addressesPerPerson.set(person(seed), (addressesPerPerson.get(person(seed)) ?? 0) + 1);
    // Eligible sent messages, with seed overlap computed once per message.
    const eligible: { key: string; age: number; recency: number; overlap: number; recipients: Map<string, string | null> }[] = [];
    for (const thread of sources.threads()) {
      if (accountId && thread.accountId !== accountId || thread.labels.includes("DRAFT") || !thread.labels.includes("SENT")) continue;
      for (const message of sources.messagesFor(thread)) {
        if (parseAddress(message.sender).email.toLowerCase() !== thread.accountId.toLowerCase() || message.unsubscribe) continue;
        const recipients = new Map([...message.recipients, ...(message.cc ?? [])].map((raw) => {
          const address = parseAddress(raw);
          return [address.email.toLowerCase(), address.name === address.email ? null : address.name];
        }).filter(([email]) => email && email !== thread.accountId.toLowerCase()) as [string, string | null][]);
        const age = Math.max(0, (Date.now() - Date.parse(message.sentAt)) / 86_400_000);
        if (!Number.isFinite(age) || age > 365 || recipients.size < 2 || recipients.size > 20) continue;
        eligible.push({
          key: `${thread.accountId}/${thread.id}/${message.sentAt.slice(0, 10)}`,
          age,
          recency: 2 ** (-age / 90),
          overlap: new Set(seeds.filter((item) => recipients.has(item)).map(person)).size,
          recipients,
        });
      }
    }
    for (const seed of seeds) {
      const pairs = new Map<string, { count: number; weights: Map<string, number>; name: string | null }>();
      let denominator = 0;
      for (const { key, recency, recipients } of eligible) {
        if (!recipients.has(seed)) continue;
        denominator += recency;
        for (const [email, name] of recipients) {
          if (seeds.includes(email)) continue;
          const pair = pairs.get(email) ?? { count: 0, weights: new Map<string, number>(), name };
          pair.count++;
          pair.weights.set(key, Math.max(pair.weights.get(key) ?? 0, recency / (recipients.size - 1)));
          pairs.set(email, pair);
        }
      }
      for (const [email, pair] of pairs) {
        if (pair.count < 2) continue;
        const item = result.get(email) ?? { relatedTo: [], people: 0, coverage: 0, strength: 0, displayName: pair.name };
        item.relatedTo.push(seed);
        item.people = new Set(item.relatedTo.map(person)).size;
        // Each person gets an equal share, split across their addresses.
        item.strength += [...pair.weights.values()].reduce((sum, n) => sum + n, 0) / denominator / addressesPerPerson.size / addressesPerPerson.get(person(seed))!;
        result.set(email, item);
      }
    }
    // Coverage: the seed overlap (2+) that two recent joint messages reach.
    const joint = new Map<string, number[]>();
    for (const { age, overlap, recipients } of eligible) {
      if (overlap < 2 || age > 90) continue;
      for (const email of recipients.keys()) {
        if (!seeds.includes(email) && result.has(email)) joint.set(email, [...(joint.get(email) ?? []), overlap]);
      }
    }
    for (const [email, overlaps] of joint) {
      const coverage = overlaps.sort((a, b) => b - a)[1];
      if (coverage !== undefined) result.get(email)!.coverage = coverage;
    }
    return result;
  }
  function compareRelations(a: { people: number; coverage: number; strength: number } | undefined, b: { people: number; coverage: number; strength: number } | undefined) {
    return (b?.people ?? 0) - (a?.people ?? 0) || (b?.coverage ?? 0) - (a?.coverage ?? 0) || (b?.strength ?? 0) - (a?.strength ?? 0);
  }
  async function timelineForAddresses(addresses: string[], offset: number, limit: number, accountId?: string): Promise<ContactTimelineItem[]> {
    const target = new Set(addresses.map((address) => address.toLocaleLowerCase()));
    const items: ContactTimelineItem[] = [];
    for (const thread of sources.threads()) {
      if (accountId && thread.accountId !== accountId) continue;
      const detail = await sources.getThread(thread.id);
      const matching = detail.messages.flatMap((message) => {
        const sender = parseAddress(message.sender).email.toLocaleLowerCase();
        const contactEmail = sender === thread.accountId.toLocaleLowerCase()
          ? message.recipients.flatMap(splitAddressList).map((raw) => parseAddress(raw).email.toLocaleLowerCase()).find((address) => target.has(address))
          : target.has(sender) ? sender : undefined;
        return contactEmail ? [{ contactEmail, sentAt: message.sentAt }] : [];
      }).sort((left, right) => right.sentAt.localeCompare(left.sentAt))[0];
      if (matching) items.push({ threadId: thread.id, accountId: thread.accountId, contactEmail: matching.contactEmail, subject: thread.subject, snippet: thread.snippet, sentAt: matching.sentAt, labels: thread.labels });
    }
    items.sort((a,b) => b.sentAt.localeCompare(a.sentAt));
    const seen = new Set<string>();
    const unique = items.filter(item => {
      if (seen.has(item.threadId)) return false;
      seen.add(item.threadId);
      return true;
    });
    return structuredClone(unique.slice(offset, offset + limit));
  }
  return {
    async systemContactsStatus() { return { supported: false, permission: "unsupported", connection: { sources: [], selectedSources: [], refreshedAt: null }, contactCount: 0 }; },
    async discoverSystemContacts() { return this.systemContactsStatus(); },
    async refreshSystemContacts() { return this.systemContactsStatus(); },
    async rankContactGroupCandidates(groupId, selectedIds, emails) {
      const group = contactGroups.find((item) => item.id === groupId);
      if (!group) return [];
      const profiles = await this.listContactProfiles("", 5000);
      const members = profiles.filter((p) => group.memberIds.includes(p.id) || selectedIds.includes(p.id));
      const people = new Map(members.flatMap((p) => p.addresses.map((address) => [address.toLowerCase(), p.id] as const)));
      const relations = relatedContacts(undefined, [...emails, ...members.flatMap((p) => p.addresses)], people);
      const ranked = profiles.filter((p) => {
        const primary = p.addresses[0];
        return !group.memberIds.includes(p.id) && (primary === undefined || !suppressedContacts.has(primary));
      }).flatMap((p) => {
        const best = p.addresses.filter((email) => !suppressedContacts.has(email)).map((email) => relations.get(email)).filter((item) => item != null).sort(compareRelations)[0];
        return best ? [{ id: p.id, favorite: p.favorite, ...best }] : [];
      });
      return ranked.sort((a, b) => Number(b.favorite) - Number(a.favorite) || compareRelations(a, b) || a.id.localeCompare(b.id))
        .map((item) => ({ id: item.id, relatedTo: item.relatedTo.slice(0, 3) }));
    },
    async listContactSuggestions(accountId, query, limit = 8, context) {
      const needle = query.trim().toLocaleLowerCase();
      const relations = relatedContacts(accountId, context?.seeds ?? []);
      const candidates = new Map(contacts.map(contact => [contact.email.toLowerCase(), { ...contact }]));
      for (const [email, relation] of relations) {
        if (!candidates.has(email)) candidates.set(email, { email, displayName: relation.displayName, pinned: false, sentCount: 0, receivedCount: 0, lastInteractedAt: "" });
      }
      const savedNames = new Map<string, string | null>();
      for (const profile of savedContactProfiles) {
        for (const email of profile.addresses) {
          savedNames.set(email.toLowerCase(), profile.displayName);
          const previous = candidates.get(email);
          candidates.set(email, { email, displayName: profile.displayName, pinned: profile.favorite,
            sentCount: previous?.sentCount ?? 0, receivedCount: previous?.receivedCount ?? 0,
            lastInteractedAt: previous?.lastInteractedAt ?? "" });
        }
      }
      const matches = [...candidates.values()].filter(
        (contact) => {
          if (suppressedContacts.has(contact.email.toLowerCase())) return false;
          if (context && (contact.email.toLowerCase() === accountId.toLowerCase() || context.excluded.some((email) => email.toLowerCase() === contact.email.toLowerCase()))) return false;
          const email = contact.email.toLocaleLowerCase();
          const domain = email.split("@").at(-1) ?? "";
          return (
            !needle ||
            email.startsWith(needle) ||
            domain.includes(needle) ||
            (contact.displayName?.toLocaleLowerCase().includes(needle) ?? false) ||
            (savedNames.get(email)?.toLocaleLowerCase().includes(needle) ?? false)
          );
        },
      );
      matches.sort(
        (a, b) =>
          Number(b.pinned) - Number(a.pinned) ||
          compareRelations(relations.get(a.email), relations.get(b.email)) ||
          // While typing, saved contacts lead people only in mail history.
          (needle ? Number(savedNames.has(b.email.toLowerCase())) - Number(savedNames.has(a.email.toLowerCase())) : 0) ||
          b.sentCount - a.sentCount ||
          b.receivedCount - a.receivedCount ||
          b.lastInteractedAt.localeCompare(a.lastInteractedAt),
      );
      return structuredClone(matches.slice(0, limit).map((item) => ({ ...item, relatedTo: relations.get(item.email)?.relatedTo.slice(0, 3) })));
    },
    async listInviteeSuggestions(calendarAccount, query, limit, invitees) {
      const accounts = await sources.listAccounts();
      const mailAccount = accounts.find((account) => account.email.toLowerCase() === calendarAccount?.toLowerCase())?.email
        ?? accounts[0]?.email ?? DEMO_ACCOUNT_ID;
      return this.listContactSuggestions(mailAccount, query, limit, {
        seeds: invitees, excluded: calendarAccount ? [...invitees, calendarAccount] : invitees,
      });
    },
    async listContactProfiles(query = "", limit = 500, accountId) {
      const byEmail = new Map<string, ContactProfile>();
      for (const item of contacts.filter((contact) => contact.sentCount > 0 || contact.pinned)) {
        const email = item.email.toLocaleLowerCase();
        if (savedContactProfiles.some((profile) => profile.addresses.includes(email))) continue;
        byEmail.set(email, { id: `derived:${email}`, displayName: item.displayName, role: null, company: null, phone: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: item.pinned, addresses: [email], sentCount: item.sentCount, receivedCount: item.receivedCount, lastInteractedAt: item.lastInteractedAt, birthday: null, keepInTouch: { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null });
      }
      const values = [...savedContactProfiles, ...byEmail.values()].filter((profile) => {
        if (!accountId) return true;
        const matching = sources.threads().filter((thread) => thread.participants.some((raw) => profile.addresses.includes(parseAddress(raw).email.toLocaleLowerCase())));
        return matching.length === 0 || matching.some((thread) => thread.accountId === accountId);
      });
      const needle = query.trim().toLocaleLowerCase();
      const phoneNeedle = /^[\d\s\-().+]+$/.test(needle) && /\d/.test(needle) ? needle.replace(/[\s\-().+]/g, "") : "";
      return structuredClone(values.filter((profile) => !needle || `${profile.displayName ?? ""} ${profile.addresses.join(" ")} ${profile.company ?? ""} ${profile.phone ?? ""} ${profile.role ?? ""} ${profile.location ?? ""} ${profile.bio ?? ""} ${profile.notes ?? ""}`.toLocaleLowerCase().includes(needle) || (!!phoneNeedle && !!profile.phone && profile.phone.replace(/[\s\-().+]/g, "").toLocaleLowerCase().includes(phoneNeedle)))
        .sort((a,b) => Number(b.favorite)-Number(a.favorite) || (b.lastInteractedAt ?? "").localeCompare(a.lastInteractedAt ?? "") || (a.displayName ?? a.addresses[0] ?? "").localeCompare(b.displayName ?? b.addresses[0] ?? "")).slice(0,limit));
    },
    async resolveContactIds(emails) {
      const owners: Record<string, string> = {};
      for (const raw of emails) {
        const email = raw.trim().toLocaleLowerCase();
        const owner = savedContactProfiles.find((profile) => profile.addresses.includes(email));
        if (owner) owners[email] = owner.id;
      }
      return owners;
    },
    async getContactProfile(id) {
      const saved = savedContactProfiles.find((profile) => profile.id === id);
      if (saved) return structuredClone(saved);
      const email = id.startsWith("derived:") ? id.slice(8) : id;
      const suggestion = contacts.find((contact) => contact.email === email);
      return suggestion ? { id: `derived:${email}`, displayName: suggestion.displayName, role: null, company: null, phone: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: suggestion.pinned, addresses: [email], sentCount: suggestion.sentCount, receivedCount: suggestion.receivedCount, lastInteractedAt: suggestion.lastInteractedAt, birthday: null, keepInTouch: { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null } : null;
    },
    async saveContactProfile(request: SaveContactRequest) {
      const addresses = request.addresses.map((address) => address.trim().toLocaleLowerCase());
      const id = request.id && !request.id.startsWith("derived:") ? request.id : `contact:${addresses[0]}`;
      if (addresses.some((address) => savedContactProfiles.some((profile) => profile.id !== id && profile.addresses.includes(address)))) throw new Error("That address already belongs to another saved contact.");
      const previous = savedContactProfiles.find((profile) => profile.id === id);
      const derived = !previous && request.id?.startsWith("derived:") ? contacts.find((contact) => contact.email === addresses[0]) : undefined;
      const phone = request.phone?.trim() || null;
      if (phone) {
        if (phone.length > 64) throw new Error("Phone number is too long");
        if (/[\x00-\x1f\x7f]/.test(phone) || (phone.match(/\d/g)?.length ?? 0) < 3) throw new Error("Enter a valid phone number");
      }
      if (request.birthday && !validDemoBirthday(request.birthday)) throw new Error("Enter a birthday as MM-DD or YYYY-MM-DD");
      // Like the backend, the form never carries keep-in-touch settings: a
      // re-save keeps them, whatever the request object holds.
      const candidate = withKeepInTouchDue({
        id, displayName: request.displayName, role: request.role, company: request.company, phone, location: request.location?.trim() ?? null, bio: request.bio, notes: request.notes,
        links: request.links, photoData: request.photoData, favorite: request.favorite, addresses, birthday: request.birthday?.trim() || null,
        sentCount: previous?.sentCount ?? derived?.sentCount ?? 0, receivedCount: previous?.receivedCount ?? derived?.receivedCount ?? 0, lastInteractedAt: previous?.lastInteractedAt ?? derived?.lastInteractedAt ?? null,
        keepInTouch: previous?.keepInTouch ?? { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null,
      });
      savedContactProfiles = [...savedContactProfiles.filter((profile) => profile.id !== id), candidate];
      return structuredClone(candidate);
    },
    async getContactTimeZone(email) {
      const address = email.trim().toLocaleLowerCase();
      return savedContactProfiles.find((profile) => profile.addresses.includes(address))?.timeZone ?? null;
    },
    async setContactTimeZone(email, displayName, timeZone) {
      const address = email.trim().toLocaleLowerCase();
      const owner = savedContactProfiles.find((profile) => profile.addresses.includes(address));
      if (owner) {
        savedContactProfiles = savedContactProfiles.map((profile) => profile === owner ? { ...profile, timeZone } : profile);
        return;
      }
      if (!timeZone) return;
      const saved = await sources.saveContactProfile({ id: null, displayName, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: [address], birthday: null });
      savedContactProfiles = savedContactProfiles.map((profile) => profile.id === saved.id ? { ...profile, timeZone } : profile);
    },
    async previewContactImport() { throw new Error("Contact file import is available in the desktop app."); },
    async exportContacts() { throw new Error("Contact file export is available in the desktop app."); },
    async importContacts(requests) {
      if (requests.length > 5000) throw new Error("Too many contacts in one import");
      const before = structuredClone(savedContactProfiles);
      let imported = 0, skipped = 0;
      try {
        for (const request of requests) {
          if (request.addresses.some(email => savedContactProfiles.some(profile => profile.addresses.includes(email.trim().toLowerCase())))) { skipped++; continue; }
          await sources.saveContactProfile({ ...request, id: null }); imported++;
        }
      } catch (error) { savedContactProfiles = before; throw error; }
      return { imported, skipped };
    },
    async mergeContacts(targetId, sourceIds) {
      const mergedSources = [...new Set(sourceIds)].sort();
      const target = structuredClone(savedContactProfiles.find(profile => profile.id === targetId));
      if (!target || !mergedSources.length || mergedSources.length > 50 || mergedSources.includes(targetId)) throw new Error("Choose a retained contact and 1 to 50 other saved contacts");
      const join = (first: string | null, second: string | null) => !first ? second : !second || first === second ? first : `${first}\n\n${second}`;
      for (const id of mergedSources) {
        const source = savedContactProfiles.find(profile => profile.id === id);
        if (!source) throw new Error("Saved contact not found");
        const conflicts: string[] = [];
        for (const [key, label] of [["displayName", "Name"], ["role", "Role"], ["company", "Company"], ["phone", "Phone"], ["location", "Location"], ["birthday", "Birthday"]] as const) {
          if (!target[key]) target[key] = source[key] ?? null;
          else if (source[key] && source[key] !== target[key]) conflicts.push(`${label}: ${source[key]}`);
        }
        target.notes = join(join(target.notes, source.notes), conflicts.length ? `Merged profile details:\n${conflicts.join("\n")}` : null);
        target.bio = join(target.bio, source.bio);
        target.addresses = [...new Set([...target.addresses, ...source.addresses])];
        target.links = [...new Set([...target.links, ...source.links])];
        target.favorite ||= source.favorite; target.photoData ??= source.photoData;
        const lastTouchAt = [target.keepInTouch.lastTouchAt, source.keepInTouch.lastTouchAt].filter((value): value is string => !!value).sort((a, b) => Date.parse(b) - Date.parse(a))[0] ?? null;
        if (!target.keepInTouch.intervalDays) target.keepInTouch = structuredClone(source.keepInTouch);
        target.keepInTouch.lastTouchAt = lastTouchAt;
      }
      if ((target.notes?.length ?? 0) > 8000 || (target.bio?.length ?? 0) > 4000 || target.links.length > 20) throw new Error("Combined profile exceeds contact limits. Shorten its notes, bio, or links before merging.");
      savedContactProfiles = [...savedContactProfiles.filter(profile => profile.id !== targetId && !mergedSources.includes(profile.id)), withKeepInTouchDue(target)];
      contactGroups = contactGroups.map(group => ({ ...group, memberIds: [...new Set(group.memberIds.map(id => mergedSources.includes(id) ? targetId : id))] }));
      return structuredClone(withKeepInTouchDue(target));
    },
    async listContactSuppressions() { return [...suppressedContacts].sort(); },
    async setContactSuppressed(raw, suppressed) {
      const email = raw.trim().toLowerCase();
      if (email.length > 320 || !/^[^\s@<>]+@[^\s@<>]+$/.test(email)) throw new Error("Enter one valid email address");
      if (suppressed) suppressedContacts.add(email); else suppressedContacts.delete(email);
    },
    async deleteContactProfile(id) {
      savedContactProfiles = savedContactProfiles.filter((profile) => profile.id !== id);
      contactGroups = contactGroups.map((group) => ({ ...group, memberIds: group.memberIds.filter((member) => member !== id) }));
    },
    async listContactGroups() {
      return [...contactGroups].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }) || a.id.localeCompare(b.id)).map(presentGroup);
    },
    async createContactGroup(name, contactIds = [], emails = [], style = {}) {
      if (contactGroups.length >= MAX_CONTACT_GROUPS) throw new Error(`You can have at most ${MAX_CONTACT_GROUPS} groups`);
      const trimmed = validGroupName(name);
      const { color, icon } = validGroupStyle(style.color, style.icon);
      const now = new Date().toISOString();
      const group: ContactGroup = { id: `group-${crypto.randomUUID()}`, name: trimmed, memberIds: [], color, icon, createdAt: now, updatedAt: now };
      contactGroups = [...contactGroups, group];
      if (!contactIds.length && !emails.length) return presentGroup(group);
      try {
        return await sources.addContactGroupMembers(group.id, contactIds, emails);
      } catch (error) {
        contactGroups = contactGroups.filter((candidate) => candidate.id !== group.id);
        throw error;
      }
    },
    async listContactGroupRecipients() {
      return (await sources.listContactGroups()).map((group) => ({
        id: group.id,
        name: group.name,
        color: group.color ?? null,
        icon: group.icon ?? null,
        members: group.memberIds.flatMap((contactId) => {
          const profile = savedContactProfiles.find((item) => item.id === contactId);
          return profile?.addresses[0] ? [{ contactId, displayName: profile.displayName, email: profile.addresses[0], addresses: [...profile.addresses] }] : [];
        }),
      }));
    },
    async renameContactGroup(id, name) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      const next = { ...group, name: validGroupName(name, id), updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async updateContactGroup(id, changes) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      const next = { ...group, name: validGroupName(changes.name, id), ...validGroupStyle(changes.color, changes.icon), updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async addContactGroupMembers(id, contactIds, emails = []) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      if (contactIds.length + emails.length > MAX_CONTACT_GROUP_MEMBERS) throw new Error(`A group can have at most ${MAX_CONTACT_GROUP_MEMBERS} members`);
      const resolved = await resolveGroupMembers(contactIds, emails);
      const memberIds = [...new Set([...group.memberIds, ...resolved])];
      if (memberIds.length > MAX_CONTACT_GROUP_MEMBERS) throw new Error(`A group can have at most ${MAX_CONTACT_GROUP_MEMBERS} members`);
      const next = { ...group, memberIds, updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async removeContactGroupMembers(id, contactIds) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      const next = { ...group, memberIds: group.memberIds.filter((member) => !contactIds.includes(member)), updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async deleteContactGroup(id) { contactGroups = contactGroups.filter((group) => group.id !== id); },
    async listKeepInTouch() {
      const due = (profile: ContactProfile) => profile.keepInTouchDueAt ? Date.parse(profile.keepInTouchDueAt) : Number.POSITIVE_INFINITY;
      return structuredClone(savedContactProfiles.map(withKeepInTouchDue)
        .filter((profile) => profile.keepInTouch.intervalDays !== null || profile.birthday)
        .sort((a, b) => due(a) - due(b) || (a.displayName ?? "").localeCompare(b.displayName ?? "")));
    },
    async setKeepInTouch(ids, intervalDays) {
      if (!ids.length) throw new Error("Choose at least one contact");
      if (intervalDays !== null && (!Number.isInteger(intervalDays) || intervalDays < 1 || intervalDays > MAX_KEEP_IN_TOUCH_DAYS)) throw new Error(`Keep in touch every 1 to ${MAX_KEEP_IN_TOUCH_DAYS} days`);
      const now = new Date().toISOString();
      const updated: ContactProfile[] = [];
      for (const id of ids) {
        const current = await ensureSavedContact(id);
        const keepInTouch = intervalDays === null
          ? { ...current.keepInTouch, intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null }
          : { ...current.keepInTouch, intervalDays, startedAt: current.keepInTouch.intervalDays === null ? now : current.keepInTouch.startedAt ?? now };
        const next = withKeepInTouchDue({ ...current, keepInTouch });
        savedContactProfiles = savedContactProfiles.map((item) => item.id === next.id ? next : item);
        if (!updated.some((item) => item.id === next.id)) updated.push(next);
      }
      return structuredClone(updated);
    },
    async snoozeKeepInTouch(id, until) {
      const profile = savedContactProfiles.find((item) => item.id === id);
      if (!profile || profile.keepInTouch.intervalDays === null) throw new Error("Turn on keep in touch for this contact before snoozing");
      if (until !== null && !(Date.parse(until) > Date.now())) throw new Error("Choose a snooze date within the next two years");
      const next = withKeepInTouchDue({ ...profile, keepInTouch: { ...profile.keepInTouch, snoozedUntil: until, snoozedAt: until ? new Date().toISOString() : null } });
      savedContactProfiles = savedContactProfiles.map((item) => item.id === id ? next : item);
      return structuredClone(next);
    },
    async markContacted(id) {
      const saved = await ensureSavedContact(id);
      const next = withKeepInTouchDue({ ...saved, keepInTouch: { ...saved.keepInTouch, lastTouchAt: new Date().toISOString(), snoozedUntil: null, snoozedAt: null } });
      savedContactProfiles = savedContactProfiles.map((item) => item.id === next.id ? next : item);
      return structuredClone(next);
    },
    async listContactTasks(id): Promise<ThreadTask[]> {
      const threadIds = new Set((await this.contactTimeline(id, 0, 100)).map((item) => item.threadId));
      const tasks = await sources.listTasks();
      return tasks.filter((task) => task.threadId && threadIds.has(task.threadId) && (task.status === "open" || task.status === "in_progress"));
    },
    async contactGroupTimeline(id, offset = 0, limit = 30, accountId) {
      const group = (await sources.listContactGroups()).find((item) => item.id === id);
      const members = await Promise.all((group?.memberIds ?? []).map((memberId) => sources.getContactProfile(memberId)));
      return timelineForAddresses(members.flatMap((member) => member?.addresses ?? []), offset, Math.min(100, Math.max(1, limit)), accountId);
    },
    async contactTimeline(id, offset = 0, limit = 30, accountId): Promise<ContactTimelineItem[]> {
      const profile = await sources.getContactProfile(id);
      if (!profile) return [];
      return timelineForAddresses(profile.addresses, offset, limit, accountId);
    },
    async contactActivity(id): Promise<ContactActivity> {
      const profile = await sources.getContactProfile(id);
      const target = new Set((profile?.addresses ?? []).map((address) => address.toLocaleLowerCase()));
      const sent: string[] = [];
      const received: string[] = [];
      const threadIds = new Set<string>();
      for (const thread of sources.threads()) {
        for (const message of (await sources.getThread(thread.id)).messages) {
          const sender = parseAddress(message.sender).email.toLocaleLowerCase();
          const toTarget = message.recipients.flatMap(splitAddressList).some((raw) => target.has(parseAddress(raw).email.toLocaleLowerCase()));
          if (target.has(sender)) received.push(message.sentAt);
          else if (sender === thread.accountId.toLocaleLowerCase() && toTarget) sent.push(message.sentAt);
          else continue;
          threadIds.add(thread.id);
        }
      }
      const all = [...sent, ...received].sort();
      return {
        sentCount: sent.length,
        receivedCount: received.length,
        threadCount: threadIds.size,
        firstAt: all[0] ?? null,
        lastSentAt: sent.sort().at(-1) ?? null,
        recentReceivedAt: received.sort().reverse().slice(0, 24),
      };
    },
    /** Mirrors `Database::sender_history` over the in-memory mailbox. */
    async senderHistory(accountId, email, limit = 50): Promise<SenderHistory> {
      const target = email.trim().toLocaleLowerCase();
      const received = sources.threads().filter((thread) => thread.accountId === accountId)
        .flatMap((thread) => sources.messagesFor(thread)
          .filter((message) => parseAddress(message.sender).email.toLocaleLowerCase() === target)
          .map((message) => ({ thread, message })))
        .sort((left, right) => right.message.sentAt.localeCompare(left.message.sentAt));
      const listed: SenderHistory["threads"] = [];
      const inbox: string[] = [];
      for (const { thread, message } of received) {
        if (!thread.archived && !thread.trashed && !inbox.includes(thread.id)) inbox.push(thread.id);
        if (!thread.trashed && listed.length < limit && !listed.some((item) => item.threadId === thread.id)) {
          listed.push({ threadId: thread.id, subject: thread.subject, snippet: thread.snippet, sentAt: message.sentAt });
        }
      }
      const sent = sources.threads().filter((thread) => thread.accountId === accountId).flatMap(sources.messagesFor)
        .filter((message) => parseAddress(message.sender).email.toLocaleLowerCase() === accountId.toLocaleLowerCase()
          && message.recipients.flatMap(splitAddressList).some((raw) => parseAddress(raw).email.toLocaleLowerCase() === target))
        .map((message) => message.sentAt).sort();
      return {
        receivedCount: received.length,
        readCount: received.filter(({ message }) => !message.unread).length,
        firstAt: received.at(-1)?.message.sentAt ?? null,
        lastSentAt: sent.at(-1) ?? null,
        recentReceivedAt: received.slice(0, 24).map(({ message }) => message.sentAt),
        inboxThreadIds: inbox,
        threads: listed,
      };
    },
    async listSenderRules(): Promise<SenderRule[]> {
      return structuredClone(senderRules);
    },
    /** Mirrors `Database::mute_sender`; the preview has no sync to apply rules to new mail. */
    async muteSender(accountId, matchKind, matchValue, archiveThreadIds): Promise<MuteResult> {
      const value = matchValue.trim().toLocaleLowerCase().replace(/^@/, "");
      if (matchKind === "address" ? !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(value) : !/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(value)) {
        throw new Error(matchKind === "address" ? "Mute needs a complete email address" : "Mute needs a domain such as example.com");
      }
      let rule = senderRules.find((item) => item.accountId === accountId && item.matchKind === matchKind && item.matchValue === value);
      if (!rule) {
        rule = { id: crypto.randomUUID(), accountId, matchKind, matchValue: value, action: "mute", createdAt: new Date().toISOString() };
        senderRules.push(rule);
      }
      const archivedThreadIds: string[] = [];
      const unreadThreadIds: string[] = [];
      for (const id of new Set(archiveThreadIds)) {
        const thread = sources.threads().find((item) => item.id === id && item.accountId === accountId && !item.archived && !item.trashed);
        if (!thread) continue;
        if (thread.unread) unreadThreadIds.push(id);
        await sources.mutateThreads([{ kind: "read", threadId: id, value: true }, { kind: "archive", threadId: id, value: true }]);
        archivedThreadIds.push(id);
      }
      return { rule: structuredClone(rule), archivedThreadIds, unreadThreadIds };
    },
    async deleteSenderRule(id) {
      senderRules = senderRules.filter((rule) => rule.id !== id);
    },
    /** The preview has no stored headers; every sample sender reads as verified. */
    async cachedMessageTrust() { return null; },
    async messageTrust(messageId): Promise<MessageTrust | null> {
      const message = sources.findMessage(messageId);
      if (!message) return null;
      const domain = parseAddress(message.sender).email.split("@")[1]?.toLocaleLowerCase() ?? "";
      if (!domain) return null;
      return {
        fromDomain: domain,
        authentication: { spf: null, dkim: "pass", dmarc: "pass", dkimDomains: [domain], spfDomains: [], dkimAligned: true },
        replyTo: null,
        smime: null,
      };
    },
    /** The preview checks nothing on the network, so an explicit check reads the same. */
    async checkMessageTrust(messageId) {
      return this.messageTrust(messageId);
    },
    /** Read from the sample conversations and saved contacts, as the app reads its cache. */
    async senderFamiliarity(messageId, email, name): Promise<SenderFamiliarity> {
      const address = email.trim().toLocaleLowerCase();
      const own = new Set(sources.accounts().map((account) => account.email.toLocaleLowerCase()));
      const all = sources.threads().flatMap(sources.messagesFor);
      const sent = all.filter((message) => own.has(parseAddress(message.sender).email.toLocaleLowerCase()));
      const toAddress = sent.filter((message) => message.recipients.some((recipient) => parseAddress(recipient).email.toLocaleLowerCase() === address))
        .sort((left, right) => left.sentAt.localeCompare(right.sentAt));
      const current = sources.findMessage(messageId);
      const contact = savedContactProfiles.find((profile) => profile.addresses.some((item) => item.toLocaleLowerCase() === address));
      const folded = name.trim().toLocaleLowerCase();
      const knownAddresses = new Set([
        ...sent.flatMap((message) => message.recipients.map((recipient) => parseAddress(recipient).email.toLocaleLowerCase())),
        ...savedContactProfiles.flatMap((profile) => profile.addresses.map((item) => item.toLocaleLowerCase())),
      ]);
      const earlier = all
        .filter((message) => message.id !== messageId && parseAddress(message.sender).email.toLocaleLowerCase() === address && (!current || message.sentAt < current.sentAt))
        .sort((left, right) => left.sentAt.localeCompare(right.sentAt));
      return {
        sentCount: toAddress.length,
        firstSentAt: toAddress[0]?.sentAt ?? null,
        firstReceivedAt: earlier[0]?.sentAt ?? null,
        receivedBefore: all.some((message) => message.id !== messageId && parseAddress(message.sender).email.toLocaleLowerCase() === address
          && (!current || message.sentAt < current.sentAt)),
        contactName: contact?.displayName ?? null,
        nameMatches: folded.includes(" ") ? savedContactProfiles
          .filter((profile) => profile.displayName?.trim().toLocaleLowerCase() === folded)
          .flatMap((profile) => profile.addresses.map((item) => item.toLocaleLowerCase()))
          .filter((item) => item !== address).slice(0, 3) : [],
        knownDomains: [...new Set([...knownAddresses].flatMap((item) => {
          const domain = item.split("@")[1];
          return domain ? [domain] : [];
        }))].sort(),
        deliveryPatterns: structuredClone(deliveryPatterns.filter((pattern) => pattern.accountId === sources.threads().find((thread) => thread.id === current?.threadId)?.accountId && pattern.requester === address)),
      };
    },
    async confirmSenderDelivery(messageId, linkOrigins) {
      const message = sources.findMessage(messageId);
      const thread = sources.threads().find((item) => item.id === message?.threadId);
      if (!message || !thread) throw new Error("Email not found");
      const senderEmail = parseAddress(message.sender).email.toLocaleLowerCase();
      const origins = [...new Set(linkOrigins.map((origin) => new URL(origin).origin))].sort();
      if (!deliveryPatterns.some((pattern) => pattern.accountId === thread.accountId && pattern.requester === senderEmail && JSON.stringify(pattern.linkOrigins) === JSON.stringify(origins))) {
        deliveryPatterns.push({ id: crypto.randomUUID(), accountId: thread.accountId, requester: senderEmail, senderEmail, replyTo: null, linkOrigins: origins, authenticated: true, sourceMessageId: messageId, confirmedAt: new Date().toISOString() });
      }
    },
    async forgetSenderDelivery(id) {
      deliveryPatterns = deliveryPatterns.filter((pattern) => pattern.id !== id);
    },
    async contextCandidates(query) {
      const words=query.terms.map((term) => term.toLocaleLowerCase());
      const sourceThreads=query.sourceMessageId ? sources.threads().filter((thread) => query.accountIds.includes(thread.accountId) && !thread.trashed && sources.messagesFor(thread).some((message) => message.id===query.sourceMessageId)) : [];
      const sourceId=sourceThreads.length===1 ? sourceThreads[0]!.id : undefined;
      return sources.threads().filter((thread) => query.accountIds.includes(thread.accountId) && !thread.trashed && !thread.labels.includes("SPAM")
        && (thread.id===query.threadId || thread.id===sourceId || words.some((term) => `${thread.subject} ${thread.snippet}`.toLocaleLowerCase().includes(term))
          || sources.messagesFor(thread).some((message) => [message.sender,...message.recipients].some((address) => query.attendees.includes(parseAddress(address).email.toLocaleLowerCase()))))
        && (query.threadId || thread.id===sourceId || ((!query.after || thread.lastMessageAt>=query.after) && (!query.before || thread.lastMessageAt<query.before))))
        .sort((a,b) => Number(b.id===(query.threadId ?? sourceId))-Number(a.id===(query.threadId ?? sourceId)) || b.lastMessageAt.localeCompare(a.lastMessageAt) || a.id.localeCompare(b.id))
        .slice(0,120).map((thread) => ({threadId:thread.id, accountId:thread.accountId, subject:thread.subject, sentAt:thread.lastMessageAt,
          participants:sources.messagesFor(thread).flatMap((message) => [message.sender,...message.recipients]), source:thread.id===sourceId}));
    },
    async listFiles(query) {
      const files: WorkspaceFile[]=[];
      let hiddenCalendar=0;
      for (const thread of sources.threads()) {
        if (!query.accountIds.includes(thread.accountId) || thread.trashed || thread.labels.includes("SPAM") || (query.threadId && thread.id!==query.threadId) || (query.threadIds && !query.threadIds.includes(thread.id))) continue;
        for (const message of sources.messagesFor(thread)) {
          const direction=parseAddress(message.sender).email.toLocaleLowerCase()===thread.accountId.toLocaleLowerCase() ? "sent" : "received";
          for (const attachment of message.attachments) {
            const starred=fileStars.has(JSON.stringify([message.id,attachment.id]));
            const kind=isCalendarAttachment(attachment) ? "calendar" : attachmentKind(attachment.filename,attachment.mimeType);
            const searchable=kind==="calendar" ? `${attachment.filename}\n${thread.subject}` : attachment.filename;
            if (attachment.inline || (query.starred && !starred) || (query.search && !searchable.toLocaleLowerCase().includes(query.search.toLocaleLowerCase()))
              || (query.sender && !message.sender.toLocaleLowerCase().includes(query.sender.toLocaleLowerCase())) || (query.type && kind!==query.type)
              || (query.direction && direction!==query.direction) || (query.after && message.sentAt<query.after) || (query.before && message.sentAt>=query.before)) continue;
            if (query.excludeCalendar && kind==="calendar") { hiddenCalendar++; continue; }
            files.push({accountId:thread.accountId,messageId:message.id,threadId:thread.id,subject:thread.subject,sentAt:message.sentAt,sender:message.sender,direction,attachment,starred,availability:"unknown"});
          }
        }
      }
      files.sort((a,b) => Number(b.messageId===query.priorityMessageId)-Number(a.messageId===query.priorityMessageId) || (query.prioritizeStarred ? Number(b.starred)-Number(a.starred) : 0) || b.sentAt.localeCompare(a.sentAt) || a.messageId.localeCompare(b.messageId) || a.attachment.id.localeCompare(b.attachment.id));
      return structuredClone({files:files.slice(query.offset ?? 0,(query.offset ?? 0)+(query.limit ?? 50)),total:files.length,hiddenCalendar});
    },
    async fileStars(messageIds) { return [...fileStars].map((key) => JSON.parse(key) as [string,string]).filter(([messageId]) => messageIds.includes(messageId)); },
    async setFileStar(accountId,messageId,attachmentId,starred) {
      const thread=sources.threads().find((thread) => (accountId===undefined || thread.accountId===accountId) && sources.messagesFor(thread).some((message) => message.id===messageId && message.attachments.some((attachment) => attachment.id===attachmentId && !attachment.inline)));
      if (!thread) throw new Error("Attachment not found");
      const key=JSON.stringify([messageId,attachmentId]);
      if (starred) fileStars.add(key); else fileStars.delete(key);
      try { localStorage.setItem("threestrands.demo.fileStars",JSON.stringify([...fileStars])); } catch { /* Keep the session usable without storage. */ }
    },
    async contactFiles(id, limit) {
      const profile = await sources.getContactProfile(id);
      const target = new Set((profile?.addresses ?? []).map((address) => address.toLocaleLowerCase()));
      const files: ContactFile[] = [];
      for (const thread of sources.threads()) {
        for (const message of (await sources.getThread(thread.id)).messages) {
          if (!target.has(parseAddress(message.sender).email.toLocaleLowerCase())) continue;
          for (const attachment of message.attachments) {
            if (!attachment.inline && !isCalendarAttachment(attachment)) files.push({ messageId: message.id, threadId: thread.id, subject: thread.subject, sentAt: message.sentAt, attachment });
          }
        }
      }
      files.sort((left, right) => right.sentAt.localeCompare(left.sentAt));
      return structuredClone({ files: files.slice(0, limit), total: files.length });
    },
    async enrichContact() { return { suggestions: [], messagesReviewed: 0, hasMore: false }; },
    async pinContact(_accountId, email, displayName) {
      const normalized = email.trim().toLocaleLowerCase();
      const existing = contacts.find((contact) => contact.email === normalized);
      if (existing) {
        existing.pinned = true;
        if (displayName) existing.displayName = displayName;
      } else {
        contacts = [
          ...contacts,
          {
            email: normalized,
            displayName,
            sentCount: 0,
            receivedCount: 0,
            lastInteractedAt: new Date().toISOString(),
            pinned: true,
          },
        ];
      }
    },
    async unpinContact(_accountId, email) {
      const normalized = email.trim().toLocaleLowerCase();
      contacts = contacts
        .map((contact) => (contact.email === normalized ? { ...contact, pinned: false } : contact))
        .filter((contact) => contact.pinned || contact.sentCount > 0 || contact.receivedCount > 0);
    },
    async unsubscribe(messageId): Promise<UnsubscribeResult> {
      const methods = sources.findMessage(messageId)?.unsubscribe?.methods ?? [];
      if (methods.length === 0) {
        throw new Error("This message has no unsubscribe option");
      }
      return methods.includes("oneClick")
        ? { method: "oneClick", outcome: "requested", httpStatus: 200 }
        : { method: methods[0]!, outcome: "opened", httpStatus: null };
    },
  };
}

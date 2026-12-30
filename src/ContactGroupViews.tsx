import { useEffect, useId, useRef, useState } from "react";
import { useStableValue } from "./useStableValue";
import { Check, Mail, Pencil, Plus, Trash, UserPlus, X } from "lucide-react";
import { Modal } from "./AppChrome";
import type { ContactGroup, ContactGroupStyle, ContactProfile } from "./domain";
import { GroupAvatar, GroupStylePicker, normalizeGroupColor, normalizeGroupIcon } from "./contactGroupStyle";
import { mailClient } from "./data/client";
import { errorMessage, logBackgroundFailure } from "./errors";
import { FindOrCreatePicker } from "./FindOrCreatePicker";
import { InlineConfirm } from "./InlineConfirm";
import { ICON_SIZE } from "./iconSizes";
import { MAX_CONTACT_GROUP_NAME, groupCandidates, groupMembers, groupToLine, memberCountLabel, typedAddress } from "./contactGroups";
import { splitAddressList } from "./emailAddress";

const contactName = (profile: ContactProfile) => profile.displayName || profile.addresses[0] || "Unnamed contact";

function ContactAvatar({ profile }: { profile: ContactProfile }) {
  return <span className="contact-avatar small">
    {profile.photoData ? <img src={`data:image/jpeg;base64,${profile.photoData}`} alt="" /> : <span>{contactName(profile).slice(0, 1).toLocaleUpperCase()}</span>}
  </span>;
}

/**
 * The Groups view's list pane: every group by name. While `creating` (the
 * header's New Group), a modal names the new group.
 */
export function ContactGroupList({
  groups,
  selectedId,
  busy,
  searching,
  creating,
  error,
  onCreatingChange,
  onSelect,
  onCreate,
}: {
  groups: readonly ContactGroup[];
  selectedId: string | null;
  busy: boolean;
  searching: boolean;
  creating: boolean;
  /** The workspace's latest group-action failure, shown inside the dialog. */
  error?: string | null;
  onCreatingChange(creating: boolean): void;
  onSelect(id: string): void;
  onCreate(name: string, style: ContactGroupStyle): Promise<boolean>;
}) {
  const setCreating = onCreatingChange;
  const [name, setName] = useState("");
  const [color, setColor] = useState<string | null>(null);
  const [icon, setIcon] = useState<string | null>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  // The workspace error may be left over from another action; show it only after this dialog submits.
  const [submitted, setSubmitted] = useState(false);
  const close = () => {
    setCreating(false);
    setName("");
    setColor(null);
    setIcon(null);
    setSubmitted(false);
  };
  const submit = async () => {
    if (busy || !name.trim()) return;
    setSubmitted(true);
    if (await onCreate(name, { color, icon })) close();
  };
  return <>
    <p className="contacts-sort-hint">By name</p>
    {creating ? <Modal title="New Group" dismissible={!busy} initialFocusRef={nameRef} onClose={close}>
      <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void submit(); }}>
        <label><span>Group Name</span><input
          ref={nameRef}
          placeholder="Group name"
          maxLength={MAX_CONTACT_GROUP_NAME}
          value={name}
          disabled={busy}
          onChange={(event) => setName(event.target.value)}
        /></label>
        <GroupStylePicker color={color} icon={icon} onColorChange={setColor} onIconChange={setIcon} disabled={busy} />
        {submitted && error ? <p className="contacts-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">
          <button type="button" className="btn" disabled={busy} onClick={close}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={busy || !name.trim()}>Create Group</button>
        </div>
      </form>
    </Modal> : null}
    <div className="contacts-list">
      {groups.length ? <section className="contact-list-group" aria-label="Groups"><h2>Groups</h2>
        {groups.map((group) => <button
          key={group.id}
          type="button"
          data-mailbox-tab-shortcut
          className={`contact-list-item${selectedId === group.id ? " selected" : ""}`}
          aria-pressed={selectedId === group.id}
          onClick={() => onSelect(group.id)}
        >
          <GroupAvatar color={group.color} icon={group.icon} />
          <span className="contact-list-copy"><strong>{group.name}</strong><small>{memberCountLabel(group.memberIds.length)}</small></span>
        </button>)}
      </section> : null}
    </div>
    {!groups.length && !creating ? <p className="contacts-empty">{searching ? "No groups match this search." : "No groups yet. Use New Group, or Select in All Contacts to add several people to a group at once."}</p> : null}
  </>;
}

/** One group: email it, edit its name and style, see and change its members, or delete it. */
export function ContactGroupDetail({
  group,
  profiles,
  busy,
  error,
  onOpenContact,
  onCompose,
  onUpdate,
  onDelete,
  onAddMembers,
  onRemoveMember,
}: {
  group: ContactGroup;
  /** Every contact the address book knows, saved and mail-derived. */
  profiles: readonly ContactProfile[];
  busy: boolean;
  /** The workspace's latest group-action failure, shown inside the edit dialog. */
  error?: string | null;
  onOpenContact(id: string): void;
  /** Opens a new message addressed to `to`; absent where compose isn't reachable. */
  onCompose?(to: string): void;
  onUpdate(changes: { name: string; color: string | null; icon: string | null }): Promise<boolean>;
  onDelete(): Promise<void>;
  onAddMembers(contactIds: string[], emails: string[]): Promise<void>;
  onRemoveMember(contactId: string): Promise<void>;
}) {
  const [editing, setEditing] = useState(false);
  // As in the New Group dialog: show the workspace error only after this dialog submits.
  const [editSubmitted, setEditSubmitted] = useState(false);
  const [draftName, setDraftName] = useState(group.name);
  const [draftColor, setDraftColor] = useState<string | null>(null);
  const [draftIcon, setDraftIcon] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [adding, setAdding] = useState(false);
  const nameRef = useRef<HTMLInputElement>(null);
  // The dialog opens with the current name selected, ready to retype.
  useEffect(() => { if (editing) nameRef.current?.select(); }, [editing]);
  const members = groupMembers(group, profiles);
  const toLine = groupToLine(group, profiles);
  const openEdit = () => {
    setDraftName(group.name);
    setDraftColor(normalizeGroupColor(group.color));
    setDraftIcon(normalizeGroupIcon(group.icon));
    setEditSubmitted(false);
    setEditing(true);
  };
  const closeEdit = () => setEditing(false);
  const save = async () => {
    if (busy || !draftName.trim()) return;
    const unchanged = draftName.trim() === group.name
      && draftColor === normalizeGroupColor(group.color)
      && draftIcon === normalizeGroupIcon(group.icon);
    if (unchanged) {
      setEditing(false);
      return;
    }
    setEditSubmitted(true);
    if (await onUpdate({ name: draftName, color: draftColor, icon: draftIcon })) setEditing(false);
  };
  return <div className="contact-group-detail">
    <div className="contact-profile-top">
      <div className="contact-identity">
        <GroupAvatar large color={group.color} icon={group.icon} />
        <div>
          <h2 className="contact-name-input">{group.name}</h2>
          <p className="contact-identity-meta">{memberCountLabel(members.length)}</p>
        </div>
      </div>
      <div className="contact-profile-actions">
        {onCompose ? <button type="button" className="btn btn-sm" disabled={busy || !toLine} onClick={() => onCompose(toLine)}><Mail size={ICON_SIZE.sm} />Email Group</button> : null}
        <button type="button" className="btn btn-sm" disabled={busy} onClick={openEdit}><Pencil size={ICON_SIZE.sm} />Edit…</button>
        <button type="button" className="btn btn-sm" disabled={busy} onClick={() => setAdding(true)}><UserPlus size={ICON_SIZE.sm} />Add Members</button>
        <button type="button" className="btn-icon" aria-label="Delete Group" disabled={busy} onClick={() => setConfirmDelete(true)}><Trash size={ICON_SIZE.lg} /></button>
      </div>
    </div>
    {confirmDelete ? <InlineConfirm
      ariaLabel="Delete group"
      cancelLabel="Cancel"
      onCancel={() => setConfirmDelete(false)}
      disabled={busy}
      actions={[{ label: "Delete Group", className: "btn-danger", onClick: () => void onDelete() }]}
    >Delete “{group.name}”? Its contacts stay in your address book.</InlineConfirm> : null}
    {editing ? <Modal title="Edit Group" dismissible={!busy} initialFocusRef={nameRef} onClose={closeEdit}>
      <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void save(); }}>
        <label><span>Group Name</span><input
          ref={nameRef}
          maxLength={MAX_CONTACT_GROUP_NAME}
          value={draftName}
          disabled={busy}
          onChange={(event) => setDraftName(event.target.value)}
        /></label>
        <GroupStylePicker color={draftColor} icon={draftIcon} onColorChange={setDraftColor} onIconChange={setDraftIcon} disabled={busy} />
        {editSubmitted && error ? <p className="contacts-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">
          <button type="button" className="btn" disabled={busy} onClick={closeEdit}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={busy || !draftName.trim()}>Save</button>
        </div>
      </form>
    </Modal> : null}
    <section className="contact-group-members" aria-label="Members">
      {members.length ? members.map((member) => <div key={member.id} className="contact-group-member">
        <button type="button" className="contact-list-item" onClick={() => onOpenContact(member.id)}>
          <ContactAvatar profile={member} />
          <span className="contact-list-copy"><strong>{contactName(member)}</strong><small>{member.addresses[0]}</small></span>
        </button>
        <button type="button" className="btn-icon btn-icon-sm" aria-label={`Remove ${contactName(member)} from ${group.name}`} disabled={busy} onClick={() => void onRemoveMember(member.id)}><X size={ICON_SIZE.sm} /></button>
      </div>) : <p className="contacts-empty">No members yet. Add contacts, or type an email address to add someone new.</p>}
    </section>
    {adding ? <ContactMemberPicker group={group} profiles={profiles} onAdd={onAddMembers} onClose={() => setAdding(false)} /> : null}
  </div>;
}

/**
 * Collects several members, then adds them in one call. Choosing a contact
 * toggles it; a typed or pasted address (or a comma-separated list of them)
 * joins the selection as a new contact unless it is already in the book.
 */
export function ContactMemberPicker({
  group,
  profiles,
  onAdd,
  onClose,
}: {
  group: ContactGroup;
  profiles: readonly ContactProfile[];
  onAdd(contactIds: string[], emails: string[]): Promise<void>;
  onClose(): void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [contactIds, setContactIds] = useState<string[]>([]);
  const [emails, setEmails] = useState<string[]>([]);
  const listId = useId();
  const [rankings, setRankings] = useState<import("./domain").ContactGroupSuggestion[]>([]);
  // The group can arrive as a new but equal object; re-rank only when what is ranked changes.
  const ranked = useStableValue({ groupId: group.id, memberIds: group.memberIds, contactIds, emails });
  useEffect(() => {
    let active = true;
    setRankings([]);
    if (ranked.memberIds.length || ranked.contactIds.length || ranked.emails.length) {
      const timer = setTimeout(() => {
        void mailClient.rankContactGroupCandidates(ranked.groupId, ranked.contactIds, ranked.emails).then((items) => {
          if (active) setRankings(items);
        }).catch(logBackgroundFailure("Group contact suggestions"));
      }, 150);
      return () => { active = false; clearTimeout(timer); };
    }
    return undefined;
    // Profiles can refresh after a save, merge, or connected address-book update.
  }, [ranked, profiles]);
  const rankById = new Map(rankings.map((item, index) => [item.id, index]));
  const reasonById = new Map(rankings.map((item) => [item.id, item.relatedTo]));
  const namesByEmail = new Map(profiles.flatMap((profile) => profile.addresses.map((email) =>
    [email.toLowerCase(), profile.displayName?.trim() || email] as const)));
  const relatedName = (email: string) => namesByEmail.get(email.toLowerCase()) ?? email;
  const compactReason = (related: string[]) => {
    const first = related[0];
    if (first === undefined) return "";
    const others = related.length - 1;
    return `Often emailed with ${relatedName(first)}${others ? ` and ${others} ${others === 1 ? "other" : "others"}` : ""}`;
  };
  const candidates = groupCandidates(group, profiles).sort((a, b) =>
    Number(b.favorite) - Number(a.favorite) ||
    (rankById.get(a.id) ?? Number.MAX_SAFE_INTEGER) - (rankById.get(b.id) ?? Number.MAX_SAFE_INTEGER));
  const members = groupMembers(group, profiles);
  const owns = (profile: ContactProfile, email: string) => profile.addresses.some((address) => address.toLowerCase() === email);
  const memberFor = (email: string) => members.find((profile) => owns(profile, email));
  const chosen = contactIds.flatMap((id) => candidates.find((profile) => profile.id === id) ?? []);
  const count = contactIds.length + emails.length;
  const select = (id: string) => setContactIds((current) => current.includes(id) ? current : [...current, id]);
  const toggle = (id: string) => setContactIds((current) => current.includes(id) ? current.filter((value) => value !== id) : [...current, id]);
  const removeLast = () => {
    if (emails.length) setEmails((current) => current.slice(0, -1));
    else setContactIds((current) => current.slice(0, -1));
  };
  const takeTyped = (query: string) => {
    const parsed = splitAddressList(query).map((segment) => ({ segment: segment.trim(), email: typedAddress(segment) })).filter((item) => item.segment);
    const invalid = parsed.filter((item) => !item.email).map((item) => item.segment);
    if (!parsed.length || invalid.length) {
      setError(invalid.length > 1 || parsed.length > 1
        ? `These aren't full email addresses: ${invalid.join(", ")}`
        : "Type a full email address, such as name@example.com, to add someone new.");
      return false;
    }
    setError(null);
    const already: string[] = [];
    for (const { email } of parsed) {
      const member = memberFor(email!);
      if (member) {
        if (!already.includes(contactName(member))) already.push(contactName(member));
        continue;
      }
      // An address that belongs to a listed contact selects that contact.
      const owner = candidates.find((profile) => owns(profile, email!));
      if (owner) select(owner.id);
      else setEmails((current) => current.includes(email!) ? current : [...current, email!]);
    }
    if (already.length) setError(`Already in this group: ${already.join(", ")}`);
    return undefined;
  };
  const submit = async () => {
    if (busy || !count) return;
    setBusy(true);
    setError(null);
    try {
      await onAdd(contactIds, emails);
      onClose();
    } catch (reason) {
      setError(errorMessage(reason));
      setBusy(false);
    }
  };
  const tokens = count ? <span className="contact-member-selection" aria-label="Selected Members" role="group">
    {chosen.map((profile) => <span key={profile.id} className="recipient-chip">
      <span className="recipient-chip-label">{contactName(profile)}</span>
      <button type="button" className="recipient-chip-remove" aria-label={`Unselect ${contactName(profile)}`} onClick={() => toggle(profile.id)}><X size={ICON_SIZE.xs} /></button>
    </span>)}
    {emails.map((email) => <span key={email} className="recipient-chip">
      <span className="recipient-chip-label">{email}</span>
      <button type="button" className="recipient-chip-remove" aria-label={`Unselect ${email}`} onClick={() => setEmails((current) => current.filter((value) => value !== email))}><X size={ICON_SIZE.xs} /></button>
    </span>)}
  </span> : undefined;
  const label = busy ? "Adding…" : count ? `Add ${count} ${count === 1 ? "Member" : "Members"}` : "Add Members";
  return <Modal title={`Add Members to ${group.name}`} className="contact-member-modal" onClose={onClose}>
    <div className="contact-member-picker">
    <FindOrCreatePicker
      items={candidates}
      multiple
      searchHint={<p className="contact-member-hint" id={`${listId}-context`}>Suggestions use email history across accounts on this device.</p>}
      renderActiveItemDetails={(profile) => {
        const related = reasonById.get(profile.id);
        return related?.length ? <p className="contact-member-evidence">
          <strong>{contactName(profile)}</strong>: Often emailed with {related.map((email) => {
            const name = relatedName(email);
            return name.toLowerCase() === email.toLowerCase() ? email : `${name} (${email})`;
          }).join(", ")}
        </p> : null;
      }}
      getItemKey={(profile) => profile.id}
      getSearchText={(profile) => `${profile.displayName ?? ""} ${profile.addresses.join(" ")}`}
      placeholder="Find contacts, or type or paste email addresses"
      ariaLabel="Find Contacts to Add"
      ariaDescribedBy={`${listId}-context`}
      listId={listId}
      listLabel="Contacts"
      emptyMessage="Everyone in your address book is already in this group. Type an email address to add someone new."
      clearOnPick
      tokens={tokens}
      onRemoveLastToken={removeLast}
      isExactMatch={(profile, query) => {
        const email = splitAddressList(query).length === 1 ? typedAddress(query) : null;
        return email ? owns(profile, email) : (profile.displayName ?? "").toLowerCase() === query.toLowerCase();
      }}
      notice={(query) => {
        const email = splitAddressList(query).length === 1 ? typedAddress(query) : null;
        const member = email ? memberFor(email) : undefined;
        return member ? <>{contactName(member)} is already in this group</> : null;
      }}
      createLabel={createText}
      // A full address typed for a contact selects it rather than toggling it off.
      onSelect={(profile, query) => typedAddress(query) ? select(profile.id) : toggle(profile.id)}
      onCreate={takeTyped}
      renderCreateItem={(query, option) => {
        const text = createText(query);
        return <div
          key="create"
          id={option.id}
          role="option"
          aria-label={text}
          aria-selected={false}
          className={`find-or-create-create${option.active ? " highlighted" : ""}`}
          onMouseEnter={option.onMouseEnter}
          onClick={option.onClick}
        >
          <span className="label-option-name"><Plus size={ICON_SIZE.sm} />{text}</span>
        </div>;
      }}
      renderItem={(profile, option) => {
        const checked = contactIds.includes(profile.id);
        const related = reasonById.get(profile.id);
        return <div
          key={profile.id}
          id={option.id}
          role="option"
          aria-label={checked ? `${contactName(profile)}, selected` : contactName(profile)}
          aria-selected={checked}
          className={`contact-member-option${option.active ? " highlighted" : ""}${checked ? " is-selected" : ""}`}
          onMouseDown={(event) => event.preventDefault()}
          onMouseEnter={option.onMouseEnter}
          onClick={option.onClick}
        >
          <span className="contact-member-check" aria-hidden="true">{checked ? <Check size={ICON_SIZE.xs} /> : null}</span>
          <span className="contact-member-person">
            <span className="contact-member-name">{contactName(profile)}</span>
            {profile.displayName ? <span className="contact-member-email">{profile.addresses[0]}</span> : null}
            {related?.length ? <span className="contact-member-reason">{compactReason(related)}</span> : null}
          </span>
        </div>;
      }}
    />
    <div className="modal-form contact-member-footer">
      {error ? <p className="contacts-error" role="alert">{error}</p> : null}
      <div className="modal-form-actions">
        <button type="button" className="btn" onClick={onClose}>Cancel</button>
        <button type="button" className="btn btn-primary" disabled={busy || !count} onClick={() => void submit()}>{label}</button>
      </div>
    </div>
    </div>
  </Modal>;
}

function createText(query: string): string {
  const typed = splitAddressList(query).map(typedAddress);
  if (typed.length > 1 && typed.every(Boolean)) return `Add ${typed.length} email addresses`;
  return typed.length === 1 && typed[0] ? `Add new contact “${typed[0]}”` : "Type a full email address to add someone new";
}

/** Picks a group to add contacts to, or names a new one. */
export function ContactGroupPicker({
  title,
  groups,
  currentIds = [],
  onPick,
  onCreate,
  onClose,
}: {
  title: string;
  groups: readonly ContactGroup[];
  /** Groups that already hold every chosen contact; shown checked. */
  currentIds?: readonly string[];
  onPick(groupId: string): Promise<void>;
  onCreate(name: string): Promise<void>;
  onClose(): void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const listId = useId();
  const run = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await work();
      onClose();
    } catch (reason) {
      setError(errorMessage(reason));
      setBusy(false);
    }
  };
  return <Modal title={title} className="goal-link-modal" onClose={onClose}>
    <FindOrCreatePicker
      items={[...groups]}
      getSearchText={(group) => group.name}
      placeholder="Find a group, or name a new one"
      ariaLabel="Find or create a group"
      listId={listId}
      listLabel="Groups"
      emptyMessage="No groups yet. Type a name to create one."
      createLabel={(name) => <>Create group “{name}”</>}
      onSelect={(group) => void run(() => onPick(group.id))}
      onCreate={(name) => void run(() => onCreate(name))}
      renderItem={(group, option) => {
        const current = currentIds.includes(group.id);
        return <div
          key={group.id}
          id={option.id}
          role="option"
          aria-label={current ? `${group.name}, already added` : group.name}
          aria-selected={option.active}
          className={option.active ? "highlighted" : undefined}
          onMouseEnter={option.onMouseEnter}
          onClick={option.onClick}
        >
          <span className="label-option-name">
            {current ? <Check size={ICON_SIZE.sm} /> : <span className="label-option-check-spacer" />}
            {group.name}
          </span>
          <small className="contact-group-option-detail">{memberCountLabel(group.memberIds.length)}</small>
        </div>;
      }}
    />
    {error ? <p className="contacts-error" role="alert">{error}</p> : null}
  </Modal>;
}

/** A contact's groups on its profile; changes apply at once, like keep-in-touch. */
export function ContactGroupsSection({
  groups,
  busy,
  onOpenGroup,
  onAdd,
  onRemove,
}: {
  /** Groups this contact belongs to. */
  groups: readonly ContactGroup[];
  busy: boolean;
  onOpenGroup(id: string): void;
  onAdd(): void;
  onRemove(groupId: string): Promise<void>;
}) {
  return <section className="contact-keep-in-touch contact-groups-section" aria-label="Groups">
    <header><h2>Groups</h2>
      <button type="button" className="btn btn-sm" disabled={busy} onClick={onAdd}><Plus size={ICON_SIZE.sm} />Add to Group</button>
    </header>
    {groups.length ? <div className="contact-group-chips">
      {groups.map((group) => <span key={group.id} className="recipient-chip">
        <button type="button" className="recipient-chip-label btn-link" onClick={() => onOpenGroup(group.id)}>{group.name}</button>
        <button type="button" className="recipient-chip-remove" aria-label={`Remove from ${group.name}`} disabled={busy} onClick={() => void onRemove(group.id)}><X size={ICON_SIZE.xs} /></button>
      </span>)}
    </div> : <p className="contact-kit-status">Not in any group yet.</p>}
  </section>;
}

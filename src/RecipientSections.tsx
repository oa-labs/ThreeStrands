import { AiCancelButton } from "./AiRequestControls";
// Sections about the people a draft is going to, shared by a new message's panel and a reply's.

import { useEffect, useId, useRef, useState } from "react";
import { draftRecipients } from "./composeChecks";
import { isPersonalMailDomain } from "./contactContext";
import { CalendarClock, Sparkles } from "lucide-react";
import { AddressWithCard, openContactByEmail } from "./AddressWithCard";
import type { Draft } from "./correspondence";
import type { AvailabilityCandidate, AvailabilityPreferences, ContactProfile, OfferedTimes } from "./domain";
import { ContextSectionHeader } from "./ContextSections";
import { errorMessage } from "./errors";
import { askFindTimes, FindTimesCard, type FindTimesContext } from "./FindTimesCard";
import type { ScheduleSlot } from "./MeetingScheduler";
import type { SuggestedSearch } from "./scheduling";
import {
  clearSchedulingSession, draftSessionKey, readSchedulingSession, replaceSchedulingSearch, seedComingWeek, seedFromOfferedTimes, seedFromTimeSearch,
  setSchedulingCoworkers, setSchedulingReadFrom, startSchedulingSession, useSchedulingSession, type SchedulingSeed, type SchedulingSessionKey,
} from "./schedulingSession";
import { ICON_SIZE } from "./iconSizes";

/** What Find Times reads, compared to tell whether reading again could find anything new. */
function readKey(context: FindTimesContext): string {
  return JSON.stringify([context.sourceMessageId, context.draftSubject.trim(), context.draftText.trim()]);
}

/** Offers already shown, so returning to a conversation keeps what the user did with them since. */
const shownOffers = new WeakSet<OfferedTimes>();

/** Lets a meeting suggestion point the reader at the times offered here. */
export const AVAILABILITY_SECTION_ID = "availability-section";

/**
 * Brings the Availability card into view and focuses its first choice. It
 * waits a frame: starting a search is what makes the full card appear.
 */
export function focusAvailabilitySection() {
  window.requestAnimationFrame(() => {
    const section = document.getElementById(AVAILABILITY_SECTION_ID);
    section?.scrollIntoView?.({ block: "nearest" });
    const first = section?.querySelector<HTMLElement>('input[type="checkbox"]:not(:disabled)') ?? section?.querySelector<HTMLElement>("select, button");
    first?.focus();
  });
}

/**
 * Open times from the calendar, inserted into the draft at the caret. The
 * first Find Times reuses a meeting suggestion's date range when the
 * conversation already has one. Otherwise, with AI, it reads the
 * conversation and the draft for which days and hours to search; without
 * it, the coming week is searched. Once the conversation or the draft has
 * changed, Re-read reads them afresh; before that it could only repeat the
 * same search, so it is not offered. The provider never sees the calendar.
 */
export function AvailabilitySection({ preferences, ai, draft, ownEmails = [], suggest, intoDraft = true, compact = false, offered = true, offeredTimes = null, offeredSender = null, offeredTimesError = null, onRetryOfferedTimes, onInsertTimes, onAcceptTime, onOpenCalendarSettings, threadId, sessionKey }: {
  preferences: AvailabilityPreferences;
  /** Draft Assist is on and an AI provider is ready. */
  ai: boolean;
  /** The draft the times are for, read when Find Times is pressed. */
  draft: Pick<Draft, "sourceId" | "subject" | "body"> & Partial<Pick<Draft, "id" | "account" | "from" | "to" | "cc">>;
  ownEmails?: string[];
  /** The search a meeting suggestion already found for this conversation, if any. */
  suggest?: () => SuggestedSearch | null;
  /** The times go into an open draft; otherwise choosing them starts a reply. */
  intoDraft?: boolean;
  /**
   * Before a search, only the Find Times button shows, for a row of AI
   * actions; the section opens to full width once there are times.
   */
  compact?: boolean;
  /**
   * Whether the compact button is offered. Once a search has started it
   * stays, so the times never vanish while the user reads them.
   */
  offered?: boolean;
  offeredTimes?: OfferedTimes | null;
  /** Who sent the offered times, so a timezone chosen for them is remembered. */
  offeredSender?: { email: string; name: string | null } | null;
  offeredTimesError?: string | null;
  /** Re-read the Brief using its own enabled feature and model. */
  onRetryOfferedTimes?(): Promise<void>;
  onInsertTimes(candidates: AvailabilityCandidate[]): void;
  /** The conversation the times are for, when reading one; see MeetingScheduler. */
  threadId?: string;
  /**
   * The scheduling session the section shows: the conversation's, or a new
   * message's. Without one, the section keeps a session of its own.
   */
  sessionKey?: SchedulingSessionKey;
  /** Takes one of the times the conversation offered, when not writing a draft. */
  onAcceptTime?(slot: ScheduleSlot): void;
  onOpenCalendarSettings(): void;
}) {
  const instanceId = useId();
  const key = sessionKey ?? draftSessionKey(`section${instanceId}`);
  // The search shown, shared with every other place scheduling this conversation or message starts.
  const search = useSchedulingSession(key);
  const [readError, setReadError] = useState<string | null>(null);
  const sender = (draft.from || draft.account || "").toLowerCase();
  const domain = sender.split("@")[1];
  const coworkers = domain && !isPersonalMailDomain(domain) ? draftRecipients({ to: draft.to ?? "", cc: draft.cc ?? "", bcc: "" }, [...ownEmails, sender, draft.account ?? ""])
    .filter((recipient) => recipient.email.split("@")[1] === domain) : [];
  // Drop removed recipients immediately; adding them again requires opting in again.
  const scope = `${draft.id ?? draft.sourceId ?? ""}|${draft.account ?? ""}|${sender}`;
  const kept = search?.coworkers ?? [];
  const emails = kept.filter((email) => coworkers.some((person) => person.email === email));
  const coworkerScope = useRef(scope);
  useEffect(() => {
    // Another sending identity starts with nobody opted in.
    const switched = coworkerScope.current !== scope;
    coworkerScope.current = scope;
    if (switched && kept.length) setSchedulingCoworkers(key, []);
    else if (emails.length !== kept.length) setSchedulingCoworkers(key, emails);
  });
  const [reading, setReading] = useState(false);
  // Only the latest request may update the card.
  const latest = useRef(0);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const context = (): FindTimesContext => ({
    sourceMessageId: draftRef.current.sourceId,
    requestOwner: draftRef.current.id ?? draftRef.current.sourceId ?? undefined,
    draftSubject: draftRef.current.subject,
    draftText: draftRef.current.body,
  });

  // A first search starts the session; reading again replaces its search for the same meeting.
  const show = (seed: SchedulingSeed) => {
    if (readSchedulingSession(key)) replaceSchedulingSearch(key, { plan: seed.plan, reason: seed.reason, fallback: seed.fallback ?? null, source: seed.source, readFrom: seed.readFrom ?? null });
    else startSchedulingSession(key, seed);
  };
  // Times this card inserted are not news to read again; the draft's next change is taken as the insertion.
  const inserting = useRef(false);
  const currentRead = readKey({ sourceMessageId: draft.sourceId, draftSubject: draft.subject, draftText: draft.body });
  useEffect(() => {
    if (!inserting.current || !search || search.readFrom === currentRead) return;
    inserting.current = false;
    setSchedulingReadFrom(key, currentRead);
  }, [currentRead, search, key]);
  // Each offer is shown once: coming back to the conversation keeps whatever the user did since.
  const [seenOffer, setSeenOffer] = useState<OfferedTimes | null>(() => offeredTimes && shownOffers.has(offeredTimes) ? offeredTimes : null);
  useEffect(() => {
    if (!offeredTimes && seenOffer) {
      setSeenOffer(null);
      const current = readSchedulingSession(key);
      if (current?.source.kind === "offered" && current.source.sourceMessageId === seenOffer.sourceMessageId) clearSchedulingSession(key);
      return;
    }
    if (!offeredTimes || !offeredTimes.times.length || offeredTimes === seenOffer) return;
    setSeenOffer(offeredTimes);
    if (shownOffers.has(offeredTimes)) return;
    shownOffers.add(offeredTimes);
    ++latest.current;
    setReading(false);
    startSchedulingSession(key, seedFromOfferedTimes(offeredTimes, preferences.defaultDurationMinutes, readKey(context())));
  }, [offeredTimes, seenOffer, preferences.defaultDurationMinutes, key]);

  const findTimes = async () => {
    setReadError(null);
    const request = ++latest.current;
    if (offeredTimesError && onRetryOfferedTimes) {
      setReading(true);
      try { await onRetryOfferedTimes(); }
      catch (reason) { if (request === latest.current) setReadError(errorMessage(reason)); }
      finally { if (request === latest.current) setReading(false); }
      return;
    }
    const suggested = search ? null : suggest?.() ?? null;
    if (suggested) {
      show({ plan: suggested.plan, reason: suggested.reason, source: { kind: "suggestion", proposalKey: suggested.proposalKey }, readFrom: readKey(context()) });
      return;
    }
    if (!ai) {
      show(seedComingWeek(new Date(), preferences.defaultDurationMinutes, null, readKey(context())));
      return;
    }
    setReading(true);
    // What was read, not what the draft holds when the answer arrives: edits made meanwhile are still news.
    const asked = context();
    try {
      const result = await askFindTimes(asked, preferences.timeZone, null);
      if (request === latest.current) show(seedFromTimeSearch(result, readKey(asked), new Date(), preferences.defaultDurationMinutes));
    } catch (reason) {
      if (request === latest.current) {
        if (offeredTimesError) setReadError(`${errorMessage(reason)} No proposed times were checked.`);
        else show(seedComingWeek(new Date(), preferences.defaultDurationMinutes, `${errorMessage(reason)} Showing the coming week instead.`, readKey(asked)));
      }
    } finally {
      if (request === latest.current) setReading(false);
    }
  };

  const readsConversation = ai || Boolean(offeredTimesError && onRetryOfferedTimes);
  const explanation = readsConversation
    ? "Suggest open times from your calendar, based on what this conversation asks for."
    : "Suggest open times from your calendar for this message.";
  // Once there are times, the card's own controls change them; the header starts a search only.
  const button = search ? null : (
    <button type="button" className="btn btn-sm" disabled={reading || Boolean(offeredTimesError && !readsConversation)} title={compact ? explanation : undefined} onClick={() => void findTimes()}>
      {/* Marked only when the press reads the conversation with AI, not when it reuses a suggestion. */}
      {readsConversation && !suggest?.() ? <Sparkles size={ICON_SIZE.sm} /> : null}Find Times
    </button>
  );
  // Reading the same conversation and draft again would repeat the same search, so Re-read waits for a change.
  // A search that started without reading (from Chat, or a suggestion's card) is changed with Adjust instead.
  const reread = ai && search && !search.fallback && search.readFrom !== null && search.readFrom !== currentRead
    ? <button type="button" className="btn-link find-times-reread" title="Read the conversation and your draft again for when to meet" onClick={() => void findTimes()}>
      <Sparkles size={ICON_SIZE.xs} aria-hidden="true" />Re-read
    </button>
    : null;
  if (compact && !search && !reading && !offeredTimesError && !readError) {
    if (!offered) return null;
    return <section className="context-ai-launcher compose-availability" aria-label="Availability">{button}</section>;
  }

  return (
    <section id={AVAILABILITY_SECTION_ID} className="context-section compose-availability" aria-label="Availability">
      <ContextSectionHeader
        title="Availability"
        icon={<CalendarClock size={ICON_SIZE.sm} />}
        actions={button}
      />
      {!search && !reading && (readError ?? offeredTimesError) ? <p className="context-status" role="alert">{readError ?? offeredTimesError}</p> : null}
      {reading ? <p className="context-status" role="status">Reading the conversation…</p> : null}
      <AiCancelButton owner={draft.id ?? draft.sourceId} command="ai_find_times" />
      {search && !reading ? <>
        {search.fallback ? <p className="context-status" role="alert">
          {search.fallback} <button type="button" className="btn-link" onClick={() => void findTimes()}>Try Again</button>
        </p> : null}
        {!search.plan.proposedTimes?.length && coworkers.length > 0 ? <fieldset className="find-times-coworkers">
          <legend>Include coworkers</legend>
          {coworkers.map((person) => <label key={person.email}>
            <input type="checkbox" checked={emails.includes(person.email)} onChange={(event) => {
              setSchedulingCoworkers(key, event.target.checked ? [...emails, person.email] : emails.filter((email) => email !== person.email));
            }} />
            <span>{person.name ? `${person.name} (${person.email})` : person.email}</span>
          </label>)}
        </fieldset> : null}
        <FindTimesCard requestOwner={draft.id ?? draft.sourceId}
          sessionKey={key}
          reasonAction={reread}
          preferences={preferences}
          calendarConnected
          sender={search.plan.proposedTimes?.length && !ownEmails.some((own) => own.toLowerCase() === offeredSender?.email.toLowerCase()) ? offeredSender : null}
          coworkers={emails.length && draft.account ? { accountId: draft.account, emails } : undefined}
          ai={ai ? context : null}
          intoDraft={intoDraft}
          flexibleOffers
          // A range search never yields a single proposed time to add or confirm.
          onAddToCalendar={() => undefined}
          onReplyWithTimes={(times) => { inserting.current = true; onInsertTimes(times); }}
          onAcceptTime={onAcceptTime}
          onConfirmTime={() => undefined}
          onOpenCalendarSettings={onOpenCalendarSettings}
          threadId={threadId}
        />
      </> : reading ? null : <p className="context-status">{explanation}</p>}
    </section>
  );
}

/**
 * Who the panel's person group is about: an avatar and their name, then any
 * saved notes. Without a contact link the detail line (role and company, or
 * the address when nothing is saved) stays under the name; with one, the
 * hover card shows both, so no detail line renders.
 */
export function PersonSummary({ email, name, profile, onOpenContact }: {
  email: string;
  name: string | null;
  profile: ContactProfile | null;
  onOpenContact?(id: string): void;
}) {
  const displayName = profile?.displayName || name || email;
  const role = [profile?.role, profile?.company].filter(Boolean).join(" · ");
  const notes = profile?.notes?.trim() ?? "";
  const detail = onOpenContact ? "" : role || (displayName !== email ? email : "");
  // The name links to the same contact hover card the reader shows; clicking
  // it opens the saved contact directly, or resolves the address first.
  const open = () => {
    if (!onOpenContact) return;
    if (profile && !profile.id.startsWith("derived:")) onOpenContact(profile.id);
    else void openContactByEmail(email, onOpenContact);
  };
  return (
    <section className="context-person" aria-label={`About ${displayName}`}>
      <div className="context-person-header">
        <div className="contact-avatar context-person-avatar" aria-hidden="true">
          {profile?.photoData ? <img src={`data:image/jpeg;base64,${profile.photoData}`} alt="" /> : <span>{displayName.slice(0, 1).toLocaleUpperCase()}</span>}
        </div>
        <h2 className="context-person-name">
          {onOpenContact ? (
            <AddressWithCard email={email} displayName={displayName} hint="Opens in Contacts" onActivate={open} onOpenContact={onOpenContact} />
          ) : displayName}
        </h2>
      </div>
      {detail ? <p className={role ? "context-person-role" : "context-person-email"} title={detail}>{detail}</p> : null}
      {notes ? <p className="context-person-notes" title={notes}>{notes}</p> : null}
    </section>
  );
}

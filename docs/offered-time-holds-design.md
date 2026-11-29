# Offered-time holds

Times the user offers from the meeting card are held in ThreeStrands, so the
same lunch slot isn't offered to several people by accident. A hold belongs to
ThreeStrands alone: nothing is written to a calendar, and nothing is sent to a
provider or an AI service.

## Recording on send

**Draft Reply With N Times** and **Insert N Times** add the chosen slots to the
draft's `offeredTimes` (`{start, end}` RFC 3339 pairs), de-duplicated by
instant and bounded by `MAX_OFFERED_TIMES_PER_DRAFT`. A new reply carries them
from `start(...)`; an open draft takes them through the composer handle's
`offerTimes`, beside `insertText`. Saves only add to the list, so a composer
that hasn't seen them can't drop them. The field is
`serde(default, skip_serializing_if = "Vec::is_empty")`: older drafts, server
drafts pulled back (`draft_pull` keeps it from the local base), and earlier
builds all read it unchanged.

Holds are created only when the outbox row becomes `sent`, in the same
transaction, beside `finish_linked_tasks_on` (`change_outbox`), for immediate
and scheduled sends alike. The work runs in a savepoint: the message has
already left, so a hold problem is logged and rolled back, never a failed send.
A discarded draft, a returned send, or a failed send holds nothing. Times the
user deletes from the body by hand stay held; the body is never parsed.

Each hold records the account, the draft's conversation (`thread_id`), the `To`
recipients with display names (`Cc` when there is no `To`), the slot, when it
was offered, and `expires_at` = offered + `OFFERED_TIME_HOLD_DAYS` (7). A new
message has no conversation yet, so it keeps the sent message's provider id;
the hold joins the conversation that message lands in once it is cached.

A hold is **active** while it is unreleased, unexpired, and its slot hasn't
ended. Inactive holds never appear and are pruned (`prune_offered_holds`) once
they expire or end; a released hold stays until then so its release reaches the
user's other devices.

## Using holds

`find_availability` takes the card's conversation and ignores that
conversation's holds, so its own offered times read plainly. In
`find_candidates_for`, a slot overlapping another conversation's hold stays a
candidate and carries `heldBy` (the conversation and recipients). When the
per-day cap forces a choice, a day's unheld slots are kept ahead of its held
ones, then the kept slots return in time order. Other callers pass no holds.
`spreadAcrossDays` leads with unheld slots for the suggested, default-checked
times and falls back to held ones only when there aren't enough. A held row
shows **Offered to Stan** (or "Stan and Ana", "3 people") where **Back-to-back**
shows, with everyone in its accessible description. The user can still check a
held time and send it.

## Release

Expiry is only the fallback.

- **Booking.** Creating a calendar event tagged with a `sourceMessageId`
  (including accepting an offered time) releases that conversation's active
  holds as `booked`. The meeting card does the same when it finds the
  conversation's event already on the calendar (`onMatchChange`).
- **Manual.** The card shows "Holding 3 times for Stan until Sat, Dec 5" with
  **Release**, and its ⋯ menu releases each time on its own.
- **Conflict.** A `booked` release marks any other conversation's active hold
  that overlaps the booked event as conflicted with its title. The card also
  checks this conversation's holds against the timed events it has loaded,
  leaving out the event the conversation itself matches. Either way it says
  "Thu, Dec 3 · 1:00 PM, which you offered Ana, is now booked: Lunch with
  Stan." and offers to release that hold.

All of this is provider-neutral: no sender, domain, or provider branches.

## Why not the calendar

A tentative calendar event would tell coworkers and scheduling tools the time
is taken, invite questions about an event nobody agreed to, and need cleaning
up on every account when the offer lapses. A hold only changes what this user's
own suggestions prefer, so it lives where those suggestions are made.

## Persistence and replication

Schema 134 adds `offered_time_holds`. Creation, release, conflict marking, and
pruning record the replicated write or deletion in the same transaction when
sync is on; a change made while it is off is marked dirty and published when it
resumes. The whole hold is one atomic replicated field
(`EntityType::OfferedTimeHold`, `{"hold": …}`), validated and bounded
(`MAX_OFFERED_TIME_HOLD_RECIPIENTS`, conflict title length, an allowlist of
keys). A pulled hold keeps any release or conflict this device already knows,
so concurrent changes never bring a hold back. Removing an account removes its
holds everywhere. Holds are not part of the encrypted settings export.

The entity type is new: earlier builds cannot open a snapshot that contains
it, the same as snoozes. Update every device before sharing it.

## Verification

Database tests cover creation once for immediate and scheduled sends, nothing
for a discarded or failed send, a send that survives a bad hold, the new-message
conversation fallback, own-conversation exclusion, booking release with conflict
marking, manual release, expiry and pruning, and replication including a
release racing a conflict. Availability tests cover preference and annotation
under the per-day cap. Frontend tests cover `spreadAcrossDays`, the chip and its
description, both draft paths, the release actions, the booked release, and the
conflict note.

# New Senders Split Inbox

Status — proposed for a future pilot. This design does not commit ThreeStrands to implementation.

## Goal and trade-off

Give users who receive frequent unsolicited first emails a quieter **Main** inbox. Hold eligible conversations in a visible **New Senders** tab until the user reviews them. The tab should earn its place by making a short review pass less disruptive than triaging the same mail in Main.

The cost is another queue to check. A new colleague, an expected invitation, a receipt, or a sign-in code can come from an unfamiliar address. A busy support or recruiting mailbox may get more value from seeing first contacts immediately. A user who reads mail in another client will still see the provider’s Inbox there.

## Existing behavior and product references

**Starred** is a built-in overlapping view and includes archived starred conversations. **Saved Search** tabs also overlap with Main. Rule-based **Split Inboxes** already take matching inbox conversations out of Main. New Senders would borrow the built-in tab placement from Starred and the exclusive routing from rule-based splits. [Starred and Main queries](../src-tauri/src/db/threads.rs) · [Saved Search tab behavior](../src/App.tsx)

Spark’s **Gatekeeper** gives pending senders a prominent section and supports bulk decisions when screening before the Inbox. HEY’s **Screener** keeps first emails in a separate queue, lets contacts bypass review, and offers a history for changing decisions. The proposed pilot borrows the visible queue, separate routing, and contact bypass. [Spark Gatekeeper](https://sparkmailapp.com/help/sending-emails/accept-or-block-new-senders) · [HEY Screener](https://help.hey.com/article/722-the-screener)

## Pilot scope

- Add **Screen new senders** to **Settings → Split Inboxes**, off by default and enabled per account. Start the pilot with one account.
- Add a built-in **New Senders** tab with the same account scoping and conversation counts as other Mail tabs. **All Accounts** includes pending conversations from enabled accounts. The count includes read and unread pending conversations. Keep the tab visible while work remains and while selected, including after the last conversation is handled.
- Route mail within ThreeStrands. Search and **All Mail** retain access under their usual visibility rules. The screening decision itself leaves provider labels, folders, and read state intact. Explicit actions such as Archive or Trash keep their existing provider behavior.
- Use the existing Mail list, reader, and keyboard navigation. Show the sender’s email address in the review flow and offer **Allow sender**, **Archive**, and **Trash**. Keep the review tab selected when a conversation leaves it.

## Eligibility and routing

Evaluate new inbox conversations using the first inbound message’s sender address and the receiving account. Establish an activation baseline from the account’s sync state before screening begins. Start screening after that baseline is available, and distinguish new deliveries from historical backfill using the provider’s sync evidence. A sender’s message date alone cannot establish delivery order.

| Condition | Result |
| --- | --- |
| Existing conversation at activation, historical backfill, or mail outside the normal inbox | Follow existing routing. A later reply or a new participant in an established conversation leaves the whole conversation in its usual view. |
| Existing sender or label split claims the new conversation | Honor the existing split. An explicit routing rule takes precedence over New Senders. |
| Sender is an address of this account, an explicitly saved contact, an address previously emailed from this account, or an address already allowed for this account | Follow existing routing. |
| Newly delivered inbox conversation with an unfamiliar sender | Show it in New Senders and exclude it from Main. Further messages in the pending conversation stay together. |
| Sender identity, account mapping, or delivery timing is ambiguous | Follow existing routing so uncertain classification cannot hide mail from Main. |

Match the full email address using ThreeStrands’ existing address normalization. Treat a different address as a separate sender unless it independently qualifies for a bypass. Display names, shared domains, earlier inbound mail alone, and contacts inferred solely from received mail confer no bypass. Prior outbound mail means a sent message, including a successful reply from New Senders. ThreeStrands already indexes sent and received interactions by account. A cache miss can leave a genuinely familiar sender in the review queue, so the UI should use **New Senders** without claiming it has checked the account’s complete history. [Contact interaction tracking](../src-tauri/src/db/contacts.rs)

Use the same routing decision for tab membership, pagination, and Mail tab counts. If a pending conversation becomes eligible for an explicit split, give that split precedence. Starred and saved views retain their usual overlap. Pending conversations stay out of surfaces that specifically represent **Main**. During implementation, check which surfaces and notifications represent Main and which represent the wider mailbox. Preserve normal delivery notifications for the pilot so time-sensitive mail can still get the user’s attention.

## Review actions and state

- **Allow sender** saves an account-scoped decision and releases all of that sender’s pending conversations in the account to their normal destination. Preserve read state, dates, stars, and other flags. Future mail from that address follows normal routing.
- **Archive** and **Trash** act on the selected conversations. They leave the sender eligible for review on future new conversations. Reading alone leaves the conversation pending. A successful outbound reply provides the same prior-correspondence evidence used to admit future mail and releases that sender’s pending conversations for the account.
- Disabling screening immediately releases pending conversations to normal routing. Keep the allow list and apply a fresh baseline if screening is enabled again. A previously released conversation remains under normal routing.
- Persist pending assignments and allow decisions across restarts. Repeated sync and backfill should leave each conversation with a single assignment. Use existing identity and merge handling when a provider changes a conversation reference. Apply sender approval and the release of pending conversations together so the list and count agree after a retry or restart.
- Scope the pilot to the installation where it is enabled and make that scope clear in Settings. Treat consistent encrypted sync and settings transfer as release decisions for broader use. Approvals and routing choices should have an explicit compatibility design before they travel between installations.

## Verification and pilot decision

Before a pilot, verify the routing contract for Gmail and IMAP/SMTP, including first sync and backfill, delayed arrivals, account isolation, existing split precedence, mixed-sender threads, pagination, restart, and toggling off and on. Exercise the Mail flow from an unread pending conversation through reading, approving, replying, archiving, and trashing. Verify the conversation count after each action, along with search access and the associated provider behavior.

Choose one account with enough unsolicited first emails to make a comparison. Review a recent sample first and estimate how many conversations would have been moved out of Main and which of those needed prompt attention. In the pilot, compare the time and frequency of review with the inbox interruptions avoided. Record important messages noticed late, familiar senders that needed approval, and repeat senders that kept returning after archive or trash. Continue if review can be batched and important first contacts are still seen in time. Pause or narrow the design if the queue needs the same attention as Main.

## Decisions for broader release

- Decide whether to add a way to revoke a sender approval, a bulk approval flow, or persistent suppression for repeat unwanted senders. Provider-side rules and domain-level decisions are outside the pilot.
- Decide how enabled accounts and approvals travel across installations, including how to handle different activation baselines and devices with incomplete history.
- Revisit notification behavior if keeping arrival alerts makes the pilot feel just as interruptive, or if users need stronger reminders to check pending mail.

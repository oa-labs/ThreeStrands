### Improved
- IMAP sync and search now make fewer round trips on large mailboxes by
  checking only new arrivals when no messages were removed, reusing cached
  folder ranges during background backfills, batching on-demand attachment
  metadata fetches, and combining Gmail identity lookups.

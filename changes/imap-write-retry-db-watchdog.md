### Fixed
- When the mail server temporarily refuses a change, such as marking a message read or archiving it, ThreeStrands now retries it a few times before listing it as a change that couldn't be applied.
- An IMAP account whose saved password is missing, or whose mail server rejects the password, now shows **Needs reconnect** in **Settings → Mail Accounts** so you can enter it again, instead of silently not syncing.

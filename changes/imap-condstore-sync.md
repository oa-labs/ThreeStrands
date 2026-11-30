### Improved
- IMAP accounts check for new mail with far less network traffic. On servers that report changes (including Gmail, Fastmail, iCloud, and Dovecot), an unchanged mailbox is skipped and only changed messages are fetched. A large **All Mail** archive is no longer searched in full every 30 seconds.

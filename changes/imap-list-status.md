### Improved
- IMAP account setup and background folder sync now use `LIST-STATUS` when the
  server supports it, checking all folders in a single round trip so unchanged
  folders skip extra requests and changes in other folders appear sooner.

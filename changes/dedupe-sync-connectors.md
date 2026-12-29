### Fixed
- Replicated sync no longer lets you add the same shared folder or S3 bucket twice, reuses matching connectors when rejoining with a join code, and automatically removes existing duplicate entries without deleting any sync files. Rejoining also leaves your existing connector credentials untouched if the keychain can't be read and restores reused connectors when a join can't finish.

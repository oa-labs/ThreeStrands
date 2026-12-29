### Fixed
- If a database error interrupts a Replicated Sync disconnect, the app keeps the connector’s local configuration and sync records so you can retry.
- If cleanup of older AI records fails, retrying the write no longer double-counts usage or adds duplicate activity entries.

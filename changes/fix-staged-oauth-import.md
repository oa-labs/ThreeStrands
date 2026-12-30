### Fixed
- Saving a staged Google OAuth setup or organization join code now keeps the staged import available for retry if a database, keychain, or update-check error occurs, rolls back any partial database or keychain writes, and reports an error instead of returning success when a live organization channel cannot be verified.

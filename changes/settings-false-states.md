### Fixed
- A locked or unavailable keychain no longer claims "No API key saved" or switches AI features to their setup prompts as if no key were configured; Settings → AI shows the key check error with a Retry action instead.
- Model price changes in Settings → AI now stay in step with daily budget checks: if saving a price fails, the app shows an error and restores the last saved price instead of silently reverting on the next launch.
- Settings → Connected Assistants no longer falls back to default permissions such as all accounts visible when saved settings cannot be loaded or a response is invalid, and shows the error without changing account exposure.

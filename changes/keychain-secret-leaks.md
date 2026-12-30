### Fixed
- Stopping team updates or deleting a team setup in **Settings → Organizations** now removes its keychain secrets before deleting the channel, and reports an error so you can retry if a secret cannot be removed.
- Deleting a profile in **Settings → App Profiles** now stops with an error when its saved credentials cannot be read or removed from the keychain, instead of deleting the profile and leaving secrets behind.

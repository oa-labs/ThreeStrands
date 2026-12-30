### Fixed
- Failed local preference saves are now logged, kept in the queue, and retried instead of being silently dropped.
- Quitting ThreeStrands now waits for pending preference saves and warns if they still cannot be saved, letting you keep the app open or quit anyway.

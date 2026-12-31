### Fixed
- Checking connectors for an existing sync group in **Settings → Replicated Sync**
  now checks the protocol marker directly instead of downloading every stored object,
  making setup fast on S3 connectors and immediately recognizing groups from earlier
  test versions.

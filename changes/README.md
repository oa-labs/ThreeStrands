# Pending changelog entries

For a user-visible change, add a file named after the branch, for example
`starred-inbox-tab.md`. Write new entries here. If the same feature already
has a pending entry here or under `## Unreleased` in `CHANGELOG.md`, update
it. Skip internal changes such as refactors, tests, hardening, and development
tooling when users cannot notice them.

A file holds groups and entries exactly as they will appear in
`CHANGELOG.md`, and nothing else:

```markdown
### New
- Star a conversation to keep it in the **Starred** inbox tab.

### Fixed
- Pressing <kbd>Tab</kbd> after choosing recipients now moves to the next field.
```

Use `### New`, `### Improved`, and `### Fixed` in that order. Leave out
empty groups and avoid `##` headings. Use **New** for new functionality and
**Improved** for changes to existing features.

Write one or two plain sentences about what users can now do or what no
longer goes wrong. Name features as they appear in the app, for example
**Settings → Mail Accounts**. Leave out file names, components, schema
versions, phases, and ticket language. To continue an entry on the next line,
indent it by two spaces.

At release time, `pnpm release` moves these entries into `CHANGELOG.md`,
in file-name order, and deletes the files. Any **New** entry makes the
release a minor version; otherwise it is a patch. See
[Releases](../DEVELOPERS.md#releases).

Check the files with `node --test scripts/changelog.test.mjs`. This README is
not an entry.

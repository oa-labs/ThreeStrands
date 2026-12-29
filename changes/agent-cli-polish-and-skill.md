### New
- On macOS, add **Install CLI Command** in **Settings → AI Features → Connected Assistants** and a `threestrands install-cli` command to symlink `threestrands` into `~/.local/bin` without admin privileges, showing a copyable `PATH` hint when needed.
- Add an agent skill guide covering ThreeStrands workflows, safety rules, CLI commands, and MCP usage.

### Improved
- From the CLI, `drafts send` and calendar writes that email attendees now automatically stage proposals in **Inbox Assistants** for review without requiring `--stage` (`--stage` remains accepted as a no-op, and `--stage=false` is refused).
- Also expose `sender-history` under `contacts sender-history` alongside `mail sender-history`.
- Refresh the `prepare_meeting` assistant prompt to use meeting context and recordings, and expand assistant startup instructions with guidance on local vs. server search, hidden data, and staging for review.

### Fixed
- Token-authenticated and headless requests for `send_draft` and attendee-emailing calendar writes now clearly explain that interactive approval is unavailable and to pass `stageForReview: true`, instead of reporting an unreachable server access level.
- Access-level errors for token sessions now report when the token itself is the cap rather than blaming the server setting.

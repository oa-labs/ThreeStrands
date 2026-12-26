### New
- Run ThreeStrands headlessly without a window using `threestrands daemon` for
  unattended local MCP workflows.
- Create, list, and revoke scoped local access tokens in
  **Settings → Connected Assistants** or with `threestrands token create`,
  `list`, and `revoke`. Tokens authenticate via `THREESTRANDS_MCP_TOKEN`, are
  capped at Read Only or Read and Organize, and never bypass send or
  calendar-invitation approval.

### Improved
- Windows named pipes for MCP are now scoped per profile when using named
  profiles or `--profile-dir`.

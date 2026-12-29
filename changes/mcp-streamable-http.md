### New
- Add an optional loopback-only **Streamable HTTP** MCP endpoint (`127.0.0.1:<port>/mcp`) in **Settings → AI Features → Connected Assistants** and via `threestrands daemon --http <ADDR|PORT>` so remote assistants such as Grok Bot can connect behind your own HTTPS tunnel using a revocable **Access Token** (`Authorization: Bearer <token>`).

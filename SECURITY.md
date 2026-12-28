# Security Policy

## Reporting a Vulnerability

Please report security vulnerabilities privately by emailing
**info@threestrands.app**.

Do not open a public GitHub issue for security vulnerabilities.

## What to Include

To help reproduce and fix the issue quickly, include as much of the following
as you can without sending real credentials or private mail content:

- App version and operating system / architecture (for example macOS Apple Silicon, macOS Intel, Windows x86-64, Linux x86-64, or Android ARM64)
- Affected component or feature
- Minimal reproduction steps or a proof of concept using synthetic data
- Expected vs. actual behavior and potential security impact

## Scope

Areas of particular interest include:

- Email HTML sanitization, iframe isolation, and remote image / background proxying
- Credential storage in the OS keychain / keyring and OAuth flows
- End-to-end encrypted Replicated Sync and encrypted settings transfer
- Connected Assistants (local MCP server) approval and data-scope boundaries
- S/MIME verification, signing, and attachment safety checks

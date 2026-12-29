//! Drift guard ensuring `skills/threestrands/SKILL.md` stays aligned with
//! the CLI command list, top-level entry points, env vars, key MCP tools,
//! and canonical event topics.

#[test]
fn skill_doc_has_frontmatter_and_matches_cli_and_event_contracts() {
    // Windows checkouts with core.autocrlf=true embed SKILL.md with CRLF.
    let skill = crate::skill_cli::SKILL_MD.replace("\r\n", "\n");
    let skill = skill.as_str();

    assert!(
        skill.starts_with("---\nname: threestrands\ndescription: "),
        "SKILL.md must begin with valid Agent Skills frontmatter"
    );

    for cmd in crate::cli::args::CLI_COMMANDS {
        assert!(
            skill.contains(cmd),
            "SKILL.md is missing CLI command '{cmd}'"
        );
    }

    for entry in [
        "install-cli",
        "skill install",
        "codex mcp add",
        "daemon",
        "token",
        "mcp",
        "profiles",
        "THREESTRANDS_MCP_TOKEN",
        "THREESTRANDS_PROFILE",
        "stageForReview",
        "get_today",
        "get_meeting_context",
        "includeServer",
        "contacts sender-history",
        "create_note",
        "update_note",
    ] {
        assert!(skill.contains(entry), "SKILL.md is missing '{entry}'");
    }

    for topic in crate::mcp::events::CANONICAL_TOPICS {
        assert!(
            skill.contains(topic),
            "SKILL.md is missing event topic '{topic}'"
        );
    }
}

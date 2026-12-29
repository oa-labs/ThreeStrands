fn main() {
    // A worker must start nothing else: no Tauri, plugins, logging, or database.
    threestrands_lib::run_pdf_worker_if_requested();
    threestrands_lib::run_transcription_worker_if_requested();
    // Before the MCP helper, so `threestrands mcp --help` prints help
    // instead of waiting on standard input.
    threestrands_lib::print_cli_help_if_requested();
    // After help, so `threestrands profiles --help` prints help instead of
    // listing profiles.
    threestrands_lib::print_profiles_if_requested();
    threestrands_lib::run_token_cli_if_requested();
    threestrands_lib::run_mcp_bridge_if_requested();
    threestrands_lib::run_daemon_if_requested();
    threestrands_lib::run_install_cli_if_requested();
    threestrands_lib::run_skill_cli_if_requested();
    threestrands_lib::run_cli_if_requested();
    threestrands_lib::run();
}

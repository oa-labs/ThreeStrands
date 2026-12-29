//! Stage 5: build a Claude Desktop extension bundle (`.mcpb`) on the
//! spot (`docs/mcp-server-design.md`, Distribution). The bundle holds
//! only `manifest.json` and the app icon; it names this installation's
//! exact executable path with `mcp --launch`, and carries no
//! executable, so there is nothing extra to sign. The manifest follows
//! the MCPB spec's required fields (manifest version "0.3",
//! machine-readable name, semver version, description, author, binary
//! server), with the absolute command path in both `entry_point` and
//! `mcp_config`.

use std::path::{Path, PathBuf};

/// The app icon stored inside the bundle as `icon.png`. The 128x128
/// variant matches the spec's example size.
pub const BUNDLE_ICON: &[u8] = include_bytes!("../../../icons/128x128.png");

/// The manifest version this builder emits.
pub const MANIFEST_VERSION: &str = "0.3";

/// Machine-readable extension name.
pub const BUNDLE_NAME: &str = "threestrands";

/// File name the icon is stored under inside the archive.
pub const ICON_ENTRY: &str = "icon.png";

/// Entry name the manifest is stored under inside the archive.
pub const MANIFEST_ENTRY: &str = "manifest.json";

/// The MCPB `server.type` for a helper binary.
pub const SERVER_TYPE: &str = "binary";

/// The `compatibility.platforms` value for an OS string as `std::env`
/// reports it (`macos`, `windows`, `linux`).
pub fn platform_for(os: &str) -> Option<&'static str> {
    match os {
        "macos" => Some("darwin"),
        "windows" => Some("win32"),
        "linux" => Some("linux"),
        _ => None,
    }
}

/// The `compatibility.platforms` value for the running OS.
pub fn current_platform() -> &'static str {
    platform_for(std::env::consts::OS).unwrap_or("linux")
}

/// Builds the bundle manifest for `executable_path`, which must be
/// absolute: the bundle has to name this installation's binary
/// wherever it is installed (per-user installs, AppImage), with no
/// path guessing. Pure, so it can be tested without touching the file
/// system.
pub fn build_manifest(executable_path: &Path, version: &str) -> Result<serde_json::Value, String> {
    if !executable_path.is_absolute() {
        return Err(format!(
            "executable path is not absolute: {}",
            executable_path.display()
        ));
    }
    if version.trim().is_empty() {
        return Err("version is empty".to_string());
    }
    let command = executable_path.to_string_lossy().into_owned();
    let platform = current_platform();
    Ok(serde_json::json!({
        "manifest_version": MANIFEST_VERSION,
        "name": BUNDLE_NAME,
        "version": version,
        "description": "Search and read ThreeStrands mail, organize threads, draft, and request sends that you approve in ThreeStrands.",
        "author": { "name": "ThreeStrands" },
        "server": {
            "type": SERVER_TYPE,
            "entry_point": command,
            "mcp_config": {
                "command": command,
                "args": ["mcp", "--launch"],
                "env": {},
            },
        },
        "icon": ICON_ENTRY,
        "compatibility": { "platforms": [platform] },
    }))
}

/// Where Claude Desktop would live, for the installed check. `home`
/// and `local_app_data` are the user's home and LocalAppData roots;
/// pass `None` when they are unknown. Linux has no Claude Desktop app,
/// so the button falls back to the copyable configuration there.
pub fn claude_desktop_candidates(
    os: &str,
    home: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    match os {
        "macos" => {
            let mut paths = vec![PathBuf::from("/Applications/Claude.app")];
            if let Some(home) = home {
                paths.push(home.join("Applications").join("Claude.app"));
            }
            paths
        }
        "windows" => local_app_data
            .map(|root| vec![root.join("AnthropicClaude")])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The first Claude Desktop install location that exists, if any.
pub fn detect_claude_desktop() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    claude_desktop_candidates(
        std::env::consts::OS,
        home.as_deref(),
        local_app_data.as_deref(),
    )
    .into_iter()
    .find(|path| path.exists())
}

/// Writes the bundle archive (`manifest.json` and the icon, and
/// nothing else) to `path`.
pub fn write_bundle(path: &Path, manifest: &serde_json::Value, icon: &[u8]) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(manifest).map_err(std::io::Error::other)?;
    let file = std::fs::File::options()
        .create_new(true)
        .write(true)
        .open(path)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(MANIFEST_ENTRY, options)?;
    std::io::Write::write_all(&mut zip, &bytes)?;
    zip.start_file(ICON_ENTRY, options)?;
    std::io::Write::write_all(&mut zip, icon)?;
    zip.finish()?;
    Ok(())
}

/// Builds a `.mcpb` bundle for `executable_path` in `dir` and returns
/// its path. The caller removes the file after Claude Desktop opens
/// it; it is a temporary hand-off, not an install.
pub fn build_bundle(dir: &Path, executable_path: &Path, version: &str) -> std::io::Result<PathBuf> {
    let manifest = build_manifest(executable_path, version).map_err(std::io::Error::other)?;
    let unique = format!(
        "threestrands-{}-{}.mcpb",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    );
    let path = dir.join(unique);
    write_bundle(&path, &manifest, BUNDLE_ICON)?;
    Ok(path)
}

/// Where bundles are written. Claude Desktop reads the file some time
/// after the open request returns, so a bundle stays here until the next
/// one is built rather than being removed straight away.
pub fn bundle_dir() -> PathBuf {
    std::env::temp_dir().join("threestrands-mcpb")
}

/// Removes bundles an earlier "Add to Claude Desktop" left in `dir`,
/// touching only files this module names (`threestrands-*.mcpb`).
pub fn clear_previous_bundles(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("threestrands-") && name.ends_with(".mcpb") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn clearing_previous_bundles_removes_only_ours() {
        let dir = std::env::temp_dir().join(format!(
            "mcpb-clear-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let ours = build_bundle(&dir, &absolute_exe(), "1.0.0").unwrap();
        let other = dir.join("notes.mcpb");
        std::fs::write(&other, b"keep").unwrap();
        clear_previous_bundles(&dir);
        assert!(!ours.exists(), "earlier bundle removed");
        assert!(other.exists(), "files this module didn't write are kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn absolute_exe() -> PathBuf {
        #[cfg(windows)]
        {
            PathBuf::from(r"C:\Program Files\ThreeStrands\ThreeStrands.exe")
        }
        #[cfg(not(windows))]
        {
            PathBuf::from("/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands")
        }
    }

    #[test]
    fn manifest_names_the_executable_with_mcp_launch() {
        let exe = absolute_exe();
        let expected = exe.to_string_lossy();
        let manifest = build_manifest(&exe, "0.214.2").unwrap();
        let server = &manifest["server"];
        assert_eq!(server["type"], SERVER_TYPE);
        assert_eq!(server["entry_point"], expected.as_ref());
        let config = &server["mcp_config"];
        assert_eq!(config["command"], expected.as_ref());
        assert_eq!(config["args"], serde_json::json!(["mcp", "--launch"]));
        assert_eq!(config["env"], serde_json::json!({}));
    }

    #[test]
    fn manifest_has_the_required_fields() {
        let manifest = build_manifest(&absolute_exe(), "1.2.3").unwrap();
        assert_eq!(manifest["manifest_version"], MANIFEST_VERSION);
        assert_eq!(manifest["manifest_version"], "0.3");
        assert_eq!(manifest["name"], BUNDLE_NAME);
        assert_eq!(manifest["version"], "1.2.3");
        assert!(manifest["description"]
            .as_str()
            .map(|text| !text.is_empty())
            .unwrap_or(false));
        assert_eq!(manifest["author"]["name"], "ThreeStrands");
        assert_eq!(manifest["icon"], ICON_ENTRY);
        // Valid JSON: serializing and parsing round-trips.
        let text = serde_json::to_string(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, manifest);
    }

    #[test]
    fn manifest_refuses_a_relative_executable() {
        assert!(build_manifest(Path::new("ThreeStrands"), "1.2.3").is_err());
        assert!(build_manifest(Path::new("./ThreeStrands"), "1.2.3").is_err());
        assert!(build_manifest(Path::new(""), "1.2.3").is_err());
        assert!(build_manifest(&absolute_exe(), "  ").is_err());
    }

    #[test]
    fn platform_names_match_the_mcpb_platform_values() {
        assert_eq!(platform_for("macos"), Some("darwin"));
        assert_eq!(platform_for("windows"), Some("win32"));
        assert_eq!(platform_for("linux"), Some("linux"));
        assert_eq!(platform_for("freebsd"), None);
        let manifest = build_manifest(&absolute_exe(), "1.2.3").unwrap();
        let platforms = manifest["compatibility"]["platforms"]
            .as_array()
            .expect("platforms is a list");
        assert_eq!(platforms.len(), 1);
        let expected = match std::env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            _ => "linux",
        };
        assert_eq!(platforms[0], expected);
        assert_eq!(current_platform(), expected);
    }

    #[test]
    fn claude_desktop_candidates_follow_each_os() {
        let home = Path::new("/Users/test");
        let macos = claude_desktop_candidates("macos", Some(home), None);
        assert_eq!(
            macos,
            vec![
                PathBuf::from("/Applications/Claude.app"),
                home.join("Applications").join("Claude.app"),
            ]
        );
        // No home directory: only the system location.
        assert_eq!(
            claude_desktop_candidates("macos", None, None),
            vec![PathBuf::from("/Applications/Claude.app")]
        );
        let local = Path::new(r"C:\Users\test\AppData\Local");
        assert_eq!(
            claude_desktop_candidates("windows", None, Some(local)),
            vec![local.join("AnthropicClaude")]
        );
        assert!(claude_desktop_candidates("windows", None, None).is_empty());
        assert!(claude_desktop_candidates("linux", Some(home), None).is_empty());
    }

    #[test]
    fn archive_holds_only_the_manifest_and_icon() {
        let dir = std::env::temp_dir().join(format!(
            "mcp-bundle-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = absolute_exe();
        let path = build_bundle(&dir, &exe, "1.2.3").unwrap();
        assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some("mcpb"));
        assert!(path.exists());

        let file = std::fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|index| {
                archive
                    .by_index(index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec![MANIFEST_ENTRY.to_string(), ICON_ENTRY.to_string()]
        );

        let mut manifest_bytes = Vec::new();
        archive
            .by_name(MANIFEST_ENTRY)
            .unwrap()
            .read_to_end(&mut manifest_bytes)
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
        assert_eq!(
            manifest["server"]["mcp_config"]["command"],
            exe.to_string_lossy().as_ref()
        );
        assert_eq!(
            manifest["server"]["mcp_config"]["args"],
            serde_json::json!(["mcp", "--launch"])
        );

        let mut icon_bytes = Vec::new();
        archive
            .by_name(ICON_ENTRY)
            .unwrap()
            .read_to_end(&mut icon_bytes)
            .unwrap();
        assert_eq!(icon_bytes, BUNDLE_ICON);
        assert!(!icon_bytes.is_empty());

        // The temp-file hand-off removes the bundle after opening.
        std::fs::remove_file(&path).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_bundle_round_trips_through_the_zip_reader() {
        let manifest = build_manifest(&absolute_exe(), "9.9.9").unwrap();
        let bytes = {
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file(MANIFEST_ENTRY, options).unwrap();
            std::io::Write::write_all(&mut writer, &serde_json::to_vec_pretty(&manifest).unwrap())
                .unwrap();
            writer.start_file(ICON_ENTRY, options).unwrap();
            std::io::Write::write_all(&mut writer, BUNDLE_ICON).unwrap();
            writer.finish().unwrap().into_inner()
        };
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut manifest_bytes = Vec::new();
        archive
            .by_name(MANIFEST_ENTRY)
            .unwrap()
            .read_to_end(&mut manifest_bytes)
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
        assert_eq!(parsed["version"], "9.9.9");
    }

    #[test]
    fn bundled_icon_is_a_png() {
        assert_eq!(&BUNDLE_ICON[0..4], b"\x89PNG");
    }
}

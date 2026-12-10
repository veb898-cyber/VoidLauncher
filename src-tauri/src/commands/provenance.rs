//! Provenance transparency for installed content.
//!
//! This command does not rate authors and does not scan mods for malware. It
//! reports facts the launcher actually has: the provider/project identity from
//! the sidecar, the source URL, whether the local file still matches the hash
//! recorded at install time, and — explicitly — that publisher signatures and
//! content safety are not available.

use crate::content;
use crate::instances;
use crate::AppState;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::State;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ContentProvenance {
    pub filename: String,
    pub content_type: String,
    pub provider: String,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub file_id: Option<String>,
    pub project_name: Option<String>,
    pub version_number: Option<String>,
    pub source_url: Option<String>,
    pub file_exists: bool,
    pub recorded_hash: Option<String>,
    pub actual_hash: Option<String>,
    /// `verified` | `mismatch` | `not_recorded` | `file_missing` | `error`.
    pub integrity: &'static str,
    /// `not_verified` | `local` | `unknown`.
    pub publisher: &'static str,
    /// Always `unknown`: the launcher has no malware scan for content.
    pub content_safety: &'static str,
    pub notes: Vec<&'static str>,
}

fn content_dir_for(content_type: &str) -> Option<&'static str> {
    match content_type {
        "mod" => Some("mods"),
        "resourcepack" => Some("resourcepacks"),
        "shader" => Some("shaderpacks"),
        _ => None,
    }
}

fn valid_filename(filename: &str) -> bool {
    !filename.is_empty()
        && filename != "."
        && filename != ".."
        && !filename.contains(['/', '\\', '\0'])
        && filename.chars().count() <= 255
}

fn source_url(provider: &str, project_id: Option<&str>) -> Option<String> {
    let project_id = project_id?.trim();
    if project_id.is_empty() {
        return None;
    }
    match provider {
        "modrinth" => Some(format!("https://modrinth.com/project/{project_id}")),
        "curseforge" => Some(format!("https://www.curseforge.com/projects/{project_id}")),
        _ => None,
    }
}

fn hash_for_recorded(path: &Path, recorded: &str) -> Result<String, String> {
    match recorded.trim().len() {
        40 => crate::download::hash_file_sha1(path).map_err(|e| e.to_string()),
        64 => crate::download::hash_file_sha256(path).map_err(|e| e.to_string()),
        128 => crate::download::hash_file_sha512(path).map_err(|e| e.to_string()),
        _ => Err("recorded hash has an unsupported length".to_string()),
    }
}

fn integrity_status(
    file_exists: bool,
    recorded_hash: Option<&str>,
    actual_hash: Result<String, String>,
) -> &'static str {
    if !file_exists {
        return "file_missing";
    }
    let Some(recorded) = recorded_hash.map(str::trim).filter(|hash| !hash.is_empty()) else {
        return "not_recorded";
    };
    match actual_hash {
        Ok(actual) if actual.eq_ignore_ascii_case(recorded) => "verified",
        Ok(_) => "mismatch",
        Err(_) => "error",
    }
}

#[tauri::command]
pub async fn cmd_content_provenance(
    state: State<'_, AppState>,
    instance_name: String,
    content_type: String,
    filename: String,
) -> Result<ContentProvenance, String> {
    crate::commands::instances::validate_instance_name(&instance_name)?;
    let subfolder = content_dir_for(&content_type)
        .ok_or_else(|| format!("Unknown content type: {content_type}"))?;
    if !valid_filename(&filename) {
        return Err("Invalid content filename".to_string());
    }
    let config = {
        let guard = state.config.lock().map_err(|e| e.to_string())?;
        guard.clone()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let instance = instances::get_instance(&config.instances_dir(), &instance_name)
            .map_err(|e| e.to_string())?;
        let dir = instance
            .minecraft_dir(&config.instances_dir())
            .join(subfolder);
        let path: PathBuf = dir.join(&filename);
        let installed = content::InstalledContent::read(&dir, &filename, &content_type);
        let file_exists = path.is_file();
        let actual_hash = if file_exists {
            match installed
                .hash
                .as_deref()
                .map(str::trim)
                .filter(|hash| !hash.is_empty())
            {
                Some(recorded) => hash_for_recorded(&path, recorded),
                None => crate::download::hash_file_sha1(&path).map_err(|e| e.to_string()),
            }
        } else {
            Err("file is missing".to_string())
        };
        let integrity =
            integrity_status(file_exists, installed.hash.as_deref(), actual_hash.clone());
        let publisher = match installed.provider.as_str() {
            "modrinth" | "curseforge" => "not_verified",
            "local" => "local",
            _ => "unknown",
        };
        let mut notes = vec![
            "integrity_is_not_safety",
            "hash_is_local_record_not_signature",
            "content_not_scanned",
        ];
        if publisher == "not_verified" {
            notes.push("publisher_signature_not_available");
        }
        if publisher == "local" {
            notes.push("local_file_user_supplied");
        }
        Ok(ContentProvenance {
            filename,
            content_type,
            source_url: source_url(&installed.provider, installed.project_id.as_deref()),
            provider: installed.provider,
            project_id: installed.project_id,
            version_id: installed.version_id,
            file_id: installed.file_id,
            project_name: installed.project_name,
            version_number: installed.version_number,
            file_exists,
            recorded_hash: installed.hash,
            actual_hash: actual_hash.ok(),
            integrity,
            publisher,
            content_safety: "unknown",
            notes,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_content_folders_are_accepted() {
        assert_eq!(content_dir_for("mod"), Some("mods"));
        assert_eq!(content_dir_for("resourcepack"), Some("resourcepacks"));
        assert_eq!(content_dir_for("shader"), Some("shaderpacks"));
        assert_eq!(content_dir_for("config"), None);
        assert_eq!(content_dir_for("../mods"), None);
    }

    #[test]
    fn filenames_cannot_escape_the_content_folder() {
        assert!(valid_filename("sodium.jar"));
        assert!(valid_filename("pack.zip.disabled"));
        assert!(!valid_filename(""));
        assert!(!valid_filename("."));
        assert!(!valid_filename(".."));
        assert!(!valid_filename("../sodium.jar"));
        assert!(!valid_filename("sub/sodium.jar"));
        assert!(!valid_filename("sub\\sodium.jar"));
        assert!(!valid_filename("bad\0name.jar"));
    }

    #[test]
    fn source_links_are_derived_only_from_real_projects() {
        assert_eq!(
            source_url("modrinth", Some("sodium")),
            Some("https://modrinth.com/project/sodium".to_string())
        );
        assert_eq!(
            source_url("curseforge", Some("394468")),
            Some("https://www.curseforge.com/projects/394468".to_string())
        );
        assert_eq!(source_url("local", Some("x")), None);
        assert_eq!(source_url("modrinth", None), None);
        assert_eq!(source_url("modrinth", Some("  ")), None);
    }

    #[test]
    fn integrity_status_never_infers_trust() {
        assert_eq!(
            integrity_status(true, Some("abc"), Ok("ABC".to_string())),
            "verified"
        );
        assert_eq!(
            integrity_status(true, Some("abc"), Ok("def".to_string())),
            "mismatch"
        );
        assert_eq!(
            integrity_status(true, None, Ok("abc".to_string())),
            "not_recorded"
        );
        assert_eq!(
            integrity_status(false, Some("abc"), Err("missing".to_string())),
            "file_missing"
        );
        assert_eq!(
            integrity_status(true, Some("abc"), Err("io".to_string())),
            "error"
        );
    }

    #[test]
    fn recorded_sha256_and_sha512_are_checked_with_the_matching_algorithm() {
        let path = std::env::temp_dir().join(format!(
            "vl-provenance-hash-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, b"payload").unwrap();
        let sha1 = crate::download::hash_file_sha1(&path).unwrap();
        let sha256 = crate::download::hash_file_sha256(&path).unwrap();
        let sha512 = crate::download::hash_file_sha512(&path).unwrap();
        assert_eq!(hash_for_recorded(&path, &sha1).unwrap(), sha1);
        assert_eq!(hash_for_recorded(&path, &sha256).unwrap(), sha256);
        assert_eq!(hash_for_recorded(&path, &sha512).unwrap(), sha512);
        assert!(hash_for_recorded(&path, "deadbeef").is_err());
        let _ = std::fs::remove_file(&path);
    }
}

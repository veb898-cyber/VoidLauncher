//! Saving generated text exports (currently the mod list).
//!
//! The renderer builds the document, but the native save dialog is owned by
//! the backend: the command never accepts an arbitrary destination path from
//! the webview. The selected file is written through the shared atomic writer
//! so a failed export cannot truncate or destroy an existing file.

use std::path::{Path, PathBuf};

use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

/// The generated list is a few hundred kilobytes even for a huge pack; the
/// cap only protects the command from being used as a bulk file writer.
const MAX_EXPORT_BYTES: usize = 32 * 1024 * 1024;

fn safe_suggested_name(suggested_name: &str, extension: &str) -> String {
    let base = Path::new(suggested_name)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty() && *name != "." && *name != "..")
        .unwrap_or("export");
    let cleaned: String = base
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).trim();
    let mut name = if cleaned.is_empty() {
        "export".to_string()
    } else {
        cleaned.to_string()
    };
    if !extension.is_empty()
        && !name
            .to_ascii_lowercase()
            .ends_with(&format!(".{}", extension.to_ascii_lowercase()))
    {
        name.push('.');
        name.push_str(extension);
    }
    name
}

fn validate_extension(extension: &str) -> Result<String, String> {
    let trimmed = extension.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > 16 || !trimmed.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err("Invalid export file extension.".to_string());
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn ensure_extension(path: PathBuf, extension: &str) -> PathBuf {
    if extension.is_empty() {
        return path;
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(&format!(".{}", extension.to_ascii_lowercase())) {
        return path;
    }
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(extension);
    PathBuf::from(name)
}

/// Ask the user for a destination through the native save dialog, then write
/// the UTF-8 export atomically. Returns `Ok(None)` when the dialog is cancelled.
#[tauri::command]
pub async fn cmd_save_export_file(
    app: AppHandle,
    suggested_name: String,
    extension: String,
    content: String,
    add_utf8_bom: bool,
) -> Result<Option<String>, String> {
    if content.len() > MAX_EXPORT_BYTES {
        return Err("The export is too large to save.".to_string());
    }
    let extension = validate_extension(&extension)?;
    let file_name = safe_suggested_name(&suggested_name, &extension);
    let mut dialog = app.dialog().file().set_file_name(file_name);
    if !extension.is_empty() {
        dialog = dialog.add_filter(extension.to_ascii_uppercase(), &[extension.as_str()]);
    }
    let Some(chosen) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = chosen
        .into_path()
        .map_err(|error| format!("Invalid export destination: {error}"))?;
    let path = ensure_extension(path, &extension);
    crate::instances::validate_export_target(&path).map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        write_export_file(&path, &content, add_utf8_bom)
            .map(|()| path.to_string_lossy().to_string())
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
    .map(Some)
}

/// UTF-8 bytes with an optional BOM. Excel needs the BOM to detect UTF-8 in
/// `.csv`; every other format is written without it, as browsers and editors
/// expect plain UTF-8.
pub(crate) fn encode_export_text(content: &str, add_utf8_bom: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(content.len() + 3);
    if add_utf8_bom {
        bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    bytes.extend_from_slice(content.as_bytes());
    bytes
}

pub(crate) fn write_export_file(
    path: &Path,
    content: &str,
    add_utf8_bom: bool,
) -> std::io::Result<()> {
    if let Ok(metadata) = std::fs::symlink_metadata(path) {
        if crate::import::is_unsafe_reparse_point(&metadata) || metadata.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing to replace a directory, symlink or junction",
            ));
        }
    }
    crate::instances::write_file_atomic(path, &encode_export_text(content, add_utf8_bom))
        .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_bom_is_only_added_when_requested() {
        let content = "Sodium — 0.6.0\nВерсия: 1.0\n";
        let plain = encode_export_text(content, false);
        assert_eq!(plain, content.as_bytes());

        let with_bom = encode_export_text(content, true);
        assert_eq!(&with_bom[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(&with_bom[3..], content.as_bytes());
    }

    #[test]
    fn writes_utf8_text_to_disk_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "voidlauncher-export-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mods.csv");

        write_export_file(&path, "Название,Версия\nМод,1.0\n", true).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(
            String::from_utf8(bytes[3..].to_vec()).unwrap(),
            "Название,Версия\nМод,1.0\n"
        );

        std::fs::write(&path, "old").unwrap();
        write_export_file(&path, "plain", false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "plain");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "atomic writer must not leave temp files"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_to_replace_a_directory_destination() {
        let dir = std::env::temp_dir().join(format!(
            "voidlauncher-export-dir-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let target = dir.join("not-a-file");
        std::fs::create_dir_all(&target).unwrap();
        let err = write_export_file(&target, "data", false)
            .expect_err("an existing directory must never be replaced");
        assert!(target.is_dir());
        assert!(!err.to_string().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suggested_name_and_extension_are_sanitized() {
        assert_eq!(
            safe_suggested_name("C:\\evil\\..\\my:list", "csv"),
            "my_list.csv"
        );
        assert_eq!(
            ensure_extension(PathBuf::from("C:\\out\\list"), "csv"),
            PathBuf::from("C:\\out\\list.csv")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("C:\\out\\list.CSV"), "csv"),
            PathBuf::from("C:\\out\\list.CSV")
        );
        assert!(validate_extension("csv").is_ok());
        assert!(validate_extension("../x").is_err());
    }
}

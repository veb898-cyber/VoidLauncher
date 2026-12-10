//! Safety migration for the per-instance `servers.dat` list.
//!
//! Old VoidLauncher builds wrote `acceptTextures = 1` when a server was added,
//! which made Minecraft accept every server resource pack without asking. The
//! same byte is written by the game when the player chooses "Enable" once, so
//! the origin of an existing value cannot be proven.
//!
//! The migration therefore moves *new, unprocessed* non-zero values to the
//! prompt state, keeps an explicit `0` (the player rejected packs), creates a
//! byte-for-byte backup before every rewrite, and records every entry identity
//! it has seen. Entries that existed at an earlier migration or were configured
//! through the launcher are never reset when the file is later rewritten by
//! Minecraft or replaced by an imported/restored copy.

use crate::instances;
use crate::servers;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MARKER_VERSION: u32 = 2;

/// Serializes marker read-modify-write operations inside this process. The
/// launcher is single-instance, so no cross-process lock is required; the
/// servers.dat rewrite itself is already protected by its file-version check.
static MARKER_LOCK: Mutex<()> = Mutex::new(());

fn marker_guard() -> std::sync::MutexGuard<'static, ()> {
    MARKER_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Durable result of the migration, kept next to the instance so the UI can
/// explain what happened even when the migration was triggered by a launch.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Marker {
    version: u32,
    #[serde(default)]
    migrated: usize,
    #[serde(default)]
    backup_path: Option<String>,
    #[serde(default)]
    performed_at: Option<String>,
    #[serde(default)]
    acknowledged: bool,
    /// Identities of entries seen by an earlier migration. Their later
    /// `acceptTextures` changes are treated as deliberate user choices.
    #[serde(default)]
    baseline_keys: Vec<String>,
    /// Identities explicitly configured through the launcher. Always protected,
    /// including entries added after the last migration.
    #[serde(default)]
    user_configured_keys: Vec<String>,
}

/// UI-facing report for the Servers tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServersSecurityReport {
    /// True when this call performed a rewrite during this invocation.
    pub performed: bool,
    /// Number of entries moved from automatic acceptance to the prompt state.
    pub migrated: usize,
    /// Latest byte-for-byte backup created before a rewrite.
    pub backup_path: Option<String>,
    /// True until the user dismisses the explanation banner.
    pub notice_pending: bool,
    /// True when the game (or another edit) currently owns the instance, so the
    /// migration was deliberately postponed.
    pub deferred: bool,
    /// Non-fatal marker-write failure. The servers.dat rewrite already succeeded.
    pub error: Option<String>,
}

pub fn marker_path(instance_dir: &Path) -> PathBuf {
    instance_dir
        .join(".voidlauncher")
        .join("servers-security.json")
}

fn normalize_keys(mut keys: Vec<String>) -> Vec<String> {
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// A missing marker is a first run. An existing but unreadable marker fails
/// closed: re-running the migration would risk resetting a user's choices.
fn read_marker(instance_dir: &Path) -> std::result::Result<Option<Marker>, String> {
    let path = marker_path(instance_dir);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "The servers security marker could not be read: {error}"
            ))
        }
    };
    let mut marker: Marker = serde_json::from_str(&raw).map_err(|error| {
        format!("The servers security marker is unreadable; refusing to migrate: {error}")
    })?;
    marker.baseline_keys = normalize_keys(std::mem::take(&mut marker.baseline_keys));
    marker.user_configured_keys = normalize_keys(std::mem::take(&mut marker.user_configured_keys));
    Ok(Some(marker))
}

fn write_marker(instance_dir: &Path, marker: &Marker) -> std::result::Result<(), String> {
    let path = marker_path(instance_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(marker).map_err(|e| e.to_string())?;
    instances::write_file_atomic(&path, &bytes).map_err(|e| e.to_string())
}

fn report_from_marker(marker: &Marker, performed: bool) -> ServersSecurityReport {
    ServersSecurityReport {
        performed,
        migrated: marker.migrated,
        backup_path: marker.backup_path.clone(),
        notice_pending: marker.migrated > 0 && !marker.acknowledged,
        deferred: false,
        error: None,
    }
}

fn protected_keys(marker: &Marker) -> HashSet<String> {
    marker
        .baseline_keys
        .iter()
        .chain(marker.user_configured_keys.iter())
        .cloned()
        .collect()
}

fn current_entry_keys(servers_path: &Path) -> std::result::Result<Vec<String>, String> {
    let entries = servers::list(servers_path).map_err(|error| error.to_string())?;
    Ok(normalize_keys(
        entries
            .iter()
            .map(servers::entry_identity_for)
            .collect::<Vec<_>>(),
    ))
}

/// Version 1 had only a one-shot marker. Seeding the baseline from the file as
/// it exists now is the only choice that cannot reset a deliberate user mode.
fn upgrade_v1_marker(
    instance_dir: &Path,
    servers_path: &Path,
    marker: &Marker,
) -> std::result::Result<Marker, String> {
    let mut upgraded = marker.clone();
    upgraded.version = MARKER_VERSION;
    upgraded.baseline_keys = current_entry_keys(servers_path)?;
    write_marker(instance_dir, &upgraded)?;
    Ok(upgraded)
}

/// Check the instance's server list again. Safe to call on every launch and tab
/// open: processed/user-configured identities are preserved, while new entries
/// from an imported or restored file are moved to the prompt state once.
pub fn ensure_migrated(
    instance_dir: &Path,
    servers_path: &Path,
) -> std::result::Result<ServersSecurityReport, String> {
    let _lock = marker_guard();
    let existing = read_marker(instance_dir)?;

    let Some(mut marker) = existing else {
        let outcome = servers::migrate_accept_textures(servers_path).map_err(|e| e.to_string())?;
        let marker = Marker {
            version: MARKER_VERSION,
            migrated: outcome.changed,
            backup_path: outcome
                .backup_path
                .as_ref()
                .map(|path| path.display().to_string()),
            performed_at: Some(chrono::Utc::now().to_rfc3339()),
            acknowledged: false,
            baseline_keys: outcome.seen_keys,
            user_configured_keys: Vec::new(),
        };
        let marker_error = write_marker(instance_dir, &marker).err();
        return Ok(ServersSecurityReport {
            performed: true,
            migrated: outcome.changed,
            backup_path: marker.backup_path,
            notice_pending: outcome.changed > 0,
            deferred: false,
            error: marker_error,
        });
    };

    if marker.version == 1 {
        let upgraded = upgrade_v1_marker(instance_dir, servers_path, &marker)?;
        return Ok(report_from_marker(&upgraded, false));
    }
    if marker.version != MARKER_VERSION {
        let mut report = report_from_marker(&marker, false);
        report.error = Some(format!(
            "Unsupported servers security marker version {}; the migration was skipped.",
            marker.version
        ));
        return Ok(report);
    }

    let protected = protected_keys(&marker);
    let outcome = servers::migrate_accept_textures_protected(servers_path, &protected)
        .map_err(|e| e.to_string())?;
    let mut baseline = marker.baseline_keys.clone();
    baseline.extend(outcome.seen_keys.iter().cloned());
    baseline = normalize_keys(baseline);

    if outcome.changed > 0 {
        marker.version = MARKER_VERSION;
        marker.migrated = outcome.changed;
        marker.backup_path = outcome
            .backup_path
            .as_ref()
            .map(|path| path.display().to_string());
        marker.performed_at = Some(chrono::Utc::now().to_rfc3339());
        marker.acknowledged = false;
        marker.baseline_keys = baseline;
        let marker_error = write_marker(instance_dir, &marker).err();
        return Ok(ServersSecurityReport {
            performed: true,
            migrated: outcome.changed,
            backup_path: marker.backup_path,
            notice_pending: true,
            deferred: false,
            error: marker_error,
        });
    }

    // A new safe server must enter the baseline, otherwise a later in-game
    // "Enable" would look like an imported unsafe value and be reset.
    let marker_error = if baseline != marker.baseline_keys {
        marker.baseline_keys = baseline;
        write_marker(instance_dir, &marker).err()
    } else {
        None
    };
    let mut report = report_from_marker(&marker, false);
    report.error = marker_error;
    Ok(report)
}

/// Protect an entry before a launcher-driven write. Called while the caller
/// still holds the server edit reservation, so a concurrent migration cannot
/// observe the new value without its key being protected first.
pub fn protect_entry(
    instance_dir: &Path,
    servers_path: &Path,
    name: &str,
    ip: &str,
) -> std::result::Result<(), String> {
    let _lock = marker_guard();
    let key = servers::entry_identity(name, ip);
    let mut marker = match read_marker(instance_dir)? {
        Some(marker) if marker.version == 1 => {
            upgrade_v1_marker(instance_dir, servers_path, &marker)?
        }
        Some(marker) if marker.version != MARKER_VERSION => {
            return Err(format!(
                "Unsupported servers security marker version {}",
                marker.version
            ))
        }
        Some(marker) => marker,
        None => Marker {
            version: MARKER_VERSION,
            migrated: 0,
            backup_path: None,
            performed_at: Some(chrono::Utc::now().to_rfc3339()),
            acknowledged: false,
            baseline_keys: Vec::new(),
            user_configured_keys: Vec::new(),
        },
    };
    if !marker
        .user_configured_keys
        .iter()
        .any(|existing| existing == &key)
    {
        marker.user_configured_keys.push(key);
        marker.user_configured_keys = normalize_keys(marker.user_configured_keys);
    }
    write_marker(instance_dir, &marker)
}

/// Mark the explanation banner as seen. A version 1 marker is upgraded first,
/// seeding its baseline from the current file so no user choice is reset.
pub fn acknowledge(instance_dir: &Path, servers_path: &Path) -> std::result::Result<(), String> {
    let _lock = marker_guard();
    let Some(mut marker) = read_marker(instance_dir)? else {
        return Ok(());
    };
    if marker.version == 1 {
        marker = upgrade_v1_marker(instance_dir, servers_path, &marker)?;
    } else if marker.version != MARKER_VERSION {
        return Err(format!(
            "Unsupported servers security marker version {}",
            marker.version
        ));
    }
    if marker.acknowledged {
        return Ok(());
    }
    marker.acknowledged = true;
    write_marker(instance_dir, &marker)
}

/// Report stored by an earlier run, without touching `servers.dat`.
pub fn existing_report(instance_dir: &Path) -> Option<ServersSecurityReport> {
    read_marker(instance_dir)
        .ok()
        .flatten()
        .map(|marker| report_from_marker(&marker, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "vl-servers-security-{}-{}-{}",
            name,
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ))
    }

    fn entry_mode(path: &Path, name: &str) -> Option<bool> {
        servers::list(path)
            .unwrap()
            .into_iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .accept_textures
    }

    #[test]
    fn migration_is_one_time_and_notice_can_be_acknowledged() {
        let dir = temp_dir("once");
        std::fs::create_dir_all(&dir).unwrap();
        let servers_path = dir.join("servers.dat");
        servers::add_with_accept_textures(
            &servers_path,
            "Unsafe",
            "unsafe.example.com",
            Some(true),
        )
        .unwrap();

        let first = ensure_migrated(&dir, &servers_path).unwrap();
        assert!(first.performed);
        assert_eq!(first.migrated, 1);
        assert!(first.notice_pending);
        assert!(first
            .backup_path
            .as_ref()
            .is_some_and(|path| Path::new(path).exists()));

        let second = ensure_migrated(&dir, &servers_path).unwrap();
        assert!(!second.performed);
        assert_eq!(second.migrated, 1);
        assert!(second.notice_pending);

        acknowledge(&dir, &servers_path).unwrap();
        let third = ensure_migrated(&dir, &servers_path).unwrap();
        assert!(!third.performed);
        assert!(!third.notice_pending);

        // The safe prompt state survives and no second backup was created.
        let listed = servers::list(&servers_path).unwrap();
        assert_eq!(listed[0].accept_textures, None);
        let backups = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains("voidlauncher-backup")
            })
            .count();
        assert_eq!(backups, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imported_unsafe_entries_are_migrated_without_resetting_user_choice() {
        let dir = temp_dir("import");
        std::fs::create_dir_all(&dir).unwrap();
        let servers_path = dir.join("servers.dat");
        servers::add_with_accept_textures(&servers_path, "Keep", "keep.example.com", None).unwrap();
        servers::add_with_accept_textures(&servers_path, "Old", "old.example.com", None).unwrap();
        ensure_migrated(&dir, &servers_path).unwrap();
        assert_eq!(entry_mode(&servers_path, "Keep"), None);

        // A deliberate in-game/launcher switch to "always accept" must survive.
        let keep_fingerprint = servers::list(&servers_path).unwrap()[0].fingerprint.clone();
        servers::set_accept_textures_fingerprint(&servers_path, 0, &keep_fingerprint, Some(true))
            .unwrap();
        assert_eq!(entry_mode(&servers_path, "Keep"), Some(true));

        // Simulate importing/restoring a different servers.dat: it keeps the
        // existing identity but also brings a previously unseen unsafe entry.
        let imported = dir.join("imported.dat");
        servers::add_with_accept_textures(&imported, "Keep", "keep.example.com", Some(true))
            .unwrap();
        servers::add_with_accept_textures(&imported, "NewUnsafe", "new.example.com", Some(true))
            .unwrap();
        std::fs::copy(&imported, &servers_path).unwrap();

        let report = ensure_migrated(&dir, &servers_path).unwrap();
        assert!(report.performed);
        assert_eq!(report.migrated, 1, "only the new unsafe entry is migrated");
        assert!(report.notice_pending);
        assert_eq!(
            entry_mode(&servers_path, "Keep"),
            Some(true),
            "the deliberately enabled existing server is preserved"
        );
        assert_eq!(
            entry_mode(&servers_path, "NewUnsafe"),
            None,
            "the imported unseen unsafe server is moved to prompt"
        );
        let _ = std::fs::remove_file(&imported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_protected_entry_survives_later_migration() {
        let dir = temp_dir("protect");
        std::fs::create_dir_all(&dir).unwrap();
        let servers_path = dir.join("servers.dat");
        servers::add_with_accept_textures(&servers_path, "Base", "base.example.com", None).unwrap();
        ensure_migrated(&dir, &servers_path).unwrap();

        protect_entry(&dir, &servers_path, "New", "new.example.com").unwrap();
        servers::add_with_accept_textures(&servers_path, "New", "new.example.com", Some(true))
            .unwrap();

        let report = ensure_migrated(&dir, &servers_path).unwrap();
        assert_eq!(report.migrated, 0);
        assert_eq!(entry_mode(&servers_path, "New"), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_is_not_marked_as_migrated() {
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let servers_path = dir.join("servers.dat");
        std::fs::write(&servers_path, b"not NBT").unwrap();
        assert!(ensure_migrated(&dir, &servers_path).is_err());
        assert!(!marker_path(&dir).exists());
        assert_eq!(std::fs::read(&servers_path).unwrap(), b"not NBT");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_marker_fails_closed() {
        let dir = temp_dir("corrupt-marker");
        std::fs::create_dir_all(&dir).unwrap();
        let servers_path = dir.join("servers.dat");
        servers::add_with_accept_textures(&servers_path, "A", "a.example.com", Some(true)).unwrap();
        let marker = marker_path(&dir);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, b"{not json").unwrap();

        assert!(ensure_migrated(&dir, &servers_path).is_err());
        assert_eq!(entry_mode(&servers_path, "A"), Some(true));
        assert_eq!(std::fs::read(&marker).unwrap(), b"{not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v1_marker_is_upgraded_without_rewriting_the_file() {
        let dir = temp_dir("v1");
        std::fs::create_dir_all(&dir).unwrap();
        let servers_path = dir.join("servers.dat");
        servers::add_with_accept_textures(&servers_path, "Old", "old.example.com", Some(true))
            .unwrap();
        write_marker(
            &dir,
            &Marker {
                version: 1,
                migrated: 1,
                backup_path: None,
                performed_at: None,
                acknowledged: true,
                baseline_keys: Vec::new(),
                user_configured_keys: Vec::new(),
            },
        )
        .unwrap();

        let report = ensure_migrated(&dir, &servers_path).unwrap();
        assert!(!report.performed);
        assert_eq!(
            entry_mode(&servers_path, "Old"),
            Some(true),
            "v1 upgrade must not reset an existing choice"
        );
        let marker = read_marker(&dir).unwrap().unwrap();
        assert_eq!(marker.version, MARKER_VERSION);
        assert_eq!(marker.baseline_keys.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

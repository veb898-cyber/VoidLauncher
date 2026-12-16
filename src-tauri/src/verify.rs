//! Instance file verification and repair.
//!
//! `verify_instance` is a fully offline integrity scan: it checks
//! launcher-managed files (version metadata, client JAR, libraries,
//! assets, loader profile, Java runtime) against the locally stored
//! version JSON, and reports user-managed content (mods, resource packs,
//! shader packs) as read-only issues.
//!
//! `repair_instance` re-downloads only the launcher-managed files that
//! failed verification, restoring metadata, client JAR, libraries, assets,
//! the loader profile, and a missing Java runtime. User content is never
//! deleted or replaced.

use crate::config::AppConfig;
use crate::download;
use crate::error::{LauncherError, Result};
use crate::import::check_safe_remote_path;
use crate::instances::{self, Instance, LoaderType};
use crate::modloaders;
use crate::versions::{self, VersionInfo};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

#[cfg(test)]
pub(crate) struct VerifyScanHook {
    pub instance_name: String,
    pub started: std::sync::mpsc::Sender<()>,
    pub release: std::sync::Arc<std::sync::Barrier>,
}

#[cfg(test)]
static VERIFY_SCAN_HOOK: std::sync::OnceLock<std::sync::Mutex<Option<VerifyScanHook>>> =
    std::sync::OnceLock::new();

#[cfg(test)]
pub(crate) fn set_verify_scan_hook(hook: Option<VerifyScanHook>) {
    let slot = VERIFY_SCAN_HOOK.get_or_init(|| std::sync::Mutex::new(None));
    *slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = hook;
}

#[cfg(test)]
fn run_verify_scan_hook(instance_name: &str) {
    let hook = {
        let mut slot = VERIFY_SCAN_HOOK
            .get_or_init(|| std::sync::Mutex::new(None))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot
            .as_ref()
            .is_some_and(|hook| hook.instance_name == instance_name)
        {
            slot.take()
        } else {
            None
        }
    };
    if let Some(hook) = hook {
        let _ = hook.started.send(());
        hook.release.wait();
    }
}

/// Maximum number of individual issues listed per category in the report
/// (the full count is still tracked in `issue_count`).
const MAX_ISSUES_LISTED: usize = 100;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VerifyIssue {
    /// Path relative to the launcher data or instance directory.
    pub path: String,
    /// Stable kind identifier. Frontend labels live in
    /// `src/components/instances/verifyIssueLabels.ts`.
    pub kind: String,
    /// True when repair can fix this issue by re-downloading.
    pub repairable: bool,
    /// Extra diagnostic context for the kind. For example, "outdated_loader"
    /// carries the loader version range the mod asked for (e.g. ">=0.19.5"),
    /// while generation issues carry the underlying error or path detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VerifyCategory {
    /// "metadata" | "minecraft" | "libraries" | "assets" | "loader" | "java" | "content"
    pub id: String,
    pub checked: u32,
    /// Total number of issues (may exceed `issues.len()` when capped).
    pub issue_count: u32,
    pub issues: Vec<VerifyIssue>,
    /// Files proven against a trusted checksum in this scan.
    #[serde(default)]
    pub verified: u32,
    /// Files that exist (and may have passed a size check) but have no
    /// trusted checksum to prove their contents.
    #[serde(default)]
    pub unverified: u32,
    /// `verified` for this category comes from a local sidecar fingerprint,
    /// not from a checksum supplied by the content source. It detects later
    /// edits but does not prove provenance.
    #[serde(default)]
    pub fingerprint_only: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VerifyReport {
    pub categories: Vec<VerifyCategory>,
    /// Issues that repair can fix (launcher-managed files only).
    pub repairable_count: u32,
    /// User-content issues (reported but never auto-repaired).
    pub content_issues: u32,
    pub healthy: bool,
    /// "quick" | "deep" — what the scan actually proved.
    #[serde(default)]
    pub mode: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct RepairSummary {
    pub repaired: u32,
    pub failed: u32,
    pub content_skipped: u32,
    pub errors: Vec<String>,
}

#[derive(Clone, Serialize)]
struct RepairProgress {
    stage: String,
    percent: f64,
    message: String,
}

struct CategoryBuilder {
    id: &'static str,
    checked: u32,
    issue_count: u32,
    issues: Vec<VerifyIssue>,
    verified: u32,
    unverified: u32,
}

impl CategoryBuilder {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            checked: 0,
            issue_count: 0,
            issues: Vec::new(),
            verified: 0,
            unverified: 0,
        }
    }

    fn add_issue(&mut self, path: impl Into<String>, kind: &str, repairable: bool) {
        self.add_issue_with_detail(path, kind, repairable, None);
    }

    fn add_issue_with_detail(
        &mut self,
        path: impl Into<String>,
        kind: &str,
        repairable: bool,
        detail: Option<String>,
    ) {
        self.issue_count += 1;
        if self.issues.len() < MAX_ISSUES_LISTED {
            self.issues.push(VerifyIssue {
                path: path.into(),
                kind: kind.to_string(),
                repairable,
                detail,
            });
        }
    }

    fn build(self) -> VerifyCategory {
        VerifyCategory {
            id: self.id.to_string(),
            checked: self.checked,
            issue_count: self.issue_count,
            issues: self.issues,
            verified: self.verified,
            unverified: self.unverified,
            fingerprint_only: false,
        }
    }
}

/// How thoroughly file contents are proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyMode {
    /// Existence, expected size (when known) and archive readability.
    Quick,
    /// Quick checks plus trusted SHA-1/SHA-256/SHA-512 hashes.
    Deep,
}

impl VerifyMode {
    pub fn parse(s: &str) -> std::result::Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "quick" => Self::Quick,
            "deep" => Self::Deep,
            other => return Err(format!("Unknown verify mode: {}", other)),
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Deep => "deep",
        }
    }
}

fn loader_type_str(loader: &LoaderType) -> &'static str {
    match loader {
        LoaderType::Vanilla => "Vanilla",
        LoaderType::Fabric => "Fabric",
        LoaderType::Forge => "Forge",
        LoaderType::NeoForge => "NeoForge",
    }
}

pub(crate) fn load_local_version_info(
    versions_dir: &Path,
    mc_version: &str,
) -> Option<VersionInfo> {
    let path = versions_dir
        .join(mc_version)
        .join(format!("{}.json", mc_version));
    let contents = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&contents).ok()
}

#[derive(Default)]
struct ContentScan {
    issues: Vec<VerifyIssue>,
    checked: u32,
    verified: u32,
    unverified: u32,
}

/// Match a file against a trusted content hash, choosing the algorithm from
/// the recorded hash length: SHA-1 (40), SHA-256 (64) or SHA-512 (128).
fn content_hash_matches(path: &Path, expected: &str) -> Option<bool> {
    let expected = expected.trim().to_ascii_lowercase();
    if !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let actual = match expected.len() {
        40 => download::hash_file_sha1(path).ok()?,
        64 => download::hash_file_sha256(path).ok()?,
        128 => {
            use sha2::{Digest, Sha512};
            use std::io::Read;
            let mut file = std::fs::File::open(path).ok()?;
            let mut hasher = Sha512::new();
            let mut buf = [0u8; 64 * 1024];
            loop {
                let read = file.read(&mut buf).ok()?;
                if read == 0 {
                    break;
                }
                hasher.update(&buf[..read]);
            }
            hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        }
        _ => return None,
    };
    Some(actual == expected)
}

/// A truncated archive usually keeps the ZIP magic even though its central
/// directory is broken, so opening it is the cheap integrity check that magic
/// alone cannot provide. An archive the reader refuses to support (encrypted
/// or unknown compression) is not evidence that the file is damaged.
fn content_archive_readable(path: &Path) -> ArchiveStreamCheck {
    if download::verify_zip_magic(path).is_err() {
        return ArchiveStreamCheck::Corrupt;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return ArchiveStreamCheck::Unverified;
    };
    let archive = match zip::ZipArchive::new(std::io::BufReader::new(file)) {
        Ok(archive) => archive,
        Err(error) => return zip_error_check(&error),
    };
    if archive.is_empty() {
        ArchiveStreamCheck::Corrupt
    } else {
        ArchiveStreamCheck::Valid
    }
}

/// Deep-only: decompress every entry into a sink so the ZIP reader validates
/// offsets and per-entry CRC. Nothing is written to disk and no entry is held
/// in memory; a broken payload fails the copy.
///
/// Deep verification is user-initiated, but a malicious archive must not be
/// able to keep it busy indefinitely. These caps are far above real mods,
/// resource packs and shader packs; when they are hit the archive is reported
/// as unverified (we could not finish checking it), never as corrupt.
const DEEP_ARCHIVE_MAX_ENTRIES: usize = 65_536;
const DEEP_ARCHIVE_MAX_BYTES: u64 = 1024 * 1024 * 1024;
const DEEP_ARCHIVE_MAX_DURATION: std::time::Duration = std::time::Duration::from_secs(60);
/// A whole Deep scan is user-initiated and the dialog cannot be closed while
/// it runs. Bound the total time across many archives, not just each archive;
/// files that were not reached are reported as unverified.
const DEEP_SCAN_MAX_DURATION: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveStreamCheck {
    /// Every entry was fully read and its CRC matched.
    Valid,
    /// The archive structure or entry data is broken.
    Corrupt,
    /// Encryption, an unsupported compression method, a resource cap or a
    /// transient I/O problem prevents a conclusion.
    Unverified,
}

fn zip_error_check(error: &zip::result::ZipError) -> ArchiveStreamCheck {
    use zip::result::ZipError;
    match error {
        ZipError::InvalidArchive(_) | ZipError::FileNotFound => ArchiveStreamCheck::Corrupt,
        ZipError::UnsupportedArchive(_) | ZipError::InvalidPassword => {
            ArchiveStreamCheck::Unverified
        }
        ZipError::Io(error) => io_error_check(error),
        // `ZipError` is non-exhaustive; a future variant is not proof that
        // the user's file is damaged.
        _ => ArchiveStreamCheck::Unverified,
    }
}

fn io_error_check(error: &std::io::Error) -> ArchiveStreamCheck {
    // A CRC mismatch and a truncated deflate stream surface as invalid data
    // or EOF. Anything else (sharing violation, permission) is not proof
    // that the file is damaged.
    if matches!(
        error.kind(),
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
    ) {
        ArchiveStreamCheck::Corrupt
    } else {
        ArchiveStreamCheck::Unverified
    }
}

fn content_archive_streams(path: &Path) -> ArchiveStreamCheck {
    content_archive_streams_with_limits(
        path,
        DEEP_ARCHIVE_MAX_ENTRIES,
        DEEP_ARCHIVE_MAX_BYTES,
        DEEP_ARCHIVE_MAX_DURATION,
    )
}

fn content_archive_streams_with_limits(
    path: &Path,
    max_entries: usize,
    max_bytes: u64,
    max_duration: std::time::Duration,
) -> ArchiveStreamCheck {
    // A file that cannot even be opened (sharing violation, permissions) is
    // not proven corrupt.
    let Ok(file) = std::fs::File::open(path) else {
        return ArchiveStreamCheck::Unverified;
    };
    let mut archive = match zip::ZipArchive::new(std::io::BufReader::new(file)) {
        Ok(archive) => archive,
        Err(error) => return zip_error_check(&error),
    };
    if archive.len() > max_entries {
        return ArchiveStreamCheck::Unverified;
    }
    let started = std::time::Instant::now();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    for index in 0..archive.len() {
        let mut entry = match archive.by_index(index) {
            Ok(entry) => entry,
            Err(error) => return zip_error_check(&error),
        };
        if entry.is_dir() {
            continue;
        }
        // Without the password these entries cannot be decompressed; that is
        // an unsupported archive, not a damaged one. Unsupported compression
        // methods are reported the same way by `by_index`.
        if entry.encrypted() {
            return ArchiveStreamCheck::Unverified;
        }
        // The declared size is attacker-controlled, but a mismatch is not
        // corruption by itself; the real budget below is enforced on bytes
        // actually produced.
        if entry.size() > max_bytes.saturating_sub(total) {
            return ArchiveStreamCheck::Unverified;
        }
        loop {
            if started.elapsed() > max_duration {
                return ArchiveStreamCheck::Unverified;
            }
            match entry.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    total = total.saturating_add(read as u64);
                    if total > max_bytes {
                        return ArchiveStreamCheck::Unverified;
                    }
                }
                Err(error) => return io_error_check(&error),
            }
        }
    }
    ArchiveStreamCheck::Valid
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetObjectState {
    Healthy,
    Missing,
    Corrupt,
    Unreadable,
}

/// A launcher-managed asset is corrupt when its size differs or its content
/// fails the published SHA-1. Missing files are left to the downloader; an
/// unreadable file is a failure to report, not a healthy object.
fn asset_object_state(path: &Path, hash: &str, size: u64) -> AssetObjectState {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return AssetObjectState::Missing;
        }
        Err(_) => return AssetObjectState::Unreadable,
    };
    if metadata.len() != size {
        return AssetObjectState::Corrupt;
    }
    match download::verify_sha1(path, hash) {
        Ok(true) => AssetObjectState::Healthy,
        Ok(false) => AssetObjectState::Corrupt,
        Err(_) => AssetObjectState::Unreadable,
    }
}

/// Structural validation shared by every asset-index consumer. A file that
/// merely parses as JSON is not necessarily a usable asset index.
pub(crate) fn validate_asset_index(index: &versions::AssetIndexData) -> Result<()> {
    index.validate_structure()
}

/// Result of the cheap launch-time check. `paths` holds every object that must
/// be (re)downloaded; `hashed`/`cached` expose how much work the check did so
/// tests can prove the cache avoids re-hashing on the next launch.
#[derive(Debug, Default, Clone)]
pub(crate) struct LaunchAssetCheck {
    pub missing: usize,
    pub corrupt: usize,
    pub unreadable: usize,
    pub paths: Vec<PathBuf>,
    pub hashed: usize,
    pub cached: usize,
}

impl LaunchAssetCheck {
    pub(crate) fn is_healthy(&self) -> bool {
        self.missing == 0 && self.corrupt == 0 && self.unreadable == 0
    }

    pub(crate) fn issue_count(&self) -> usize {
        self.missing + self.corrupt + self.unreadable
    }
}

const ASSET_VERIFY_CACHE_FILE: &str = ".voidlauncher-asset-verify.json";
const ASSET_VERIFY_CACHE_MAX_BYTES: u64 = 32 * 1024 * 1024;
const ASSET_VERIFY_CACHE_MAX_ENTRIES: usize = 100_000;

#[derive(Debug, Default, Serialize, Deserialize)]
struct AssetVerifyCache {
    entries: std::collections::HashMap<String, AssetVerifyCacheEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AssetVerifyCacheEntry {
    size: u64,
    modified_nanos: u128,
    hash: String,
}

fn asset_cache_key(assets_dir: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(assets_dir).ok()?;
    Some(
        relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

fn file_modified_nanos(metadata: &std::fs::Metadata) -> Option<u128> {
    metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos())
}

fn read_asset_verify_cache(assets_dir: &Path) -> AssetVerifyCache {
    let path = assets_dir.join(ASSET_VERIFY_CACHE_FILE);
    let Ok(metadata) = std::fs::metadata(&path) else {
        return AssetVerifyCache::default();
    };
    if metadata.len() > ASSET_VERIFY_CACHE_MAX_BYTES {
        return AssetVerifyCache::default();
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_asset_verify_cache(assets_dir: &Path, cache: &AssetVerifyCache) {
    let Ok(json) = serde_json::to_vec(cache) else {
        return;
    };
    let path = assets_dir.join(ASSET_VERIFY_CACHE_FILE);
    let temp = assets_dir.join(format!(
        ".voidlauncher-asset-verify-{}.tmp",
        std::process::id()
    ));
    if std::fs::write(&temp, json).is_ok() {
        let _ = std::fs::rename(&temp, &path);
    }
    let _ = std::fs::remove_file(&temp);
}

/// Check every object referenced by `index` before launch. Existence and size
/// are always checked; content hashes are checked on the first sight of a file
/// and cached by (size, mtime, hash), so subsequent launches do not re-hash
/// gigabytes of assets. A changed file automatically misses the cache.
pub(crate) fn check_asset_objects_for_launch(
    assets_dir: &Path,
    index: &versions::AssetIndexData,
) -> Result<LaunchAssetCheck> {
    validate_asset_index(index)?;
    let objects_dir = assets_dir.join("objects");
    let cache = read_asset_verify_cache(assets_dir);
    let mut next_cache = AssetVerifyCache::default();
    let mut check = LaunchAssetCheck::default();

    for object in index.objects.values() {
        let hash_prefix = &object.hash[..2];
        let path = objects_dir.join(hash_prefix).join(&object.hash);
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                check.missing += 1;
                check.paths.push(path);
                continue;
            }
            Err(_) => {
                check.unreadable += 1;
                check.paths.push(path);
                continue;
            }
        };
        if metadata.len() != object.size {
            check.corrupt += 1;
            check.paths.push(path);
            continue;
        }
        let key = asset_cache_key(assets_dir, &path).unwrap_or_else(|| object.hash.clone());
        let modified_nanos = file_modified_nanos(&metadata);
        if let (Some(modified), Some(entry)) = (modified_nanos, cache.entries.get(&key)) {
            if entry.size == metadata.len()
                && entry.modified_nanos == modified
                && entry.hash == object.hash
            {
                check.cached += 1;
                next_cache.entries.insert(key, entry.clone());
                continue;
            }
        }
        check.hashed += 1;
        match download::verify_sha1(&path, &object.hash) {
            Ok(true) => {
                if let Some(modified) = modified_nanos {
                    next_cache.entries.insert(
                        key,
                        AssetVerifyCacheEntry {
                            size: metadata.len(),
                            modified_nanos: modified,
                            hash: object.hash.clone(),
                        },
                    );
                }
            }
            Ok(false) => {
                check.corrupt += 1;
                check.paths.push(path);
            }
            Err(_) => {
                check.unreadable += 1;
                check.paths.push(path);
            }
        }
    }

    // Bound the cache and drop entries for objects no longer in this index.
    if next_cache.entries.len() > ASSET_VERIFY_CACHE_MAX_ENTRIES {
        next_cache.entries.clear();
    }
    write_asset_verify_cache(assets_dir, &next_cache);
    Ok(check)
}

fn is_stale_partial(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .map(|age| age > std::time::Duration::from_secs(600))
        .unwrap_or(false)
}

/// Scan user-managed content directories. Read-only: never modifies. `dirs`
/// selects which of `mods` / `resourcepacks` / `shaderpacks` to inspect.
///
/// Quick mode proves archives are readable; Deep mode also checks the full
/// file against the hash recorded in the content sidecar, when one exists.
/// A file without a trusted hash is counted as `unverified`, never as valid.
fn scan_content(
    instances_dir: &Path,
    instance: &Instance,
    dirs: &[&str],
    mode: VerifyMode,
) -> ContentScan {
    let mut scan = ContentScan::default();
    let mc_dir = instance.minecraft_dir(instances_dir);
    let instance_root = std::fs::canonicalize(&mc_dir).ok();
    let deep_started = std::time::Instant::now();
    for dir_name in dirs {
        let content_dir = mc_dir.join(dir_name);
        // A junctioned mods/resourcepacks folder must not make the scanner
        // read or hash files outside the instance.
        if let Some(root) = &instance_root {
            match std::fs::canonicalize(&content_dir) {
                Ok(canon) if canon.starts_with(root) => {}
                Ok(_) => {
                    scan.issues.push(VerifyIssue {
                        path: format!("{dir_name}/"),
                        kind: "unsafe".to_string(),
                        repairable: false,
                        detail: Some("outside the instance".to_string()),
                    });
                    continue;
                }
                Err(_) => continue,
            }
        }
        let Ok(entries) = std::fs::read_dir(&content_dir) else {
            continue;
        };
        let content_type = crate::content::content_type_for_dir(dir_name);
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.ends_with(".disabled") {
                continue;
            }
            if !path.is_file() {
                // Resource packs and shader packs may legitimately be folders;
                // there is no single file hash to prove them against.
                continue;
            }
            if name.to_lowercase().ends_with(".part") {
                if is_stale_partial(&path) {
                    scan.checked += 1;
                    scan.issues.push(VerifyIssue {
                        path: format!("{}/{}", dir_name, name),
                        kind: "incomplete".to_string(),
                        repairable: false,
                        detail: None,
                    });
                }
                continue;
            }
            let lower = name.to_lowercase();
            if !(lower.ends_with(".jar") || lower.ends_with(".zip")) {
                continue;
            }
            scan.checked += 1;
            match content_archive_readable(&path) {
                ArchiveStreamCheck::Valid => {}
                ArchiveStreamCheck::Corrupt => {
                    scan.issues.push(VerifyIssue {
                        path: format!("{}/{}", dir_name, name),
                        kind: "corrupt".to_string(),
                        repairable: false,
                        detail: None,
                    });
                    continue;
                }
                ArchiveStreamCheck::Unverified => {
                    scan.unverified += 1;
                    continue;
                }
            }
            if mode == VerifyMode::Quick {
                scan.unverified += 1;
                continue;
            }
            if deep_started.elapsed() >= DEEP_SCAN_MAX_DURATION {
                scan.unverified += 1;
                continue;
            }
            match content_archive_streams(&path) {
                ArchiveStreamCheck::Valid => {}
                ArchiveStreamCheck::Corrupt => {
                    scan.issues.push(VerifyIssue {
                        path: format!("{}/{}", dir_name, name),
                        kind: "corrupt".to_string(),
                        repairable: false,
                        detail: Some("archive entry".to_string()),
                    });
                    continue;
                }
                // Encrypted/unsupported entries and very large archives are
                // not a reason to call a user's file corrupt.
                ArchiveStreamCheck::Unverified => {
                    scan.unverified += 1;
                    continue;
                }
            }
            let sidecar = crate::content::InstalledContent::read(&content_dir, &name, content_type);
            match sidecar
                .hash
                .as_deref()
                .and_then(|h| content_hash_matches(&path, h))
            {
                Some(true) => scan.verified += 1,
                Some(false) => scan.issues.push(VerifyIssue {
                    path: format!("{}/{}", dir_name, name),
                    kind: "hash_mismatch".to_string(),
                    repairable: false,
                    detail: Some("content sidecar".to_string()),
                }),
                None => scan.unverified += 1,
            }
        }
    }
    scan
}

/// Read `depends.fabricloader` from a mod jar's `fabric.mod.json`.
/// `None` when the file is not a Fabric mod, declares no loader requirement,
/// or cannot be read (corrupt archives are reported by `scan_content`).
fn fabric_loader_dep(jar: &Path) -> Option<Vec<String>> {
    const MAX_FABRIC_MOD_JSON_BYTES: u64 = 4 * 1024 * 1024;
    let file = std::fs::File::open(jar).ok()?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    if archive.has_duplicate_names() {
        return None;
    }
    let mut entry = archive.by_name("fabric.mod.json").ok()?;
    let contents =
        crate::import::read_zip_entry_text(&mut entry, MAX_FABRIC_MOD_JSON_BYTES).ok()?;
    let json: serde_json::Value = serde_json::from_str(&contents).ok()?;
    match json.get("depends")?.get("fabricloader")? {
        serde_json::Value::String(s) => Some(vec![s.clone()]),
        serde_json::Value::Array(a) => {
            let ranges: Vec<String> = a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            if ranges.is_empty() {
                None
            } else {
                Some(ranges)
            }
        }
        _ => None,
    }
}

/// Does `installed` satisfy one simple Fabric version range ("\u22650.19.5"
/// style)? Supports plain comparators mods actually use; `None` for ranges
/// with syntax we do not model (\u201c*\u201d, wildcards, pre-release/build tails of
/// the constraint) so unusual constraints can never produce a false warning.
fn version_satisfies(installed: &str, range: &str) -> Option<bool> {
    use std::cmp::Ordering;
    let range = range.trim();
    if range.is_empty() || range == "*" {
        return None;
    }
    if range
        .chars()
        .any(|c| matches!(c, 'x' | 'X' | '*' | '^' | '~'))
    {
        return None;
    }
    let (op, version) = [">=", "<=", "==", ">", "<", "="]
        .iter()
        .find_map(|op| range.strip_prefix(op).map(|v| (*op, v)))
        .unwrap_or(("=", range));
    // Keep digits and dots only ("0.19.5-", "0.19.5+build" \u2192 "0.19.5").
    let version: String = version
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if version.is_empty() || version.ends_with('.') {
        return None;
    }
    let ord = crate::modloaders::prism_meta::compare_versions(installed, &version);
    Some(match op {
        ">=" => ord != Ordering::Less,
        "<=" => ord != Ordering::Greater,
        ">" => ord == Ordering::Greater,
        "<" => ord == Ordering::Less,
        _ => ord == Ordering::Equal,
    })
}

/// Fabric mods whose `depends.fabricloader` the instance's loader version
/// does not satisfy. This failure aborts the run at mod resolution before
/// any crash report exists, so the launch log used to say "nothing found"
/// and verification called the files fine (owner bug). Read-only warning:
/// updating Fabric Loader fixes it, repair cannot.
fn scan_fabric_loader_requirements(instances_dir: &Path, instance: &Instance) -> Vec<VerifyIssue> {
    if instance.loader != LoaderType::Fabric {
        return Vec::new();
    }
    let Some(installed) = instance.loader_version.as_deref().filter(|v| !v.is_empty()) else {
        return Vec::new();
    };
    let dir = instance.minecraft_dir(instances_dir).join("mods");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut issues = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.ends_with(".disabled") {
            continue;
        }
        if !name.to_lowercase().ends_with(".jar") {
            continue;
        }
        let Some(ranges) = fabric_loader_dep(&path) else {
            continue;
        };
        let mut violated: Option<String> = None;
        let mut skip = false;
        for range in &ranges {
            match version_satisfies(installed, range) {
                Some(true) => {}
                Some(false) => {
                    violated = Some(range.clone());
                    break;
                }
                None => {
                    skip = true;
                    break;
                }
            }
        }
        if skip {
            continue;
        }
        if let Some(range) = violated {
            issues.push(VerifyIssue {
                path: format!("mods/{}", name),
                kind: "outdated_loader".to_string(),
                repairable: false,
                detail: Some(range),
            });
        }
    }
    issues
}

fn check_library_file(
    cat: &mut CategoryBuilder,
    path: &Path,
    sha1: &str,
    expected_size: u64,
    display: &str,
    mode: VerifyMode,
) {
    cat.checked += 1;
    let Ok(metadata) = std::fs::metadata(path) else {
        cat.add_issue(display, "missing", true);
        return;
    };
    if metadata.len() == 0 {
        cat.add_issue(display, "corrupt", true);
        return;
    }
    if expected_size > 0 && metadata.len() != expected_size {
        cat.add_issue(display, "size_mismatch", true);
        return;
    }
    if mode == VerifyMode::Quick {
        // A size match is useful evidence, but it is not proof of contents.
        cat.unverified += 1;
        return;
    }
    if sha1.is_empty() {
        // No provider checksum: `exists()` is not proof of a usable JAR.
        // At least reject a truncated/non-archive file so Repair can act;
        // otherwise report it honestly as unverified (not verified).
        match content_archive_readable(path) {
            ArchiveStreamCheck::Valid => cat.unverified += 1,
            ArchiveStreamCheck::Corrupt => cat.add_issue(display, "corrupt", true),
            ArchiveStreamCheck::Unverified => cat.unverified += 1,
        }
        return;
    }
    match download::verify_sha1(path, sha1) {
        Ok(true) => cat.verified += 1,
        Ok(false) => cat.add_issue(display, "corrupt", true),
        Err(_) => cat.unverified += 1,
    }
}

/// Typed variant used by Fabric, whose libraries may carry SHA-256/SHA-512 or
/// an explicit same-origin repository checksum instead of only SHA-1.
fn check_library_file_typed(
    cat: &mut CategoryBuilder,
    path: &Path,
    expected: Option<&crate::integrity::HashSpec>,
    expected_size: u64,
    display: &str,
    mode: VerifyMode,
) {
    cat.checked += 1;
    let Ok(metadata) = std::fs::metadata(path) else {
        cat.add_issue(display, "missing", true);
        return;
    };
    if metadata.len() == 0 {
        cat.add_issue(display, "corrupt", true);
        return;
    }
    if expected_size > 0 && metadata.len() != expected_size {
        cat.add_issue(display, "size_mismatch", true);
        return;
    }
    if mode == VerifyMode::Quick {
        // A size match is useful evidence, but it is not proof of contents.
        cat.unverified += 1;
        return;
    }
    let Some(expected) = expected else {
        // No provider checksum: `exists()` is not proof of a usable JAR.
        // At least reject a truncated/non-archive file so Repair can act;
        // otherwise report it honestly as unverified (not verified).
        match content_archive_readable(path) {
            ArchiveStreamCheck::Valid => cat.unverified += 1,
            ArchiveStreamCheck::Corrupt => cat.add_issue(display, "corrupt", true),
            ArchiveStreamCheck::Unverified => cat.unverified += 1,
        }
        return;
    };
    match expected.verify_file(path) {
        Ok(true) => cat.verified += 1,
        Ok(false) => cat.add_issue(display, "corrupt", true),
        Err(_) => cat.unverified += 1,
    }
}

/// Which parts of an instance a verification run inspects: everything,
/// launcher-managed files only, or one user-content folder. Repair is always
/// launcher-only regardless of scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyScope {
    All,
    Launcher,
    Mods,
    Resourcepacks,
    Shaderpacks,
}

impl VerifyScope {
    pub fn parse(s: &str) -> std::result::Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "launcher" => Self::Launcher,
            "mods" => Self::Mods,
            "resourcepacks" => Self::Resourcepacks,
            "shaderpacks" => Self::Shaderpacks,
            other => return Err(format!("Unknown verify scope: {}", other)),
        })
    }

    /// Content-only scopes: fast path that skips every launcher check.
    fn content_only_dirs(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Mods => Some(&["mods"]),
            Self::Resourcepacks => Some(&["resourcepacks"]),
            Self::Shaderpacks => Some(&["shaderpacks"]),
            Self::All | Self::Launcher => None,
        }
    }
}

/// Report for a content-only scope: no launcher categories, nothing repairable.
fn content_only_report(
    config: &AppConfig,
    instance: &Instance,
    dirs: &[&str],
    mode: VerifyMode,
) -> VerifyReport {
    let instances_dir = config.instances_dir();
    let scan = scan_content(&instances_dir, instance, dirs, mode);
    let mut content_issues = scan.issues;
    if dirs.contains(&"mods") {
        content_issues.extend(scan_fabric_loader_requirements(&instances_dir, instance));
    }
    let content_issues_count = content_issues.len() as u32;
    let categories = vec![VerifyCategory {
        id: "content".to_string(),
        checked: scan.checked,
        issue_count: content_issues_count,
        issues: content_issues,
        verified: scan.verified,
        unverified: scan.unverified,
        fingerprint_only: true,
    }];
    VerifyReport {
        categories,
        repairable_count: 0,
        content_issues: content_issues_count,
        healthy: content_issues_count == 0,
        mode: mode.as_str().to_string(),
    }
}

/// Offline verification of a single instance against its locally stored
/// version metadata. Never touches the network and never modifies files.
#[cfg(test)]
pub fn verify_instance(config: &AppConfig, instance: &Instance) -> VerifyReport {
    verify_instance_scoped_mode(config, instance, VerifyScope::All, VerifyMode::Deep)
}

/// Scoped variant of [`verify_instance`]: `Launcher` skips user content,
/// content-only scopes (mods / resource packs / shader packs) skip every
/// launcher check and cost only a directory scan. Keeps the historical
/// deep scan for internal callers.
pub fn verify_instance_scoped(
    config: &AppConfig,
    instance: &Instance,
    scope: VerifyScope,
) -> VerifyReport {
    verify_instance_scoped_mode(config, instance, scope, VerifyMode::Deep)
}

/// Scoped + explicitly selected quick/deep scan.
pub fn verify_instance_scoped_mode(
    config: &AppConfig,
    instance: &Instance,
    scope: VerifyScope,
    mode: VerifyMode,
) -> VerifyReport {
    #[cfg(test)]
    run_verify_scan_hook(&instance.name);
    if let Some(dirs) = scope.content_only_dirs() {
        return content_only_report(config, instance, dirs, mode);
    }
    let versions_dir = config.versions_dir();
    let libraries_dir = config.libraries_dir();
    let instances_dir = config.instances_dir();
    let assets_dir = config.assets_dir();

    // The instance's MC version becomes a directory name under `versions/`.
    // A tampered instance.json must not make verification stat outside it.
    if crate::import::check_safe_file_name(&instance.mc_version).is_err() {
        return VerifyReport {
            categories: vec![VerifyCategory {
                id: "metadata".to_string(),
                checked: 1,
                issue_count: 1,
                issues: vec![VerifyIssue {
                    path: format!("versions/{}/", instance.mc_version),
                    kind: "unsafe".to_string(),
                    repairable: false,
                    detail: None,
                }],
                verified: 0,
                unverified: 0,
                fingerprint_only: false,
            }],
            repairable_count: 0,
            content_issues: 0,
            healthy: false,
            mode: mode.as_str().to_string(),
        };
    }

    let version_info = load_local_version_info(&versions_dir, &instance.mc_version);

    // ── metadata ────────────────────────────────────────────────
    let mut metadata = CategoryBuilder::new("metadata");
    metadata.checked = 1;
    let version_json = versions_dir
        .join(&instance.mc_version)
        .join(format!("{}.json", instance.mc_version));
    if !version_json.exists() {
        metadata.add_issue(
            format!(
                "versions/{}/{}.json",
                instance.mc_version, instance.mc_version
            ),
            "missing",
            true,
        );
    } else if version_info.is_none() {
        metadata.add_issue(
            format!(
                "versions/{}/{}.json",
                instance.mc_version, instance.mc_version
            ),
            "corrupt",
            true,
        );
    }
    let metadata = metadata.build();

    // ── minecraft (client JAR) ──────────────────────────────────
    let mut minecraft = CategoryBuilder::new("minecraft");
    minecraft.checked = 1;
    let client_path = versions_dir.join(&instance.mc_version).join("client.jar");
    let legacy_path = versions_dir
        .join(&instance.mc_version)
        .join(format!("{}.jar", instance.mc_version));
    let client_display = format!("versions/{}/client.jar", instance.mc_version);
    if client_path.exists() {
        if let Some(vi) = &version_info {
            let expected = vi.downloads.client.sha1.as_str();
            let expected_size = vi.downloads.client.size;
            let actual_size = std::fs::metadata(&client_path)
                .map(|m| m.len())
                .unwrap_or(0);
            if expected_size > 0 && actual_size != expected_size {
                minecraft.add_issue(&client_display, "size_mismatch", true);
            } else if expected.is_empty() {
                minecraft.unverified += 1;
            } else {
                match download::verify_sha1(&client_path, expected) {
                    Ok(true) => minecraft.verified += 1,
                    Ok(false) => minecraft.add_issue(&client_display, "corrupt", true),
                    Err(_) => minecraft.unverified += 1,
                }
            }
        } else {
            minecraft.unverified += 1;
        }
    } else if legacy_path.exists() {
        // Legacy `{mc}.jar` is migrated to `client.jar` at launch/repair.
        minecraft.unverified += 1;
    } else {
        minecraft.add_issue(&client_display, "missing", true);
    }
    let minecraft = minecraft.build();

    // ── libraries (vanilla + loader profile) ────────────────────
    let mut libraries = CategoryBuilder::new("libraries");
    if let Some(vi) = &version_info {
        // Verify checks the SAME file set the launch path would use: with an
        // explicit/selected Java its probed architecture, otherwise Unknown —
        // lenient (arch-neutral files only, no guessing).
        let target = crate::launch::best_effort_target_arch(config, instance, vi);
        for lib in &vi.libraries {
            if !versions::should_include_library_for(lib, target) {
                continue;
            }
            if let Some(downloads) = &lib.downloads {
                if let Some(artifact) = &downloads.artifact {
                    // Never stat/hash a path that remote metadata could have
                    // pointed outside the libraries directory.
                    if check_safe_remote_path(&artifact.path).is_err() {
                        libraries.add_issue(
                            format!("libraries/{}", artifact.path),
                            "unsafe",
                            false,
                        );
                    } else {
                        let p = libraries_dir.join(&artifact.path);
                        check_library_file(
                            &mut libraries,
                            &p,
                            &artifact.sha1,
                            artifact.size,
                            &format!("libraries/{}", artifact.path),
                            mode,
                        );
                    }
                }
                if let Some(classifier) = versions::native_classifier_for(lib, target) {
                    if let Some(classifiers) = &downloads.classifiers {
                        if let Some(native) = classifiers.get(classifier.as_str()) {
                            if let Some(path) = native.get("path").and_then(|v| v.as_str()) {
                                if check_safe_remote_path(path).is_err() {
                                    libraries.checked += 1;
                                    libraries.add_issue(
                                        format!("libraries/{}", path),
                                        "unsafe",
                                        false,
                                    );
                                    continue;
                                }
                                let sha1 =
                                    native.get("sha1").and_then(|v| v.as_str()).unwrap_or("");
                                let size = native.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                                let p = libraries_dir.join(path);
                                check_library_file(
                                    &mut libraries,
                                    &p,
                                    sha1,
                                    size,
                                    &format!("libraries/{}", path),
                                    mode,
                                );
                            }
                        }
                    }
                }
            } else if lib.url.is_some() {
                let rel = versions::maven_to_path(&lib.name);
                libraries.checked += 1;
                if check_safe_remote_path(&rel).is_err() {
                    libraries.add_issue(format!("libraries/{}", rel), "unsafe", false);
                    continue;
                }
                let p = libraries_dir.join(&rel);
                if !p.exists() {
                    libraries.add_issue(format!("libraries/{}", rel), "missing", true);
                } else {
                    libraries.unverified += 1;
                }
            }
        }
    }
    if let Some(profile) = &instance.loader_profile {
        for llib in &profile.libraries {
            if check_safe_remote_path(&llib.path).is_err() {
                libraries.checked += 1;
                libraries.add_issue(format!("libraries/{}", llib.path), "unsafe", false);
                continue;
            }
            let p = libraries_dir.join(&llib.path);
            let display = format!("libraries/{}", llib.path);
            if instance.loader != LoaderType::Vanilla {
                let expected = match llib.checksum() {
                    Ok(expected) => expected,
                    Err(_) => {
                        libraries.checked += 1;
                        libraries.add_issue(display, "corrupt", true);
                        continue;
                    }
                };
                check_library_file_typed(
                    &mut libraries,
                    &p,
                    expected.as_ref(),
                    llib.size.unwrap_or(0),
                    &display,
                    mode,
                );
            } else {
                let sha1 = llib.sha1.as_deref().unwrap_or("");
                check_library_file(
                    &mut libraries,
                    &p,
                    sha1,
                    llib.size.unwrap_or(0),
                    &display,
                    mode,
                );
            }
        }
    }
    let libraries = libraries.build();

    // ── assets ──────────────────────────────────────────────────
    // Quick: existence + index-declared size. Deep: the index JSON and every
    // object are hashed against the SHA-1 Mojang publishes.
    let mut assets = CategoryBuilder::new("assets");
    if let Some(vi) = &version_info {
        // The asset-index id is joined as a file name; never follow a
        // remote-supplied path out of `assets/indexes/`.
        if crate::import::check_safe_file_name(&vi.assets).is_err() {
            assets.checked = 1;
            assets.add_issue(format!("assets/indexes/{}", vi.assets), "unsafe", false);
        } else {
            let index_path = assets_dir
                .join("indexes")
                .join(format!("{}.json", vi.assets));
            if !index_path.exists() {
                assets.checked = 1;
                assets.add_issue(
                    format!("assets/indexes/{}.json", vi.assets),
                    "missing",
                    true,
                );
            } else {
                let index_ok = match crate::integrity::HashSpec::from_sha1(&vi.asset_index.sha1) {
                    Ok(None) => {
                        // Historical metadata without a publisher checksum:
                        // reported honestly as unverified, never as verified.
                        assets.unverified += 1;
                        true
                    }
                    Ok(Some(hash)) => match hash.verify_file(&index_path) {
                        Ok(true) => {
                            assets.verified += 1;
                            true
                        }
                        Ok(false) => {
                            assets.checked = 1;
                            assets.add_issue(
                                format!("assets/indexes/{}.json", vi.assets),
                                "corrupt",
                                true,
                            );
                            false
                        }
                        Err(error) => {
                            assets.unverified += 1;
                            assets.add_issue_with_detail(
                                format!("assets/indexes/{}.json", vi.assets),
                                "unreadable",
                                false,
                                Some(error.to_string()),
                            );
                            false
                        }
                    },
                    Err(error) => {
                        // A non-empty malformed checksum is not the same as a
                        // missing one: it must never degrade into structural-
                        // only acceptance.
                        assets.checked = 1;
                        assets.add_issue_with_detail(
                            format!("assets/indexes/{}.json", vi.assets),
                            "invalid",
                            false,
                            Some(format!("malformed publisher asset-index checksum: {error}")),
                        );
                        false
                    }
                };
                if index_ok {
                    match versions::load_validated_asset_index(&index_path) {
                        Ok(index) => {
                            let objects_dir = assets_dir.join("objects");
                            for obj in index.objects.values() {
                                assets.checked += 1;
                                if !download::is_valid_asset_hash(&obj.hash) {
                                    assets.add_issue(
                                        format!("assets/objects/{}", obj.hash),
                                        "unsafe",
                                        false,
                                    );
                                    continue;
                                }
                                let p = objects_dir.join(&obj.hash[..2]).join(&obj.hash);
                                let display =
                                    format!("assets/objects/{}/{}", &obj.hash[..2], obj.hash);
                                let metadata = match std::fs::metadata(&p) {
                                    Ok(m) => m,
                                    Err(_) => {
                                        if assets.issue_count < MAX_ISSUES_LISTED as u32 {
                                            assets.add_issue(&display, "missing", true);
                                        } else {
                                            assets.issue_count += 1;
                                        }
                                        continue;
                                    }
                                };
                                if metadata.len() != obj.size {
                                    if assets.issue_count < MAX_ISSUES_LISTED as u32 {
                                        assets.add_issue(&display, "size_mismatch", true);
                                    } else {
                                        assets.issue_count += 1;
                                    }
                                    continue;
                                }
                                if mode == VerifyMode::Quick {
                                    assets.unverified += 1;
                                    continue;
                                }
                                match content_hash_matches(&p, &obj.hash) {
                                    Some(true) => assets.verified += 1,
                                    Some(false) => {
                                        if assets.issue_count < MAX_ISSUES_LISTED as u32 {
                                            assets.add_issue(&display, "corrupt", true);
                                        } else {
                                            assets.issue_count += 1;
                                        }
                                    }
                                    None => assets.unverified += 1,
                                }
                            }
                        }
                        Err(_) => {
                            assets.checked = 1;
                            assets.add_issue(
                                format!("assets/indexes/{}.json", vi.assets),
                                "corrupt",
                                true,
                            );
                        }
                    }
                }
            }
        }
    }
    let assets = assets.build();

    // ── loader profile + processor output ───────────────────────
    let mut loader = CategoryBuilder::new("loader");
    if !matches!(instance.loader, LoaderType::Vanilla) {
        loader.checked = 1;
        if instance.loader_profile.is_none() {
            loader.add_issue(
                format!("{}/profile", loader_type_str(&instance.loader)),
                "missing",
                instance.loader_version.is_some(),
            );
        }
        // NeoForge's launch-critical client JAR is generated by the installer
        // processors and is not part of the version's library list, so the
        // libraries category can never notice it disappearing. Its absence
        // used to be invisible here and made "Verify & Repair" a no-op for
        // the failure that actually blocks launching.
        if instance.loader == LoaderType::NeoForge {
            if let Some(loader_version) = instance.loader_version.as_deref() {
                let cached = modloaders::neoforge::installer_cache(
                    &instance.mc_version,
                    loader_version,
                    &libraries_dir,
                )
                .and_then(|cache| {
                    modloaders::neoforge::read_install_profile_from_installer(&cache.installer)
                });
                let expected = modloaders::neoforge::expected_client_jar_paths(
                    &libraries_dir,
                    &instance.mc_version,
                    loader_version,
                    cached.as_ref(),
                );
                if modloaders::neoforge::find_client_jar(&expected).is_none() {
                    let display = expected
                        .first()
                        .map(|p| {
                            p.strip_prefix(&libraries_dir)
                                .unwrap_or(p)
                                .display()
                                .to_string()
                        })
                        .unwrap_or_else(|| "client.jar".to_string());
                    loader.add_issue(display, "missing", true);
                }
            }
        }

        // Processor state is part of loader health. This is deliberately a
        // read-only, non-blocking inspection: if another operation currently
        // owns the cache lock, Verify reports Busy instead of guessing.
        if let Some(loader_version) = instance.loader_version.as_deref() {
            let inspection = match instance.loader {
                LoaderType::Forge => modloaders::forge::inspect_generation(
                    &instance.mc_version,
                    loader_version,
                    &libraries_dir,
                    &versions_dir,
                ),
                LoaderType::NeoForge => modloaders::neoforge::inspect_generation(
                    &instance.mc_version,
                    loader_version,
                    &libraries_dir,
                    &versions_dir,
                ),
                LoaderType::Fabric | LoaderType::Vanilla => {
                    modloaders::processor_cache::GenerationInspection::new(
                        modloaders::processor_cache::GenerationState::Healthy,
                    )
                }
            };
            for issue in &inspection.issues {
                loader.add_issue_with_detail(
                    issue.path.clone(),
                    &issue.kind,
                    issue.repairable,
                    issue.detail.clone(),
                );
            }
            match inspection.state {
                modloaders::processor_cache::GenerationState::Healthy => {}
                modloaders::processor_cache::GenerationState::Busy => {
                    if !loader
                        .issues
                        .iter()
                        .any(|issue| issue.kind == "verification_incomplete")
                    {
                        loader.add_issue_with_detail(
                            format!("{}/generation", loader_type_str(&instance.loader)),
                            "verification_incomplete",
                            false,
                            Some(
                                "another install, repair or launch is publishing this loader version; retry Verify"
                                    .to_string(),
                            ),
                        );
                    }
                }
                modloaders::processor_cache::GenerationState::RecoveryRequired => {
                    if !loader
                        .issues
                        .iter()
                        .any(|issue| issue.kind == "recovery_required")
                    {
                        loader.add_issue_with_detail(
                            format!("{}/generation", loader_type_str(&instance.loader)),
                            "recovery_required",
                            false,
                            Some(
                                "the processor transaction requires manual recovery; launch is blocked"
                                    .to_string(),
                            ),
                        );
                    }
                }
                modloaders::processor_cache::GenerationState::NeedsMigration => {
                    if !loader
                        .issues
                        .iter()
                        .any(|issue| issue.kind == "missing_installer_metadata")
                    {
                        loader.add_issue_with_detail(
                            format!("{}/generation", loader_type_str(&instance.loader)),
                            "migration_required",
                            true,
                            Some(
                                "verified installer provenance is missing; online preparation is required"
                                    .to_string(),
                            ),
                        );
                    }
                }
                modloaders::processor_cache::GenerationState::NeedsRepair => {
                    if !loader.issues.iter().any(|issue| {
                        issue.kind.contains("generation")
                            || issue.kind.contains("generated")
                            || issue.kind.contains("embedded")
                    }) {
                        loader.add_issue_with_detail(
                            format!("{}/generation", loader_type_str(&instance.loader)),
                            "generation_needs_repair",
                            true,
                            Some("processor generation requires regeneration".to_string()),
                        );
                    }
                }
                modloaders::processor_cache::GenerationState::Incomplete => {
                    if !loader
                        .issues
                        .iter()
                        .any(|issue| issue.kind == "verification_incomplete")
                    {
                        loader.add_issue_with_detail(
                            format!("{}/generation", loader_type_str(&instance.loader)),
                            "verification_incomplete",
                            false,
                            Some("processor generation could not be fully verified".to_string()),
                        );
                    }
                }
            }
        }
    }
    let loader = loader.build();

    // ---- java ----
    let mut java = CategoryBuilder::new("java");
    if let Some(vi) = &version_info {
        let required = vi.required_java_major();
        java.checked = 1;
        let mut resolved: Option<u32> = None;
        let mut explicit_invalid = false;

        for explicit in [instance.java_path.as_ref(), config.java_path.as_ref()]
            .into_iter()
            .flatten()
        {
            if !explicit.exists() {
                explicit_invalid = true;
                continue;
            }
            match crate::jvm::detect_java_major(explicit) {
                Some(major) if major == required => {
                    resolved = Some(major);
                    explicit_invalid = false;
                    break;
                }
                Some(_) => {
                    // Valid binary but wrong major - launch would use it and
                    // fail; report so the user can fix the instance setting.
                    explicit_invalid = true;
                }
                None => explicit_invalid = true,
            }
        }

        if resolved.is_none() && !explicit_invalid {
            let installations = crate::launch::find_all_java_installations(&config.data_dir);
            if installations.iter().any(|j| j.major_version == required) {
                resolved = Some(required);
            }
        }

        if explicit_invalid {
            let path = instance
                .java_path
                .as_ref()
                .or(config.java_path.as_ref())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            java.add_issue(path, "invalid", false);
        } else if resolved.is_none() {
            java.add_issue(format!("Java {}", required), "missing", true);
        }
    }
    let java = java.build();

    // ── content (read-only) ─────────────────────────────────────
    let mut categories = vec![metadata, minecraft, libraries, assets, loader, java];
    let mut content_issues_count = 0;
    if scope == VerifyScope::All {
        let scan = scan_content(
            &instances_dir,
            instance,
            &["mods", "resourcepacks", "shaderpacks"],
            mode,
        );
        let mut content_issues = scan.issues;
        content_issues.extend(scan_fabric_loader_requirements(&instances_dir, instance));
        content_issues_count = content_issues.len() as u32;
        categories.push(VerifyCategory {
            id: "content".to_string(),
            checked: scan.checked,
            issue_count: content_issues_count,
            issues: content_issues,
            verified: scan.verified,
            unverified: scan.unverified,
            fingerprint_only: true,
        });
    }
    let repairable_count = categories
        .iter()
        .filter(|c| c.id != "content")
        .map(|c| c.issue_count)
        .sum();
    let healthy = categories.iter().all(|c| c.issue_count == 0);

    VerifyReport {
        categories,
        repairable_count,
        content_issues: content_issues_count,
        healthy,
        mode: mode.as_str().to_string(),
    }
}

/// Whether a NeoForge instance's installer-generated client JAR is missing.
/// The install profile in `instance.json` only proves the libraries were
/// fetched; without this JAR NeoForge cannot boot, so repair must re-run the
/// loader installer even when `loader_profile` is present.
fn neoforge_client_jar_missing(instance: &Instance, libraries_dir: &Path) -> bool {
    if instance.loader != LoaderType::NeoForge {
        return false;
    }
    let Some(loader_version) = instance.loader_version.as_deref() else {
        return false;
    };
    let cached =
        modloaders::neoforge::installer_cache(&instance.mc_version, loader_version, libraries_dir)
            .and_then(|cache| {
                modloaders::neoforge::read_install_profile_from_installer(&cache.installer)
            });
    let expected = modloaders::neoforge::expected_client_jar_paths(
        libraries_dir,
        &instance.mc_version,
        loader_version,
        cached.as_ref(),
    );
    modloaders::neoforge::find_client_jar(&expected).is_none()
}

/// Find an unsafe path in the included vanilla libraries (artifact or native
/// classifier). Repair must fail loudly: silently skipping it would report a
/// successful repair while required files remain unverifiable.
fn unsafe_version_library_path(
    version_info: &VersionInfo,
    target: crate::versions::TargetArch,
) -> Option<String> {
    for lib in &version_info.libraries {
        if !versions::should_include_library_for(lib, target) {
            continue;
        }
        let Some(downloads) = &lib.downloads else {
            // Legacy Maven-coordinate fallback (no `downloads` block): the
            // coordinate becomes a path, so a crafted name must fail repair.
            if lib.url.is_some() {
                let rel = versions::maven_to_path(&lib.name);
                if check_safe_remote_path(&rel).is_err() {
                    return Some(rel);
                }
            }
            continue;
        };
        if let Some(artifact) = &downloads.artifact {
            if check_safe_remote_path(&artifact.path).is_err() {
                return Some(artifact.path.clone());
            }
        }
        if let Some(classifier) = versions::native_classifier_for(lib, target) {
            if let Some(native) = downloads
                .classifiers
                .as_ref()
                .and_then(|c| c.get(classifier.as_str()))
            {
                if let Some(path) = native.get("path").and_then(|v| v.as_str()) {
                    if check_safe_remote_path(path).is_err() {
                        return Some(path.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Collect client JAR + vanilla libraries that are missing or fail SHA1
/// verification, as `(url, path, sha1, size)` tuples for `download_file`.
fn collect_repair_targets(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    versions_dir: &Path,
    target: crate::versions::TargetArch,
) -> Vec<(String, PathBuf, String, u64)> {
    let mut targets = Vec::new();

    // Client JAR (legacy `{mc}.jar` counts as present — renamed below).
    let client_path = versions_dir.join(&version_info.id).join("client.jar");
    let legacy_path = versions_dir
        .join(&version_info.id)
        .join(format!("{}.jar", version_info.id));
    let expected_sha1 = version_info.downloads.client.sha1.as_str();
    let client_ok = if client_path.exists() {
        expected_sha1.is_empty()
            || download::verify_sha1(&client_path, expected_sha1).ok() == Some(true)
    } else {
        legacy_path.exists()
    };
    if !client_ok {
        targets.push((
            version_info.downloads.client.url.clone(),
            client_path,
            expected_sha1.to_string(),
            version_info.downloads.client.size,
        ));
    }

    // Vanilla libraries.
    for lib in &version_info.libraries {
        if !versions::should_include_library_for(lib, target) {
            continue;
        }
        if let Some(downloads) = &lib.downloads {
            if let Some(artifact) = &downloads.artifact {
                if check_safe_remote_path(&artifact.path).is_err() {
                    continue;
                }
                let p = libraries_dir.join(&artifact.path);
                let ok = p.exists()
                    && (artifact.sha1.is_empty()
                        || download::verify_sha1(&p, &artifact.sha1).ok() == Some(true));
                if !ok {
                    targets.push((
                        artifact.url.clone(),
                        p,
                        artifact.sha1.clone(),
                        artifact.size,
                    ));
                }
            }
            if let Some(classifier) = versions::native_classifier_for(lib, target) {
                if let Some(classifiers) = &downloads.classifiers {
                    if let Some(native) = classifiers.get(classifier.as_str()) {
                        if let (Some(url), Some(path), Some(sha1), Some(size)) = (
                            native.get("url").and_then(|v| v.as_str()),
                            native.get("path").and_then(|v| v.as_str()),
                            native.get("sha1").and_then(|v| v.as_str()),
                            native.get("size").and_then(|v| v.as_u64()),
                        ) {
                            if check_safe_remote_path(path).is_err() {
                                continue;
                            }
                            let p = libraries_dir.join(path);
                            let ok = p.exists()
                                && (sha1.is_empty()
                                    || download::verify_sha1(&p, sha1).ok() == Some(true));
                            if !ok {
                                targets.push((url.to_string(), p, sha1.to_string(), size));
                            }
                        }
                    }
                }
            }
        } else if let Some(url_base) = &lib.url {
            let rel = versions::maven_to_path(&lib.name);
            if check_safe_remote_path(&rel).is_err() {
                continue;
            }
            let p = libraries_dir.join(&rel);
            if !p.exists() {
                targets.push((format!("{}{}", url_base, rel), p, String::new(), 0));
            }
        }
    }

    targets
}

/// Repair performs several long phases (manifest fetch, many downloads,
/// asset hashing). A game started outside the launcher cannot be reserved
/// through `LaunchRegistry`, so the process table is consulted again before
/// each phase that can replace a file the game may read.
fn ensure_instance_idle(config: &AppConfig, instance: &Instance) -> Result<()> {
    if crate::external_minecraft::instance_is_running(config, instance) {
        return Err(LauncherError::Instance(
            "Instance is running; close the game before repairing its files".to_string(),
        ));
    }
    Ok(())
}

/// Load an existing index only when its publisher checksum matches and its
/// structure is usable. `None` means Repair must fetch the publisher bytes.
fn load_trusted_asset_index(path: &Path, expected_sha1: &str) -> Option<versions::AssetIndexData> {
    if !path.exists() {
        return None;
    }
    let trusted = match crate::integrity::HashSpec::from_sha1(expected_sha1) {
        Ok(None) => true,
        Ok(Some(hash)) => hash.verify_file(path).ok() == Some(true),
        Err(_) => false,
    };
    if !trusted {
        return None;
    }
    versions::load_validated_asset_index(path).ok()
}

/// Restore the publisher Asset Index when the local file is missing, its
/// publisher checksum does not match, or its structure is unusable.
///
/// This is the complete Asset Index portion of Repair, extracted so it can be
/// exercised with a controlled HTTP origin. It never falls back to structural
/// trust for a checksum-mismatched or structurally invalid document.
async fn restore_asset_index_for_repair<E>(
    config: &AppConfig,
    instance: &Instance,
    vi: &VersionInfo,
    assets_dir: &Path,
    index_path: &Path,
    summary: &mut RepairSummary,
    emit: &E,
) -> Result<Option<versions::AssetIndexData>>
where
    E: Fn(&str, f64, &str) + Sync,
{
    ensure_instance_idle(config, instance)?;
    versions::prepare_asset_index_path(assets_dir, index_path)
        .map_err(|e| LauncherError::Download(format!("Refusing unsafe asset index path: {e}")))?;
    let mut asset_index = load_trusted_asset_index(index_path, &vi.asset_index.sha1);
    if asset_index.is_none() {
        emit("assets", 50.0, "Fetching asset index...");
        if !crate::is_allowed_download_host(&vi.asset_index.url) {
            return Err(LauncherError::Download(
                "Access denied: asset index host not allowed".to_string(),
            ));
        }
        let index_bytes = versions::fetch_asset_index_bytes(
            &vi.asset_index.url,
            &vi.asset_index.sha1,
            vi.asset_index.size,
        )
        .await?;
        ensure_instance_idle(config, instance)?;
        let parsed_index = versions::parse_asset_index_bytes(&index_bytes)?;
        validate_asset_index(&parsed_index)?;
        let index = versions::store_asset_index_bytes(
            index_path,
            &index_bytes,
            &vi.asset_index.sha1,
            vi.asset_index.size,
        )?;
        summary.repaired += 1;
        asset_index = Some(index);
    }
    Ok(asset_index)
}

/// Re-download broken launcher-managed files and restore missing metadata.
///
/// Emits `repair_progress` events: `{ stage, percent, message }`.
/// User content (mods, resource packs, shader packs) is never modified.
pub async fn repair_instance(
    app: &AppHandle,
    config: &AppConfig,
    instance: &Instance,
) -> Result<RepairSummary> {
    let mut summary = RepairSummary::default();

    // Rewriting client/libraries/assets under a live JVM is not safe and the
    // running process may be reading the very files we would replace.
    ensure_instance_idle(config, instance)?;

    // `mc_version` becomes a directory under `versions/`; a tampered
    // instance.json must not make repair read or write outside it.
    if crate::import::check_safe_file_name(&instance.mc_version).is_err() {
        return Err(LauncherError::Instance(format!(
            "Unsafe Minecraft version in instance settings: {:?}",
            instance.mc_version
        )));
    }

    let emit = |stage: &str, percent: f64, message: &str| {
        let _ = app.emit(
            "repair_progress",
            RepairProgress {
                stage: stage.to_string(),
                percent,
                message: message.to_string(),
            },
        );
    };

    let versions_dir = config.versions_dir();
    let libraries_dir = config.libraries_dir();
    let assets_dir = config.assets_dir();
    let instances_dir = config.instances_dir();

    // ── 1. metadata ─────────────────────────────────────────────
    emit("metadata", 2.0, "Checking version metadata...");
    let mut version_info = load_local_version_info(&versions_dir, &instance.mc_version);
    if version_info.is_none() {
        emit("metadata", 4.0, "Fetching version metadata...");
        let manifest = versions::fetch_version_manifest().await?;
        let url = manifest
            .versions
            .iter()
            .find(|v| v.id == instance.mc_version)
            .map(|v| v.url.clone())
            .ok_or_else(|| {
                LauncherError::Version(format!(
                    "Version {} not found in Mojang manifest",
                    instance.mc_version
                ))
            })?;
        let info = versions::fetch_version_info(&url).await?;
        ensure_instance_idle(config, instance)?;
        let version_dir = versions_dir.join(&instance.mc_version);
        std::fs::create_dir_all(&version_dir)?;
        let json_path = version_dir.join(format!("{}.json", instance.mc_version));
        instances::write_file_atomic(&json_path, serde_json::to_string_pretty(&info)?.as_bytes())?;
        summary.repaired += 1;
        version_info = Some(info);
    }
    let vi = version_info.ok_or_else(|| {
        LauncherError::Version("Version metadata unavailable after fetch".to_string())
    })?;

    // Repair must inspect the same architecture the game would run: explicit
    // or selected Java wins with its probed arch, otherwise Unknown (lenient).
    let repair_target = crate::launch::best_effort_target_arch(config, instance, &vi);

    // The asset-index id becomes a file name under assets/indexes; a tampered
    // local version JSON must not make repair write outside that directory.
    if crate::import::check_safe_file_name(&vi.assets).is_err() {
        return Err(LauncherError::Version(format!(
            "Unsafe asset index name in version metadata: {}",
            vi.assets
        )));
    }
    if let Some(path) = unsafe_version_library_path(&vi, repair_target) {
        return Err(LauncherError::Version(format!(
            "Unsafe library path in version metadata: {}",
            path
        )));
    }

    // Legacy `{mc}.jar` → `client.jar` migration (same as install check).
    let client_path = versions_dir.join(&instance.mc_version).join("client.jar");
    let legacy_path = versions_dir
        .join(&instance.mc_version)
        .join(format!("{}.jar", instance.mc_version));
    if !client_path.exists() && legacy_path.exists() {
        std::fs::rename(&legacy_path, &client_path).ok();
    }

    // ── 2. client JAR + libraries ───────────────────────────────
    emit("files", 8.0, "Checking game files...");
    let mut targets = if crate::import::check_safe_file_name(&vi.id).is_ok() {
        collect_repair_targets(&vi, &libraries_dir, &versions_dir, repair_target)
    } else {
        summary.failed += 1;
        summary
            .errors
            .push(format!("Unsafe version id in metadata: {}", vi.id));
        Vec::new()
    };
    let mut typed_libraries: Vec<crate::modloaders::LoaderLibrary> = Vec::new();
    if let Some(profile) = &instance.loader_profile {
        for llib in &profile.libraries {
            if check_safe_remote_path(&llib.path).is_err() {
                summary.failed += 1;
                summary
                    .errors
                    .push(format!("Unsafe loader library path: {}", llib.path));
                continue;
            }
            let p = libraries_dir.join(&llib.path);
            if instance.loader != LoaderType::Vanilla {
                // Typed verification also repairs old profiles whose persisted
                // checksum is missing: `ensure_library` resolves the official
                // same-origin Maven checksum first.
                typed_libraries.push(llib.clone());
                continue;
            }
            let sha1 = llib.sha1.clone().unwrap_or_default();
            let ok = if !p.exists() {
                false
            } else if sha1.is_empty() {
                // No checksum: a readable JAR is the best proof available.
                // A truncated/non-ZIP file must be re-downloaded.
                matches!(content_archive_readable(&p), ArchiveStreamCheck::Valid)
            } else {
                download::verify_sha1(&p, &sha1).ok() == Some(true)
            };
            if !ok {
                if llib.url.is_empty() {
                    summary.failed += 1;
                    summary
                        .errors
                        .push(format!("No download URL for {}", llib.path));
                } else {
                    targets.push((
                        format!("{}{}", llib.url, llib.path),
                        p,
                        sha1,
                        llib.size.unwrap_or(0),
                    ));
                }
            }
        }
    }

    let total_files = targets.len();
    for (i, (url, path, sha1, _size)) in targets.into_iter().enumerate() {
        if i % 32 == 0 {
            ensure_instance_idle(config, instance)?;
        }
        let pct = 8.0 + (i as f64 / total_files.max(1) as f64) * 37.0;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        emit(
            "files",
            pct,
            &format!("Downloading {}/{}: {}", i + 1, total_files, name),
        );
        let base = if path.starts_with(&libraries_dir) {
            Some(&libraries_dir)
        } else if path.starts_with(&versions_dir) {
            Some(&versions_dir)
        } else {
            None
        };
        if let Some(base) = base {
            if let Err(e) = crate::import::ensure_no_reparse_points(base, &path) {
                summary.failed += 1;
                summary
                    .errors
                    .push(format!("{}: refused linked path ({e})", name));
                continue;
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        match download::download_file(&url, &path, &sha1).await {
            Ok(()) => summary.repaired += 1,
            Err(e) => {
                summary.failed += 1;
                summary.errors.push(format!("{}: {}", name, e));
                tracing::warn!(target: "launcher", "Repair download failed for {}: {}", path.display(), e);
            }
        }
    }

    // ---- 3. assets ----
    emit("assets", 48.0, "Checking assets...");
    let index_path = assets_dir
        .join("indexes")
        .join(format!("{}.json", vi.assets));
    let asset_index = restore_asset_index_for_repair(
        config,
        instance,
        &vi,
        &assets_dir,
        &index_path,
        &mut summary,
        &emit,
    )
    .await?;
    if let Some(index) = &asset_index {
        let objects_dir = assets_dir.join("objects");
        if let Err(e) = crate::import::ensure_no_reparse_points(&assets_dir, &objects_dir) {
            return Err(LauncherError::Download(format!(
                "Refusing unsafe assets directory: {e}"
            )));
        }
        // Objects with a wrong size or hash are not deleted: they are passed
        // to the repair downloader, which re-verifies them and replaces the
        // file with an atomically renamed, validated copy. Until that copy
        // exists the old object stays readable, so an external game can never
        // observe a missing asset created by this repair.
        let mut corrupt_assets = std::collections::HashSet::new();
        let mut invalid_asset_hashes = 0usize;
        let mut checked_prefixes = std::collections::HashSet::new();
        for (object_index, obj) in index.objects.values().enumerate() {
            if object_index % 256 == 0 {
                ensure_instance_idle(config, instance)?;
            }
            if !download::is_valid_asset_hash(&obj.hash) {
                invalid_asset_hashes += 1;
                continue;
            }
            let prefix_dir = objects_dir.join(&obj.hash[..2]);
            if checked_prefixes.insert(obj.hash[..2].to_string()) {
                if let Err(e) = crate::import::ensure_no_reparse_points(&objects_dir, &prefix_dir) {
                    return Err(LauncherError::Download(format!(
                        "Refusing unsafe asset path: {e}"
                    )));
                }
            }
            let p = prefix_dir.join(&obj.hash);
            if matches!(
                asset_object_state(&p, &obj.hash, obj.size),
                AssetObjectState::Corrupt | AssetObjectState::Unreadable
            ) {
                corrupt_assets.insert(p);
            }
        }
        if invalid_asset_hashes > 0 {
            summary.failed += 1;
            summary.errors.push(format!(
                "Asset index contains {} invalid hash(es); they were skipped",
                invalid_asset_hashes
            ));
        }
        emit("assets", 55.0, "Downloading assets...");
        let missing_before = index
            .objects
            .values()
            .filter(|o| {
                if !download::is_valid_asset_hash(&o.hash) {
                    return false;
                }
                let p = objects_dir.join(&o.hash[..2]).join(&o.hash);
                corrupt_assets.contains(&p) || !p.exists()
            })
            .count();
        match download::download_assets_repair(
            index,
            &assets_dir,
            &corrupt_assets,
            |completed, total, _, _, _| {
                let frac = if total > 0 {
                    completed as f64 / total as f64
                } else {
                    0.0
                };
                emit(
                    "assets",
                    55.0 + frac * 30.0,
                    &format!("Downloading assets ({}/{})", completed, total),
                );
            },
        )
        .await
        {
            Ok(()) => summary.repaired += missing_before as u32,
            Err(e) => {
                summary.failed += 1;
                summary.errors.push(format!("Assets: {}", e));
            }
        }
        // Virtual/legacy mirrors remove and recreate flat copies; a game that
        // started during the bulk download must not observe that step.
        ensure_instance_idle(config, instance)?;
        let _ = download::ensure_virtual_assets(&vi.assets, index, &assets_dir);
    }
    // ---- 4. Java runtime ----
    let required = vi.required_java_major();
    let java_ok = {
        let mut ok = false;
        for explicit in [instance.java_path.as_ref(), config.java_path.as_ref()]
            .into_iter()
            .flatten()
        {
            if crate::jvm::detect_java_major(explicit) == Some(required) {
                ok = true;
                break;
            }
        }
        if !ok {
            let installations = crate::launch::find_all_java_installations(&config.data_dir);
            ok = installations.iter().any(|j| j.major_version == required);
        }
        ok
    };
    if !java_ok {
        ensure_instance_idle(config, instance)?;
        emit("java", 88.0, &format!("Downloading Java {}...", required));
        match crate::java_download::download_java_runtime(required, &config.data_dir, app).await {
            Ok(_) => summary.repaired += 1,
            Err(e) => {
                summary.failed += 1;
                summary.errors.push(format!("Java {}: {}", required, e));
                tracing::warn!(target: "launcher", "Java repair failed: {}", e);
            }
        }
    }

    // ---- loader generation ----
    if !matches!(instance.loader, LoaderType::Vanilla) {
        match instance.loader_version.as_deref() {
            None => {
                summary.failed += 1;
                summary
                    .errors
                    .push("No loader version recorded for this instance".to_string());
            }
            Some(loader_version) => {
                ensure_instance_idle(config, instance)?;
                let needs_install = instance.loader_profile.is_none()
                    || neoforge_client_jar_missing(instance, &libraries_dir);
                if needs_install {
                    emit("loader", 92.0, "Installing mod loader...");
                    match modloaders::install_loader(
                        loader_type_str(&instance.loader),
                        &instance.mc_version,
                        loader_version,
                        &libraries_dir,
                        &versions_dir,
                        Some(app),
                    )
                    .await
                    {
                        Ok(profile) => {
                            let mut inst = instance.clone();
                            inst.loader_profile = Some(profile);
                            instances::save_instance(&instances_dir, &inst, None)?;
                            summary.repaired += 1;
                        }
                        Err(e) => {
                            summary.failed += 1;
                            summary.errors.push(format!("Loader install: {}", e));
                            tracing::warn!(target: "launcher", "Loader repair failed: {}", e);
                        }
                    }
                } else {
                    // The profile already exists, but that is not proof that
                    // the generated outputs or embedded libraries are usable.
                    // Inspect first, then reuse the transactional ensure path
                    // for every fixable state.
                    emit("loader", 94.0, "Verifying loader generation...");
                    let inspection = match instance.loader {
                        LoaderType::Forge => modloaders::forge::inspect_generation(
                            &instance.mc_version,
                            loader_version,
                            &libraries_dir,
                            &versions_dir,
                        ),
                        LoaderType::NeoForge => modloaders::neoforge::inspect_generation(
                            &instance.mc_version,
                            loader_version,
                            &libraries_dir,
                            &versions_dir,
                        ),
                        LoaderType::Fabric | LoaderType::Vanilla => {
                            modloaders::processor_cache::GenerationInspection::new(
                                modloaders::processor_cache::GenerationState::Healthy,
                            )
                        }
                    };
                    if inspection.state
                        == modloaders::processor_cache::GenerationState::RecoveryRequired
                    {
                        summary.failed += 1;
                        let detail = inspection
                            .issues
                            .iter()
                            .find_map(|issue| issue.detail.clone())
                            .unwrap_or_else(|| {
                                "the processor transaction requires manual recovery".to_string()
                            });
                        summary.errors.push(format!("Loader generation: {detail}"));
                    } else if inspection.state
                        != modloaders::processor_cache::GenerationState::Healthy
                    {
                        let result = match instance.loader {
                            LoaderType::Forge => {
                                modloaders::forge::ensure_processor_jars(
                                    &instance.mc_version,
                                    loader_version,
                                    &libraries_dir,
                                    &versions_dir,
                                    Some(app),
                                )
                                .await
                            }
                            LoaderType::NeoForge => {
                                modloaders::neoforge::ensure_processor_jars(
                                    &instance.mc_version,
                                    loader_version,
                                    &libraries_dir,
                                    &versions_dir,
                                    Some(app),
                                )
                                .await
                            }
                            LoaderType::Fabric | LoaderType::Vanilla => Ok(()),
                        };
                        match result {
                            Ok(()) => {
                                if inspection.state
                                    != modloaders::processor_cache::GenerationState::Busy
                                {
                                    summary.repaired += 1;
                                }
                            }
                            Err(e) => {
                                summary.failed += 1;
                                summary.errors.push(format!("Loader generation: {}", e));
                                tracing::warn!(
                                    target: "launcher",
                                    "Loader generation repair failed: {}",
                                    e
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // Loader libraries carry typed checksums (metadata or repository). Repair
    // them through the same helper the installer and launch self-heal use, so
    // a missing checksum or a corrupt existing JAR can never degrade into an
    // unverified download. Forge/NeoForge use the Maven resolver; Fabric keeps
    // its own resolver.
    let loader_label = match instance.loader {
        LoaderType::Fabric => "Fabric",
        LoaderType::Forge => "Forge",
        LoaderType::NeoForge => "NeoForge",
        LoaderType::Vanilla => "Vanilla",
    };
    for (i, lib) in typed_libraries.iter().enumerate() {
        ensure_instance_idle(config, instance)?;
        emit(
            "files",
            95.0 + (i as f64 / typed_libraries.len().max(1) as f64) * 3.0,
            &format!("Repairing {} library {}...", loader_label, lib.name),
        );
        let result = match instance.loader {
            LoaderType::Fabric => {
                crate::modloaders::fabric::ensure_library(lib, &libraries_dir).await
            }
            LoaderType::Forge => {
                let mut lib = lib.clone();
                crate::modloaders::artifact::ensure_library(
                    &mut lib,
                    &libraries_dir,
                    crate::modloaders::artifact::FORGE_HOSTS,
                    "Forge",
                )
                .await
                .map(|outcome| outcome.downloaded)
            }
            LoaderType::NeoForge => {
                let mut lib = lib.clone();
                crate::modloaders::artifact::ensure_library(
                    &mut lib,
                    &libraries_dir,
                    crate::modloaders::artifact::NEOFORGE_HOSTS,
                    "NeoForge",
                )
                .await
                .map(|outcome| outcome.downloaded)
            }
            LoaderType::Vanilla => Ok(false),
        };
        match result {
            Ok(true) => summary.repaired += 1,
            Ok(false) => {}
            Err(e) => {
                summary.failed += 1;
                summary
                    .errors
                    .push(format!("{} library {}: {}", loader_label, lib.name, e));
                tracing::warn!(
                    target: "launcher",
                    "{} repair failed for {}: {}",
                    loader_label,
                    lib.name,
                    e
                );
            }
        }
    }
    // ---- 6. content is report-only ----
    summary.content_skipped = scan_content(
        &instances_dir,
        instance,
        &["mods", "resourcepacks", "shaderpacks"],
        VerifyMode::Quick,
    )
    .issues
    .len() as u32;

    if summary.failed > 0 {
        emit(
            "done",
            100.0,
            &format!(
                "Repair finished with {} unresolved error(s)",
                summary.failed
            ),
        );
    } else {
        emit("done", 100.0, "Repair complete");
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::Instance;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "voidlauncher_verify_{}_{}",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_config(data_dir: &Path) -> AppConfig {
        AppConfig {
            data_dir: data_dir.to_path_buf(),
            ..Default::default()
        }
    }

    fn test_instance(mc_version: &str) -> Instance {
        Instance::new("Test", mc_version, LoaderType::Vanilla, None)
    }

    /// SHA1 of b"abc".
    const ABC_SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";

    fn write_version_json(
        config: &AppConfig,
        mc_version: &str,
        client_sha1: &str,
        client_size: u64,
        client_url: &str,
    ) {
        let version_dir = config.versions_dir().join(mc_version);
        std::fs::create_dir_all(&version_dir).unwrap();
        let json = serde_json::json!({
            "id": mc_version,
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "libraries": [],
            "downloads": {
                "client": {
                    "sha1": client_sha1,
                    "size": client_size,
                    "url": client_url
                }
            },
            "assetIndex": {
                "id": "5",
                "sha1": "",
                "size": 0,
                "totalSize": 0,
                "url": "https://piston-meta.mojang.com/fake-index.json"
            },
            "assets": "5",
            "javaVersion": { "component": "java-runtime-delta", "majorVersion": 17 }
        });
        std::fs::write(
            version_dir.join(format!("{}.json", mc_version)),
            serde_json::to_string_pretty(&json).unwrap(),
        )
        .unwrap();
    }

    fn set_asset_index_metadata(
        config: &AppConfig,
        mc_version: &str,
        sha1: &str,
        size: u64,
        url: &str,
    ) {
        let path = config
            .versions_dir()
            .join(mc_version)
            .join(format!("{mc_version}.json"));
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        json["assetIndex"]["sha1"] = serde_json::json!(sha1);
        json["assetIndex"]["size"] = serde_json::json!(size);
        json["assetIndex"]["url"] = serde_json::json!(url);
        std::fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();
    }

    fn write_file_with_sha1(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(bytes).unwrap();
    }

    fn cat<'a>(report: &'a VerifyReport, id: &str) -> &'a VerifyCategory {
        report.categories.iter().find(|c| c.id == id).unwrap()
    }

    #[test]
    fn missing_client_jar_is_detected_and_repairable() {
        let dir = temp_dir("missing_jar");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );

        let report = verify_instance(&config, &instance);

        let mc = cat(&report, "minecraft");
        assert_eq!(mc.issue_count, 1);
        assert_eq!(mc.issues[0].kind, "missing");
        assert!(mc.issues[0].repairable);
        assert!(report.repairable_count >= 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_client_jar_is_detected() {
        let dir = temp_dir("corrupt_jar");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let client = config.versions_dir().join("1.20.1").join("client.jar");
        // Same size, wrong bytes: this specifically proves size is not the
        // integrity check for the client JAR.
        write_file_with_sha1(&client, b"abd");

        let report = verify_instance(&config, &instance);

        let mc = cat(&report, "minecraft");
        assert_eq!(mc.issue_count, 1);
        assert_eq!(mc.issues[0].kind, "corrupt");
        assert!(mc.issues[0].repairable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_client_jar_passes() {
        let dir = temp_dir("valid_jar");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let client = config.versions_dir().join("1.20.1").join("client.jar");
        write_file_with_sha1(&client, b"abc");

        let report = verify_instance(&config, &instance);

        assert_eq!(cat(&report, "minecraft").issue_count, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_version_json_reports_metadata() {
        let dir = temp_dir("no_meta");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");

        let report = verify_instance(&config, &instance);

        let meta = cat(&report, "metadata");
        assert_eq!(meta.issue_count, 1);
        assert_eq!(meta.issues[0].kind, "missing");
        assert!(meta.issues[0].repairable);
        // Without metadata, libraries/assets/java have nothing to check.
        assert_eq!(cat(&report, "libraries").issue_count, 0);
        assert_eq!(cat(&report, "assets").issue_count, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_asset_index_is_repairable() {
        let dir = temp_dir("no_index");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );

        let report = verify_instance(&config, &instance);

        let assets = cat(&report, "assets");
        assert_eq!(assets.issue_count, 1);
        assert_eq!(assets.issues[0].kind, "missing");
        assert!(assets.issues[0].repairable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_asset_object_is_detected() {
        let dir = temp_dir("missing_obj");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );

        let indexes = config.assets_dir().join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        let index = serde_json::json!({
            "objects": {
                "minecraft/sounds/test.ogg": { "hash": "aa".repeat(20), "size": 42 }
            }
        });
        std::fs::write(
            indexes.join("5.json"),
            serde_json::to_string(&index).unwrap(),
        )
        .unwrap();

        let report = verify_instance(&config, &instance);

        let assets = cat(&report, "assets");
        assert_eq!(assets.checked, 1);
        assert_eq!(assets.issue_count, 1);
        assert_eq!(assets.issues[0].kind, "missing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_content_zip_is_reported_not_repairable() {
        let dir = temp_dir("bad_content");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let client = config.versions_dir().join("1.20.1").join("client.jar");
        write_file_with_sha1(&client, b"abc");
        let indexes = config.assets_dir().join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        std::fs::write(indexes.join("5.json"), r#"{"objects":{}}"#).unwrap();

        let mods = instance.mods_dir(&config.instances_dir());
        std::fs::create_dir_all(&mods).unwrap();
        write_file_with_sha1(&mods.join("broken.jar"), b"<html>404</html>");
        {
            let file = std::fs::File::create(mods.join("good.jar")).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(br#"{"id":"good"}"#).unwrap();
            zip.finish().unwrap();
        }
        write_file_with_sha1(&mods.join("disabled.jar.disabled"), b"not-a-zip");

        let report = verify_instance(&config, &instance);

        assert_eq!(report.content_issues, 1);
        let content = cat(&report, "content");
        assert_eq!(content.issue_count, 1);
        assert!(!content.issues[0].repairable);
        assert!(content.issues[0].path.contains("broken.jar"));
        // Content issues are never counted as repairable (java may or may
        // not be present on the host, so only assert the content side).
        let content_repairs: u32 = content.issues.iter().filter(|i| i.repairable).count() as u32;
        assert_eq!(content_repairs, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_scope_launcher_skips_user_content() {
        let dir = temp_dir("scope_launcher");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let mods = instance.mods_dir(&config.instances_dir());
        write_file_with_sha1(&mods.join("broken.jar"), b"<html>404</html>");

        let report = verify_instance_scoped(&config, &instance, VerifyScope::Launcher);

        assert!(report.categories.iter().all(|c| c.id != "content"));
        assert_eq!(report.content_issues, 0);
        // Launcher categories are still checked (metadata is missing here).
        assert!(report.categories.iter().any(|c| c.id == "metadata"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_scope_mods_reports_content_only() {
        let dir = temp_dir("scope_mods");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let mc = instance.minecraft_dir(&config.instances_dir());
        write_file_with_sha1(&mc.join("mods").join("broken.jar"), b"<html>404</html>");
        write_file_with_sha1(
            &mc.join("resourcepacks").join("broken.zip"),
            b"<html>404</html>",
        );

        let report = verify_instance_scoped(&config, &instance, VerifyScope::Mods);

        assert_eq!(
            report.categories.len(),
            1,
            "no launcher categories in a content scope"
        );
        let content = cat(&report, "content");
        assert_eq!(
            content.issue_count, 1,
            "resource packs stay outside the mods scope"
        );
        assert!(content.issues[0].path.starts_with("mods/"));
        assert_eq!(
            report.repairable_count, 0,
            "content-only scope has nothing to repair"
        );
        assert!(!report.healthy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_fabric_mod_jar(path: &Path, mod_json: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("fabric.mod.json", opts).unwrap();
        zw.write_all(mod_json.as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    fn fabric_instance(mc: &str, loader_version: &str) -> Instance {
        let mut instance = test_instance(mc);
        instance.loader = LoaderType::Fabric;
        instance.loader_version = Some(loader_version.to_string());
        instance
    }

    #[test]
    fn version_satisfies_simple_ranges() {
        assert_eq!(version_satisfies("0.19.3", ">=0.19.5"), Some(false));
        assert_eq!(version_satisfies("0.19.5", ">=0.19.5"), Some(true));
        assert_eq!(version_satisfies("0.20.0", ">=0.19.5"), Some(true));
        assert_eq!(version_satisfies("0.19.3", "<0.19.5"), Some(true));
        assert_eq!(version_satisfies("0.19.5", "<0.19.5"), Some(false));
        assert_eq!(version_satisfies("0.15.0", "0.15.0"), Some(true));
        assert_eq!(version_satisfies("0.16.0", "0.15.0"), Some(false));
        assert_eq!(version_satisfies("0.19.3", ">=0.15.0-"), Some(true));
        assert_eq!(version_satisfies("0.19.3", ">=0.15.0+build.1"), Some(true));
        // Unmodelled ranges never yield a verdict.
        assert_eq!(version_satisfies("0.19.3", "*"), None);
        assert_eq!(version_satisfies("0.19.3", "^0.15.0"), None);
        assert_eq!(version_satisfies("0.19.3", "~0.15"), None);
        assert_eq!(version_satisfies("0.19.3", "0.19.x"), None);
        assert_eq!(version_satisfies("0.19.3", ""), None);
    }

    #[test]
    fn oversized_fabric_mod_json_is_rejected() {
        let dir = temp_dir("loader_req_oversized");
        let jar = dir.join("huge.jar");
        let huge = format!(
            "{{\"id\":\"huge\",\"flat\":\"{}\"}}",
            "x".repeat(4 * 1024 * 1024 + 16)
        );
        write_fabric_mod_jar(&jar, &huge);
        assert!(
            fabric_loader_dep(&jar).is_none(),
            "oversized fabric.mod.json must not be read unbounded"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fabric_loader_requirement_is_flagged() {
        let dir = temp_dir("loader_req");
        let config = test_config(&dir);
        let instance = fabric_instance("1.21.11", "0.19.3");
        let mods = instance.mods_dir(&config.instances_dir());
        write_fabric_mod_jar(
            &mods.join("old-lang.jar"),
            r#"{"id":"old-lang","depends":{"fabricloader":">=0.19.5"}}"#,
        );
        write_fabric_mod_jar(
            &mods.join("fine.jar"),
            r#"{"id":"fine","depends":{"fabricloader":">=0.15.0","minecraft":"1.21.11"}}"#,
        );
        write_fabric_mod_jar(
            &mods.join("any-loader.jar"),
            r#"{"id":"any-loader","depends":{"fabricloader":"*"}}"#,
        );
        write_fabric_mod_jar(&mods.join("plain.jar"), r#"{"id":"plain"}"#);

        let report = verify_instance_scoped(&config, &instance, VerifyScope::Mods);

        let content = cat(&report, "content");
        assert_eq!(content.issue_count, 1);
        let issue = &content.issues[0];
        assert_eq!(issue.path, "mods/old-lang.jar");
        assert_eq!(issue.kind, "outdated_loader");
        assert_eq!(issue.detail.as_deref(), Some(">=0.19.5"));
        assert!(!issue.repairable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fabric_loader_requirement_skipped_without_fabric() {
        let dir = temp_dir("loader_req_forge");
        let config = test_config(&dir);
        let mut instance = test_instance("1.20.1");
        instance.loader = LoaderType::Forge;
        instance.loader_version = Some("47.2.0".to_string());
        let mods = instance.mods_dir(&config.instances_dir());
        write_fabric_mod_jar(
            &mods.join("old-lang.jar"),
            r#"{"id":"old-lang","depends":{"fabricloader":">=0.19.5"}}"#,
        );

        let report = verify_instance_scoped(&config, &instance, VerifyScope::Mods);

        assert_eq!(report.content_issues, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn neoforge_instance(mc: &str, loader_version: &str) -> Instance {
        let mut instance = test_instance(mc);
        instance.loader = LoaderType::NeoForge;
        instance.loader_version = Some(loader_version.to_string());
        instance.loader_profile = Some(modloaders::LoaderProfile {
            main_class: "cpw.mods.bootstraplauncher.BootstrapLauncher".to_string(),
            libraries: Vec::new(),
            jvm_args: Vec::new(),
            game_args: Vec::new(),
            legacy_args: false,
        });
        instance
    }

    /// Write a structurally valid JAR (see `forge::is_usable_jar`).
    fn write_valid_jar(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("META-INF/MANIFEST.MF", opts).unwrap();
        zw.write_all(b"Manifest-Version: 1.0\n").unwrap();
        zw.start_file("padding.bin", opts).unwrap();
        let padding: Vec<u8> = (0..8192u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        zw.write_all(&padding).unwrap();
        zw.finish().unwrap();
    }

    #[test]
    fn missing_neoforge_client_jar_is_reported_as_repairable() {
        let dir = temp_dir("neoforge_client_missing");
        let config = test_config(&dir);
        let instance = neoforge_instance("1.21.4", "21.4.157");

        let report = verify_instance(&config, &instance);

        let loader = cat(&report, "loader");
        let issue = loader
            .issues
            .iter()
            .find(|i| i.kind == "missing")
            .expect("missing NeoForge client JAR must be reported");
        assert!(issue.repairable, "the loader installer can regenerate it");
        assert!(
            issue.path.contains("neoforge") && issue.path.ends_with(".jar"),
            "issue must name the JAR: {}",
            issue.path
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn present_neoforge_client_jar_is_not_mistaken_for_generation_proof() {
        let dir = temp_dir("neoforge_client_present");
        let config = test_config(&dir);
        let instance = neoforge_instance("1.21.4", "21.4.157");
        write_valid_jar(
            &config
                .libraries_dir()
                .join("net/neoforged/neoforge/21.4.157/neoforge-21.4.157-client.jar"),
        );

        let report = verify_instance(&config, &instance);

        let loader = cat(&report, "loader");
        assert_eq!(loader.checked, 1);
        assert!(
            !loader
                .issues
                .iter()
                .any(|issue| issue.kind == "missing" && issue.path.ends_with(".jar")),
            "a present client JAR must not be reported missing: {:?}",
            loader.issues
        );
        assert!(
            loader
                .issues
                .iter()
                .any(|issue| issue.kind == "missing_generation_metadata"),
            "missing generation provenance must not be reported healthy: {:?}",
            loader.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repair_trigger_detects_a_missing_neoforge_client_jar() {
        let dir = temp_dir("neoforge_repair_trigger");
        let config = test_config(&dir);
        let libraries_dir = config.libraries_dir();
        let instance = neoforge_instance("1.21.4", "21.4.157");

        assert!(
            neoforge_client_jar_missing(&instance, &libraries_dir),
            "repair must reinstall the loader when the JAR is gone"
        );
        write_valid_jar(
            &libraries_dir.join("net/neoforged/neoforge/21.4.157/neoforge-21.4.157-client.jar"),
        );
        assert!(
            !neoforge_client_jar_missing(&instance, &libraries_dir),
            "present JAR must not trigger a reinstall"
        );

        let mut vanilla = instance.clone();
        vanilla.loader = LoaderType::Vanilla;
        assert!(!neoforge_client_jar_missing(&vanilla, &libraries_dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn modern_neoforge_client_jar_is_found_without_cached_installer() {
        let dir = temp_dir("neoforge_client_modern");
        let config = test_config(&dir);
        let loader_version = "26.3.0.99-verifytest";
        let instance = neoforge_instance("26.3", loader_version);
        write_valid_jar(
            &config.libraries_dir().join(format!(
                "net/neoforged/minecraft-client-patched/{loader_version}/minecraft-client-patched-{loader_version}.jar"
            )),
        );

        assert!(
            !neoforge_client_jar_missing(&instance, &config.libraries_dir()),
            "the 26.x client JAR layout must be recognized without a cached installer"
        );

        let report = verify_instance(&config, &instance);

        let loader = cat(&report, "loader");
        assert!(
            !loader
                .issues
                .iter()
                .any(|issue| issue.kind == "missing" && issue.path.ends_with(".jar")),
            "26.x layout must not be reported missing: {:?}",
            loader.issues
        );
        assert!(
            loader
                .issues
                .iter()
                .any(|issue| issue.kind == "missing_generation_metadata"),
            "generation health must remain unknown without cache provenance: {:?}",
            loader.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_modern_neoforge_client_jar_is_reported_as_repairable() {
        let dir = temp_dir("neoforge_client_modern_missing");
        let config = test_config(&dir);
        let loader_version = "26.3.0.99-verifytest-missing";
        let instance = neoforge_instance("26.3", loader_version);

        let report = verify_instance(&config, &instance);

        let loader = cat(&report, "loader");
        let issue = loader
            .issues
            .iter()
            .find(|i| i.kind == "missing")
            .expect("missing modern NeoForge JAR must be reported");
        assert!(
            issue.repairable,
            "the loader installer regenerates minecraft-client-patched"
        );
        assert!(
            issue.path.contains("minecraft-client-patched") && issue.path.ends_with(".jar"),
            "issue must name the modern JAR: {}",
            issue.path
        );
        assert!(
            neoforge_client_jar_missing(&instance, &config.libraries_dir()),
            "repair must trigger the installer for the modern layout"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_scope_parse_accepts_names_and_rejects_unknown() {
        assert_eq!(VerifyScope::parse("all").unwrap(), VerifyScope::All);
        assert_eq!(
            VerifyScope::parse("Launcher").unwrap(),
            VerifyScope::Launcher
        );
        assert_eq!(
            VerifyScope::parse("resourcepacks").unwrap(),
            VerifyScope::Resourcepacks
        );
        assert_eq!(
            VerifyScope::parse("shaderpacks").unwrap(),
            VerifyScope::Shaderpacks
        );
        assert!(VerifyScope::parse("everything").is_err());
    }

    #[test]
    fn healthy_instance_reports_zero_issues_except_java() {
        let dir = temp_dir("healthy");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let client = config.versions_dir().join("1.20.1").join("client.jar");
        write_file_with_sha1(&client, b"abc");

        let object_bytes = b"x";
        let hash = crate::download::tests::sha1_hex(object_bytes);
        let indexes = config.assets_dir().join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        std::fs::write(
            indexes.join("5.json"),
            serde_json::to_vec(&serde_json::json!({
                "objects": {
                    "minecraft/test.bin": { "hash": hash, "size": 1 }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let object = config
            .assets_dir()
            .join("objects")
            .join(&hash[..2])
            .join(&hash);
        std::fs::create_dir_all(object.parent().unwrap()).unwrap();
        std::fs::write(&object, object_bytes).unwrap();

        let report = verify_instance(&config, &instance);

        // Java depends on what is installed on the host — skip it.
        for category in &report.categories {
            if category.id == "java" {
                continue;
            }
            assert_eq!(
                category.issue_count, 0,
                "unexpected issues in {}: {:?}",
                category.id, category.issues
            );
        }
        assert_eq!(report.content_issues, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repair_targets_include_corrupt_library() {
        let dir = temp_dir("targets");
        let config = test_config(&dir);
        let libraries_dir = config.libraries_dir();
        let versions_dir = config.versions_dir();

        let json = serde_json::json!({
            "id": "1.20.1",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "libraries": [
                {
                    "name": "com.example:good:1.0",
                    "downloads": {
                        "artifact": {
                            "path": "com/example/good/1.0/good-1.0.jar",
                            "sha1": ABC_SHA1,
                            "size": 3,
                            "url": "https://example.com/good.jar"
                        }
                    }
                },
                {
                    "name": "com.example:bad:1.0",
                    "downloads": {
                        "artifact": {
                            "path": "com/example/bad/1.0/bad-1.0.jar",
                            "sha1": ABC_SHA1,
                            "size": 3,
                            "url": "https://example.com/bad.jar"
                        }
                    }
                }
            ],
            "downloads": {
                "client": {
                    "sha1": ABC_SHA1,
                    "size": 3,
                    "url": "https://example.com/client.jar"
                }
            },
            "assetIndex": {
                "id": "5",
                "sha1": "",
                "size": 0,
                "totalSize": 0,
                "url": "https://piston-meta.mojang.com/fake-index.json"
            },
            "assets": "5"
        });
        let vi: VersionInfo = serde_json::from_value(json).unwrap();

        // good: present with correct sha1; bad: present with wrong sha1;
        // client: missing.
        let good = libraries_dir.join("com/example/good/1.0/good-1.0.jar");
        write_file_with_sha1(&good, b"abc");
        let bad = libraries_dir.join("com/example/bad/1.0/bad-1.0.jar");
        write_file_with_sha1(&bad, b"wrong");

        let targets = collect_repair_targets(
            &vi,
            &libraries_dir,
            &versions_dir,
            crate::versions::TargetArch::Unknown,
        );
        let paths: Vec<String> = targets
            .iter()
            .map(|(_, p, _, _)| p.to_string_lossy().to_string())
            .collect();

        assert_eq!(
            targets.len(),
            2,
            "expected client + bad lib, got {:?}",
            paths
        );
        assert!(paths.iter().any(|p| p.contains("client.jar")));
        assert!(paths.iter().any(|p| p.contains("bad-1.0.jar")));
        assert!(!paths.iter().any(|p| p.contains("good-1.0.jar")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_version_id_is_reported_without_traversal() {
        let dir = temp_dir("unsafe_mc_version");
        let config = test_config(&dir);
        let instance = test_instance("../../outside");

        let report = verify_instance(&config, &instance);

        assert!(!report.healthy);
        assert_eq!(report.categories.len(), 1);
        let metadata = cat(&report, "metadata");
        assert_eq!(metadata.issue_count, 1);
        assert_eq!(metadata.issues[0].kind, "unsafe");
        assert!(!metadata.issues[0].repairable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_asset_index_id_is_reported_not_followed() {
        let dir = temp_dir("unsafe_assets");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        // Rewrite the version JSON with a traversing asset id.
        let json_path = config.versions_dir().join("1.20.1").join("1.20.1.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        json["assets"] = serde_json::json!("../../../outside");
        std::fs::write(&json_path, serde_json::to_string(&json).unwrap()).unwrap();

        let report = verify_instance(&config, &instance);

        let assets = cat(&report, "assets");
        assert_eq!(assets.issue_count, 1);
        assert_eq!(assets.issues[0].kind, "unsafe");
        assert!(!assets.issues[0].repairable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_native_classifier_path_is_reported() {
        let dir = temp_dir("unsafe_native_path");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let json_path = config.versions_dir().join("1.20.1").join("1.20.1.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        json["libraries"] = serde_json::json!([{
            "name": "org.lwjgl:lwjgl:3.3.1",
            "downloads": {
                "artifact": {
                    "path": "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar",
                    "sha1": "",
                    "size": 0,
                    "url": "https://example.com/lwjgl.jar"
                },
                "classifiers": {
                    "natives-windows": {
                        "path": "../../evil-natives.jar",
                        "sha1": "",
                        "size": 0,
                        "url": "https://example.com/natives.jar"
                    },
                    "natives-linux": {
                        "path": "../../evil-natives.jar",
                        "sha1": "",
                        "size": 0,
                        "url": "https://example.com/natives.jar"
                    },
                    "natives-macos": {
                        "path": "../../evil-natives.jar",
                        "sha1": "",
                        "size": 0,
                        "url": "https://example.com/natives.jar"
                    }
                }
            },
            "natives": {
                "windows": "natives-windows",
                "linux": "natives-linux",
                "osx": "natives-macos"
            }
        }]);
        std::fs::write(&json_path, serde_json::to_string(&json).unwrap()).unwrap();

        let report = verify_instance(&config, &instance);

        let libraries = cat(&report, "libraries");
        assert!(
            libraries
                .issues
                .iter()
                .any(|i| i.kind == "unsafe" && i.path.contains("evil-natives.jar")),
            "unsafe native path must be reported: {:?}",
            libraries.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_maven_fallback_library_path_is_reported() {
        let dir = temp_dir("unsafe_maven_fallback");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let json_path = config.versions_dir().join("1.20.1").join("1.20.1.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        // Legacy libraries without a `downloads` block use the Maven
        // coordinate as a path; a crafted artifact id must not traverse.
        json["libraries"] = serde_json::json!([{
            "name": "com.example:..:1.0",
            "url": "https://libraries.minecraft.net/"
        }]);
        std::fs::write(&json_path, serde_json::to_string(&json).unwrap()).unwrap();

        let report = verify_instance(&config, &instance);

        let libraries = cat(&report, "libraries");
        assert!(
            libraries
                .issues
                .iter()
                .any(|i| i.kind == "unsafe" && i.path.contains("..")),
            "unsafe maven fallback path must be reported: {:?}",
            libraries.issues
        );
        assert!(
            unsafe_version_library_path(
                &serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap(),
                crate::versions::TargetArch::Unknown,
            )
            .is_some(),
            "repair must reject the same metadata instead of skipping it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_valid_zip(path: &Path, entry: &str, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn checksum_less_loader_library_is_structural_verified_not_trusted() {
        let dir = temp_dir("loader_no_hash");
        let mut cat = CategoryBuilder::new("libraries");

        let good = dir.join("good.jar");
        write_valid_zip(&good, "META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n");
        check_library_file(
            &mut cat,
            &good,
            "",
            0,
            "libraries/good.jar",
            VerifyMode::Deep,
        );
        let report = cat.build();
        assert_eq!(report.verified, 0, "no provider hash means not verified");
        assert_eq!(
            report.unverified, 1,
            "a readable JAR is unverified, not trusted"
        );
        assert!(report.issues.is_empty());

        let bad = dir.join("bad.jar");
        std::fs::write(&bad, b"this is not a zip archive").unwrap();
        let mut cat = CategoryBuilder::new("libraries");
        check_library_file(&mut cat, &bad, "", 0, "libraries/bad.jar", VerifyMode::Deep);
        let report = cat.build();
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].kind, "corrupt");
        assert!(report.issues[0].repairable);

        let mut cat = CategoryBuilder::new("libraries");
        check_library_file(
            &mut cat,
            &dir.join("missing.jar"),
            "",
            0,
            "libraries/missing.jar",
            VerifyMode::Deep,
        );
        let report = cat.build();
        assert_eq!(report.issues[0].kind, "missing");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quick_mode_uses_size_but_never_claims_a_hash_proof() {
        let dir = temp_dir("quick_library");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let json_path = config.versions_dir().join("1.20.1").join("1.20.1.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        json["libraries"] = serde_json::json!([{
            "name": "com.example:wrong:1.0",
            "downloads": {
                "artifact": {
                    "path": "com/example/wrong/1.0/wrong-1.0.jar",
                    "sha1": ABC_SHA1,
                    "size": 3,
                    "url": "https://example.com/wrong.jar"
                }
            }
        }]);
        std::fs::write(&json_path, serde_json::to_string(&json).unwrap()).unwrap();
        write_file_with_sha1(&config.versions_dir().join("1.20.1/client.jar"), b"abc");
        write_file_with_sha1(
            &config
                .libraries_dir()
                .join("com/example/wrong/1.0/wrong-1.0.jar"),
            b"abd",
        );

        let quick = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Quick,
        );
        let libs = cat(&quick, "libraries");
        assert_eq!(libs.issue_count, 0, "a size match is not a hash mismatch");
        assert!(
            libs.unverified >= 1,
            "an unchecked file must stay unverified"
        );

        let deep = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Deep,
        );
        let libs = cat(&deep, "libraries");
        assert!(
            libs.issues
                .iter()
                .any(|i| i.kind == "corrupt" && i.path.contains("wrong-1.0.jar")),
            "deep mode must catch equal-size, wrong-content libraries: {:?}",
            libs.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forge_and_neoforge_verify_use_typed_checksums() {
        for loader in [LoaderType::Forge, LoaderType::NeoForge] {
            let tag = format!("legacy_{loader:?}");
            let dir = temp_dir(&tag);
            let config = test_config(&dir);
            let mut instance =
                Instance::new("Legacy", "1.20.1", loader, Some("47.2.0".to_string()));
            let path = "com/example/legacy/1.0/legacy-1.0.jar";
            instance.loader_profile = Some(crate::modloaders::LoaderProfile {
                main_class: "test.Main".to_string(),
                libraries: vec![crate::modloaders::LoaderLibrary {
                    name: "com.example:legacy:1.0".to_string(),
                    url: "https://maven.example.invalid/".to_string(),
                    path: path.to_string(),
                    sha1: Some(ABC_SHA1.to_string()),
                    sha256: None,
                    sha512: None,
                    checksum_source: None,
                    size: Some(3),
                }],
                jvm_args: Vec::new(),
                game_args: Vec::new(),
                legacy_args: false,
            });
            write_version_json(
                &config,
                "1.20.1",
                ABC_SHA1,
                3,
                "https://example.com/client.jar",
            );
            write_file_with_sha1(&config.versions_dir().join("1.20.1/client.jar"), b"abc");
            write_file_with_sha1(&config.libraries_dir().join(path), b"abc");

            let report = verify_instance_scoped_mode(
                &config,
                &instance,
                VerifyScope::Launcher,
                VerifyMode::Deep,
            );
            let libs = cat(&report, "libraries");
            assert_eq!(
                libs.issue_count, 0,
                "{tag}: a valid legacy library must verify through SHA-1"
            );
            assert!(libs.verified >= 1, "{tag}: SHA-1 must be used");

            // Forge/NeoForge now use the typed path. A deliberately wrong
            // SHA-1 must be ignored when a correct SHA-512 is present.
            let library_path = config.libraries_dir().join(path);
            let sha256 = crate::download::hash_file_sha256(&library_path).unwrap();
            let sha512 = crate::download::hash_file_sha512(&library_path).unwrap();
            {
                let lib = &mut instance.loader_profile.as_mut().unwrap().libraries[0];
                lib.sha1 = Some("0".repeat(40));
                lib.sha256 = Some(sha256);
                lib.sha512 = Some(sha512);
                lib.checksum_source = Some("metadata".to_string());
            }
            let report = verify_instance_scoped_mode(
                &config,
                &instance,
                VerifyScope::Launcher,
                VerifyMode::Deep,
            );
            let libs = cat(&report, "libraries");
            assert_eq!(
                libs.issue_count, 0,
                "{tag}: the strongest typed checksum must be used"
            );
            assert!(
                libs.verified >= 1,
                "{tag}: a correct SHA-512 must verify the file"
            );

            instance.loader_profile.as_mut().unwrap().libraries[0].sha512 = Some("0".repeat(128));
            let report = verify_instance_scoped_mode(
                &config,
                &instance,
                VerifyScope::Launcher,
                VerifyMode::Deep,
            );
            let libs = cat(&report, "libraries");
            assert!(
                libs.issues
                    .iter()
                    .any(|issue| issue.kind == "corrupt" && issue.path.contains(path)),
                "{tag}: a wrong strongest checksum must be reported corrupt"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn quick_and_deep_asset_checks_differ_on_contents() {
        let dir = temp_dir("asset_modes");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        write_file_with_sha1(&config.versions_dir().join("1.20.1/client.jar"), b"abc");
        let indexes = config.assets_dir().join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        let hash = "aa".repeat(20);
        let index = serde_json::json!({
            "objects": { "minecraft/test.bin": { "hash": hash, "size": 3 } }
        });
        std::fs::write(
            indexes.join("5.json"),
            serde_json::to_string(&index).unwrap(),
        )
        .unwrap();
        let object = config
            .assets_dir()
            .join("objects")
            .join(&hash[..2])
            .join(&hash);
        write_file_with_sha1(&object, b"abd");

        let quick = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Quick,
        );
        let assets = cat(&quick, "assets");
        assert_eq!(assets.issue_count, 0, "size alone is not a hash failure");
        assert!(assets.unverified >= 1);

        let deep = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Deep,
        );
        let assets = cat(&deep, "assets");
        assert!(
            assets
                .issues
                .iter()
                .any(|i| i.kind == "corrupt" && i.path.contains(&hash)),
            "deep mode must hash every asset object: {:?}",
            assets.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_started_after_the_first_check_blocks_the_next_repair_phase() {
        let dir = temp_dir("idle_recheck");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        ensure_instance_idle(&config, &instance).expect("no game yet");
        if let crate::running_state::IdentityProbe::Found(identity) =
            crate::running_state::read_identity(std::process::id())
        {
            crate::running_state::write_pid_file(
                &config.data_dir,
                &instance.name,
                std::process::id(),
                Some(&identity),
            )
            .unwrap();
            assert!(
                ensure_instance_idle(&config, &instance).is_err(),
                "the phase boundary must notice a game that appeared after the start check"
            );
            crate::running_state::remove_pid_file(&config.data_dir, &instance.name);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_object_with_the_right_size_but_wrong_hash_needs_redownload() {
        let dir = temp_dir("asset_object_corrupt");
        let path = dir.join("object");
        write_file_with_sha1(&path, b"abd");
        assert_eq!(
            asset_object_state(&path, ABC_SHA1, 3),
            AssetObjectState::Corrupt,
            "equal size is not enough for an asset"
        );
        write_file_with_sha1(&path, b"abc");
        assert_eq!(
            asset_object_state(&path, ABC_SHA1, 3),
            AssetObjectState::Healthy
        );
        assert_eq!(
            asset_object_state(&path, ABC_SHA1, 4),
            AssetObjectState::Corrupt,
            "a size mismatch is corrupt even before hashing"
        );
        assert_eq!(
            asset_object_state(&dir.join("missing"), ABC_SHA1, 3),
            AssetObjectState::Missing
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launch_asset_check_detects_missing_size_and_hash_problems_and_caches_hashes() {
        use crate::versions::{AssetIndexData, AssetObject};
        use sha1::Digest as _;

        fn sha1_hex(bytes: &[u8]) -> String {
            let mut hasher = sha1::Sha1::new();
            hasher.update(bytes);
            format!("{:x}", hasher.finalize())
        }

        let dir = temp_dir("launch_asset_check");
        let assets = dir.join("assets");
        let healthy_hash = sha1_hex(b"abc");
        let missing_hash = sha1_hex(b"miss");
        let wrong_size_hash = sha1_hex(b"wxyz");
        let bad_hash = sha1_hex(b"good");
        let object = |hash: &str, size: u64| AssetObject {
            hash: hash.to_string(),
            size,
            is_virtual: false,
        };
        let index = AssetIndexData {
            objects: std::collections::HashMap::from([
                ("healthy".to_string(), object(&healthy_hash, 3)),
                ("missing".to_string(), object(&missing_hash, 4)),
                ("wrong_size".to_string(), object(&wrong_size_hash, 4)),
                ("bad_hash".to_string(), object(&bad_hash, 4)),
            ]),
            map_to_resources: true,
        };
        let write_object = |hash: &str, bytes: &[u8]| {
            let path = assets.join("objects").join(&hash[..2]).join(hash);
            write_file_with_sha1(&path, bytes);
            path
        };
        write_object(&healthy_hash, b"abc");
        let wrong_size_path = write_object(&wrong_size_hash, b"abc");
        let bad_hash_path = write_object(&bad_hash, b"bad!");

        let first = check_asset_objects_for_launch(&assets, &index).unwrap();
        assert!(!first.is_healthy());
        assert_eq!(first.missing, 1);
        assert_eq!(first.corrupt, 2);
        assert_eq!(first.paths.len(), 3);
        assert!(first.hashed >= 2, "the first check must hash candidates");

        // A same-size corrupt object must keep being rejected until fixed.
        std::fs::write(&bad_hash_path, b"good").unwrap();
        std::fs::write(&wrong_size_path, b"wxyz").unwrap();
        write_object(&missing_hash, b"miss");
        let second = check_asset_objects_for_launch(&assets, &index).unwrap();
        assert!(second.is_healthy(), "{second:?}");
        assert!(
            second.cached >= 1,
            "the healthy object must come from the cache"
        );

        let third = check_asset_objects_for_launch(&assets, &index).unwrap();
        assert!(third.is_healthy());
        assert_eq!(third.hashed, 0, "a warm cache must not re-hash assets");
        assert_eq!(third.cached, 4);

        std::fs::remove_file(
            assets
                .join("objects")
                .join(&healthy_hash[..2])
                .join(&healthy_hash),
        )
        .unwrap();
        let fourth = check_asset_objects_for_launch(&assets, &index).unwrap();
        assert_eq!(fourth.missing, 1, "a removed object is detected");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_index_structure_is_validated_before_use() {
        use crate::versions::{AssetIndexData, AssetObject};

        let empty = AssetIndexData {
            objects: std::collections::HashMap::new(),
            map_to_resources: false,
        };
        assert!(validate_asset_index(&empty).is_err());

        let bad_hash = AssetIndexData {
            objects: std::collections::HashMap::from([(
                "bad".to_string(),
                AssetObject {
                    hash: "not-a-hash".to_string(),
                    size: 1,
                    is_virtual: false,
                },
            )]),
            map_to_resources: false,
        };
        assert!(validate_asset_index(&bad_hash).is_err());
    }

    #[test]
    fn checksum_matching_but_structurally_invalid_index_is_not_healthy() {
        let dir = temp_dir("asset_index_empty_matching");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let empty = br#"{"objects":{}}"#;
        let sha1 = crate::download::tests::sha1_hex(empty);
        set_asset_index_metadata(
            &config,
            "1.20.1",
            &sha1,
            empty.len() as u64,
            "https://example.com/index.json",
        );
        let index_path = config.assets_dir().join("indexes").join("5.json");
        std::fs::create_dir_all(index_path.parent().unwrap()).unwrap();
        std::fs::write(&index_path, empty).unwrap();

        let report = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Deep,
        );
        let assets = cat(&report, "assets");
        assert!(
            assets
                .issues
                .iter()
                .any(|issue| issue.kind == "corrupt" && issue.path.contains("indexes/5.json")),
            "structurally invalid trusted index must not be healthy: {:?}",
            assets.issues
        );
        assert!(!report.healthy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn test_version_info_for_index(url: &str, sha1: &str, size: u64) -> versions::VersionInfo {
        versions::VersionInfo {
            id: "1.20.1".to_string(),
            version_type: "release".to_string(),
            main_class: "net.minecraft.client.main.Main".to_string(),
            minecraft_arguments: None,
            arguments: None,
            libraries: Vec::new(),
            downloads: versions::Downloads {
                client: versions::DownloadInfo {
                    sha1: ABC_SHA1.to_string(),
                    size: 3,
                    url: "https://example.com/client.jar".to_string(),
                },
                server: None,
            },
            asset_index: versions::AssetIndex {
                id: "5".to_string(),
                sha1: sha1.to_string(),
                size,
                total_size: 0,
                url: url.to_string(),
            },
            assets: "5".to_string(),
            java_version: None,
            compliance_level: 0,
        }
    }

    #[tokio::test]
    async fn repair_asset_index_fetches_validates_and_publishes_publisher_bytes() {
        use crate::download::tests::{direct_proxy_lock, sha1_hex, spawn_mock, MockSpec};

        let _proxy = direct_proxy_lock().await;
        let object_bytes = b"x";
        let hash = sha1_hex(object_bytes);
        let valid_index = serde_json::to_vec(&serde_json::json!({
            "objects": {
                "minecraft/test.bin": { "hash": hash, "size": object_bytes.len() }
            }
        }))
        .unwrap();
        let valid_sha1 = sha1_hex(&valid_index);
        let server = spawn_mock(vec![MockSpec::ok(&valid_index)]).await;

        let dir = temp_dir("repair_asset_full");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let assets_dir = config.assets_dir();
        let indexes = assets_dir.join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        let index_path = indexes.join("5.json");
        std::fs::write(&index_path, br#"{"objects":{}}"#).unwrap();
        let object_path = assets_dir.join("objects").join(&hash[..2]).join(&hash);
        std::fs::create_dir_all(object_path.parent().unwrap()).unwrap();
        std::fs::write(&object_path, object_bytes).unwrap();

        let vi = test_version_info_for_index(&server.url, &valid_sha1, valid_index.len() as u64);
        let mut summary = RepairSummary::default();
        let repaired = restore_asset_index_for_repair(
            &config,
            &instance,
            &vi,
            &assets_dir,
            &index_path,
            &mut summary,
            &|_, _, _| {},
        )
        .await
        .expect("valid publisher bytes must repair the index");
        let repaired = repaired.expect("repair must return the parsed publisher index");
        assert_eq!(repaired.objects.len(), 1);
        assert!(repaired.objects.contains_key("minecraft/test.bin"));
        assert_eq!(summary.repaired, 1);
        assert_eq!(summary.failed, 0);
        assert_eq!(std::fs::read(&index_path).unwrap(), valid_index);
        assert_eq!(
            crate::download::hash_file_sha1(&index_path).unwrap(),
            valid_sha1
        );
        assert_eq!(server.hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn repair_asset_index_fails_closed_when_publisher_bytes_are_invalid() {
        use crate::download::tests::{direct_proxy_lock, sha1_hex, spawn_mock, MockSpec};

        let _proxy = direct_proxy_lock().await;
        let invalid = br#"{"objects":{}}"#;
        let invalid_sha1 = sha1_hex(invalid);
        let server = spawn_mock(vec![MockSpec::ok(invalid)]).await;

        let dir = temp_dir("repair_asset_invalid_publisher");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let assets_dir = config.assets_dir();
        let indexes = assets_dir.join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        let index_path = indexes.join("5.json");
        std::fs::write(&index_path, invalid).unwrap();

        let vi = test_version_info_for_index(&server.url, &invalid_sha1, invalid.len() as u64);
        let mut summary = RepairSummary::default();
        let error = restore_asset_index_for_repair(
            &config,
            &instance,
            &vi,
            &assets_dir,
            &index_path,
            &mut summary,
            &|_, _, _| {},
        )
        .await
        .expect_err("publisher bytes that remain structurally invalid must fail closed");
        assert!(error.to_string().contains("no objects"), "got: {error}");
        assert_eq!(
            server.hits.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "a checksum-matching but structurally invalid local index must be refetched"
        );
        assert_eq!(summary.repaired, 0);
        assert_eq!(std::fs::read(&index_path).unwrap(), invalid);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trusted_index_loader_rejects_invalid_structure_and_malformed_checksum() {
        let dir = temp_dir("trusted_index_helper");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        let empty = br#"{"objects":{}}"#;
        std::fs::write(&path, empty).unwrap();
        assert!(
            load_trusted_asset_index(&path, &crate::download::tests::sha1_hex(empty)).is_none()
        );
        assert!(load_trusted_asset_index(&path, "not-a-sha1").is_none());

        let object_bytes = b"x";
        let hash = crate::download::tests::sha1_hex(object_bytes);
        let valid = serde_json::to_vec(&serde_json::json!({
            "objects": {
                "minecraft/test.bin": { "hash": hash, "size": object_bytes.len() }
            }
        }))
        .unwrap();
        std::fs::write(&path, &valid).unwrap();
        let loaded = load_trusted_asset_index(&path, &crate::download::tests::sha1_hex(&valid))
            .expect("valid trusted index");
        assert_eq!(loaded.objects.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_asset_index_sha1_is_an_error_not_unverified() {
        let dir = temp_dir("asset_index_malformed_sha1");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        set_asset_index_metadata(
            &config,
            "1.20.1",
            "not-a-sha1",
            0,
            "https://example.com/index.json",
        );
        let index_path = config.assets_dir().join("indexes").join("5.json");
        std::fs::create_dir_all(index_path.parent().unwrap()).unwrap();
        std::fs::write(&index_path, br#"{"objects":{}}"#).unwrap();

        let report = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Deep,
        );
        let assets = cat(&report, "assets");
        assert!(
            assets
                .issues
                .iter()
                .any(|issue| { issue.kind == "invalid" && issue.path.contains("indexes/5.json") }),
            "malformed checksum must be an explicit integrity issue: {:?}",
            assets.issues
        );
        assert!(!report.healthy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_asset_index_sha1_keeps_the_explicit_unverified_policy() {
        let dir = temp_dir("asset_index_empty_sha1");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let body = serde_json::json!({
            "objects": {
                "minecraft/test.bin": {
                    "hash": "aa".repeat(20),
                    "size": 1
                }
            }
        });
        let body = serde_json::to_vec(&body).unwrap();
        let index_path = config.assets_dir().join("indexes").join("5.json");
        std::fs::create_dir_all(index_path.parent().unwrap()).unwrap();
        std::fs::write(&index_path, body).unwrap();

        let report = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Deep,
        );
        let assets = cat(&report, "assets");
        assert_eq!(assets.unverified, 1);
        assert!(
            !assets
                .issues
                .iter()
                .any(|issue| issue.path.contains("indexes/5.json")),
            "an explicitly absent checksum is unverified, not corrupt: {:?}",
            assets.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_index_hash_mismatch_is_repaired_only_by_redownload() {
        let dir = temp_dir("asset_index_hash");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        write_version_json(
            &config,
            "1.20.1",
            ABC_SHA1,
            3,
            "https://example.com/client.jar",
        );
        let json_path = config.versions_dir().join("1.20.1").join("1.20.1.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        json["assetIndex"]["sha1"] = serde_json::json!(ABC_SHA1);
        std::fs::write(&json_path, serde_json::to_string(&json).unwrap()).unwrap();
        write_file_with_sha1(&config.versions_dir().join("1.20.1/client.jar"), b"abc");
        let indexes = config.assets_dir().join("indexes");
        std::fs::create_dir_all(&indexes).unwrap();
        std::fs::write(indexes.join("5.json"), br#"{"objects":{}}"#).unwrap();

        let report = verify_instance_scoped_mode(
            &config,
            &instance,
            VerifyScope::Launcher,
            VerifyMode::Deep,
        );
        let assets = cat(&report, "assets");
        assert!(
            assets
                .issues
                .iter()
                .any(|i| i.kind == "corrupt" && i.path.contains("indexes/5.json")),
            "the asset index itself needs a checksum check: {:?}",
            assets.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deep_content_hash_mismatch_is_reported_without_repairing_it() {
        let dir = temp_dir("content_hash");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let mods = instance.mods_dir(&config.instances_dir());
        write_valid_zip(
            &mods.join("sodium.jar"),
            "fabric.mod.json",
            br#"{"id":"sodium"}"#,
        );
        crate::content::write_sidecar(
            &mods,
            "sodium.jar",
            &crate::content::SidecarWrite {
                provider: "modrinth",
                content_type: "mod",
                project_id: Some("AANobbMI"),
                project_name: Some("Sodium"),
                version_id: Some("v1"),
                version_number: Some("1.0"),
                file_id: None,
                hash: Some(ABC_SHA1),
            },
        )
        .unwrap();

        let quick =
            verify_instance_scoped_mode(&config, &instance, VerifyScope::Mods, VerifyMode::Quick);
        assert_eq!(
            quick.content_issues, 0,
            "quick mode does not hash user content"
        );

        let deep =
            verify_instance_scoped_mode(&config, &instance, VerifyScope::Mods, VerifyMode::Deep);
        let content = cat(&deep, "content");
        assert!(
            content.fingerprint_only,
            "sidecar hashes are local fingerprints, not external provenance"
        );
        assert!(
            content
                .issues
                .iter()
                .any(|i| i.kind == "hash_mismatch" && i.path.contains("sodium.jar")),
            "deep mode must compare the sidecar hash: {:?}",
            content.issues
        );
        assert!(!content.issues.iter().any(|i| i.repairable));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deep_mode_checks_entry_crc_but_quick_does_not_decompress() {
        let dir = temp_dir("crc_content");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let mods = instance.mods_dir(&config.instances_dir());
        std::fs::create_dir_all(&mods).unwrap();
        let path = mods.join("bad-crc.jar");
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file(
                "fabric.mod.json",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(br#"{"id":"crc"}"#).unwrap();
            zip.finish().unwrap();
        }
        let mut bytes = std::fs::read(&path).unwrap();
        // Local file header: 30 bytes + name length + extra length.
        let name_len = u16::from_le_bytes([bytes[26], bytes[27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
        let data_at = 30 + name_len + extra_len;
        bytes[data_at] ^= 0xFF;
        std::fs::write(&path, bytes).unwrap();

        let quick =
            verify_instance_scoped_mode(&config, &instance, VerifyScope::Mods, VerifyMode::Quick);
        assert_eq!(
            quick.content_issues, 0,
            "quick mode must not decompress archives"
        );

        let deep =
            verify_instance_scoped_mode(&config, &instance, VerifyScope::Mods, VerifyMode::Deep);
        let content = cat(&deep, "content");
        assert!(
            content
                .issues
                .iter()
                .any(|i| i.kind == "corrupt" && i.path.contains("bad-crc.jar")),
            "deep mode must validate entry CRC: {:?}",
            content.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn patch_zip_general_purpose_flag(bytes: &mut [u8], flag: u16) {
        let local = u16::from_le_bytes([bytes[6], bytes[7]]) | flag;
        bytes[6..8].copy_from_slice(&local.to_le_bytes());
        if let Some(pos) = bytes.windows(4).position(|w| w == b"PK\x01\x02") {
            let central = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]) | flag;
            bytes[pos + 8..pos + 10].copy_from_slice(&central.to_le_bytes());
        }
    }

    fn patch_zip_compression_method(bytes: &mut [u8], method: u16) {
        bytes[8..10].copy_from_slice(&method.to_le_bytes());
        if let Some(pos) = bytes.windows(4).position(|w| w == b"PK\x01\x02") {
            bytes[pos + 10..pos + 12].copy_from_slice(&method.to_le_bytes());
        }
    }

    #[test]
    fn deep_encrypted_or_unsupported_archives_are_unverified_not_corrupt() {
        let dir = temp_dir("unverifiable_archives");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let mods = instance.mods_dir(&config.instances_dir());
        std::fs::create_dir_all(&mods).unwrap();

        let encrypted = mods.join("encrypted.jar");
        write_valid_zip(&encrypted, "fabric.mod.json", br#"{"id":"enc"}"#);
        let mut bytes = std::fs::read(&encrypted).unwrap();
        patch_zip_general_purpose_flag(&mut bytes, 1);
        std::fs::write(&encrypted, bytes).unwrap();

        let unsupported = mods.join("unsupported.jar");
        write_valid_zip(&unsupported, "fabric.mod.json", br#"{"id":"unsup"}"#);
        let mut bytes = std::fs::read(&unsupported).unwrap();
        patch_zip_compression_method(&mut bytes, 1);
        std::fs::write(&unsupported, bytes).unwrap();

        let valid = mods.join("valid.jar");
        write_valid_zip(&valid, "fabric.mod.json", br#"{"id":"ok"}"#);

        assert_eq!(content_archive_readable(&valid), ArchiveStreamCheck::Valid);

        let report =
            verify_instance_scoped_mode(&config, &instance, VerifyScope::Mods, VerifyMode::Deep);
        let content = cat(&report, "content");
        assert_eq!(
            content.unverified, 3,
            "all three archives lack a sidecar; encrypted/unsupported must be unverified; verified={}, issues={:?}",
            content.verified, content.issues
        );
        assert!(
            !content
                .issues
                .iter()
                .any(|issue| issue.path.contains("encrypted.jar")
                    || issue.path.contains("unsupported.jar")),
            "an unsupported but readable archive is not corrupt: {:?}",
            content.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deep_archive_caps_stop_work_without_calling_the_file_corrupt() {
        let dir = temp_dir("archive_caps");
        let path = dir.join("large.jar");
        write_valid_zip(&path, "data.bin", &vec![0u8; 1024 * 1024]);
        let generous = std::time::Duration::from_secs(30);

        assert_eq!(
            content_archive_streams_with_limits(&path, 0, 1 << 30, generous),
            ArchiveStreamCheck::Unverified,
            "entry-count cap"
        );
        assert_eq!(
            content_archive_streams_with_limits(&path, 10, 1024, generous),
            ArchiveStreamCheck::Unverified,
            "uncompressed-size cap"
        );
        assert_eq!(
            content_archive_streams_with_limits(&path, 10, 1 << 30, std::time::Duration::ZERO),
            ArchiveStreamCheck::Unverified,
            "time cap"
        );
        assert_eq!(
            content_archive_streams_with_limits(&path, 10, 1 << 30, generous),
            ArchiveStreamCheck::Valid
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_archive_with_zip_magic_is_corrupt() {
        let dir = temp_dir("truncated_content");
        let config = test_config(&dir);
        let instance = test_instance("1.20.1");
        let mods = instance.mods_dir(&config.instances_dir());
        let path = mods.join("cut.jar");
        write_valid_zip(&path, "fabric.mod.json", br#"{"id":"cut"}"#);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();

        let report =
            verify_instance_scoped_mode(&config, &instance, VerifyScope::Mods, VerifyMode::Quick);
        let content = cat(&report, "content");
        assert!(
            content
                .issues
                .iter()
                .any(|i| i.kind == "corrupt" && i.path.contains("cut.jar")),
            "zip magic must not hide a broken central directory: {:?}",
            content.issues
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

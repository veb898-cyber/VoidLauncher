//! Modpack lock (roadmap items 25-29): records which pack file an instance
//! was installed from, so the launcher can check for updates, update
//! transactionally (stage everything → apply → commit the lock) and repair
//! missing content against the manifest without ever touching what the user
//! has. Supports CurseForge packs (`manifest.json`) and Modrinth packs
//! (`modrinth.index.json`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Manifest, override paths and per-override SHA-1 hashes read from a pack zip.
type PackArchiveInfo = (serde_json::Value, Vec<String>, BTreeMap<String, String>);

/// Lock file name inside the instance directory (above `.minecraft` — the
/// instance root is the launcher's own territory).
pub const LOCK_FILE: &str = "pack-lock.json";

/// Name used before the lock became provider-generic (stage 4). Still read
/// so instances tracked by earlier builds keep their update/repair menu.
pub const LEGACY_LOCK_FILE: &str = "curseforge-pack.json";

/// Everything needed to re-derive the installed pack state later. Written
/// only after a fully successful install/update (commit point).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackLock {
    /// `"curseforge"` / `"modrinth"`.
    pub provider: String,
    /// Pack project id (CF numeric id / Modrinth project id).
    pub pack_project_id: String,
    pub pack_name: String,
    /// Version identity: CF file id / Modrinth version id.
    pub file_id: String,
    /// Actual archive file name of that version (e.g. `MyPack-1.4.2.zip`).
    pub file_name: String,
    /// Display name of that version (what the UI shows as a version).
    pub file_display_name: String,
    /// Normalized release channel of the installed file: `"release"`,
    /// `"beta"` or `"alpha"`. Empty for locks written before this field
    /// existed; the update check then asks the provider and refuses an
    /// automatic update when the channel cannot be established.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub channel: String,
    pub installed_at: String,
    pub mc_version: String,
    /// Lowercase loader slug (`fabric`/`forge`/`neoforge`), `""` = vanilla.
    pub loader: String,
    /// Parsed pack manifest (CF `manifest.json` / `modrinth.index.json`).
    pub manifest: serde_json::Value,
    /// All override paths (relative to `.minecraft`) present in the pack
    /// zip at install time - the basis for identifying removed overrides.
    pub overrides: Vec<String>,
    /// CurseForge `manifest.json` overrides folder prefix (EG `overrides/` or
    /// `custom/path/`). Empty for locks written before this field; repair then
    /// derives it from the stored manifest or falls back to `overrides/`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub overrides_prefix: String,
    /// SHA-1 of every override exactly as shipped by the pack. An update can
    /// then rewrite only files whose pack content actually changed, leaving
    /// user-edited configs of unchanged files alone. Empty for locks written
    /// by older builds (fall back to the legacy rewrite-all behaviour).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub override_hashes: BTreeMap<String, String>,
}

/// Provider release channels in descending stability order. Automatic pack
/// updates stay within the installed channel: a release is never silently
/// replaced by a beta (or vice versa), and unknown provider values are not
/// guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackChannel {
    Release,
    Beta,
    Alpha,
}

impl PackChannel {
    /// Modrinth `version_type` (`release` / `beta` / `alpha`).
    pub fn from_modrinth(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "release" => Some(Self::Release),
            "beta" => Some(Self::Beta),
            "alpha" => Some(Self::Alpha),
            _ => None,
        }
    }

    /// CurseForge `releaseType` (`1` release, `2` beta, `3` alpha).
    pub fn from_curseforge(release_type: u32) -> Option<Self> {
        match release_type {
            1 => Some(Self::Release),
            2 => Some(Self::Beta),
            3 => Some(Self::Alpha),
            _ => None,
        }
    }

    /// Parse the normalized value stored in a pack lock. Older locks have no
    /// value, which is `None` (callers must consult the provider).
    pub fn from_lock(value: &str) -> Option<Self> {
        Self::from_modrinth(value)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Beta => "beta",
            Self::Alpha => "alpha",
        }
    }
}

impl PackLock {
    pub fn lock_path(instance_dir: &Path) -> PathBuf {
        instance_dir.join(LOCK_FILE)
    }

    pub fn legacy_lock_path(instance_dir: &Path) -> PathBuf {
        instance_dir.join(LEGACY_LOCK_FILE)
    }

    pub fn read(instance_dir: &Path) -> Option<Self> {
        for path in [
            Self::lock_path(instance_dir),
            Self::legacy_lock_path(instance_dir),
        ] {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(lock) = serde_json::from_str(&text) {
                    return Some(lock);
                }
            }
        }
        None
    }

    /// Best-effort write: a failed lock write must not fail an otherwise
    /// successful install (the instance is usable, just untracked). Writing
    /// the new name also migrates away a leftover legacy-named file.
    ///
    /// The JSON is written to a sibling temp file and renamed into place, so
    /// a crash or power loss can never truncate an existing valid lock.
    pub fn write(&self, instance_dir: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        crate::instances::write_file_atomic(&Self::lock_path(instance_dir), &json)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let _ = std::fs::remove_file(Self::legacy_lock_path(instance_dir));
        Ok(())
    }

    /// Loader slug for pack version queries (`None` = no loader filter).
    pub fn loader_filter(&self) -> Option<&str> {
        if self.loader.is_empty() {
            None
        } else {
            Some(&self.loader)
        }
    }

    /// Override source prefix used by the pack that created this lock. New
    /// locks store it explicitly; old locks fall back to the manifest, then to
    /// the historical `overrides/` default. A corrupt stored prefix never wins
    /// over the manifest.
    pub fn effective_curseforge_overrides_prefix(&self) -> String {
        let stored = self.overrides_prefix.trim();
        if !stored.is_empty() {
            if let Ok(prefix) = crate::import::curseforge_overrides_prefix(
                &serde_json::json!({ "overrides": stored }),
            ) {
                return prefix;
            }
        }
        crate::import::curseforge_overrides_prefix(&self.manifest)
            .unwrap_or_else(|_| "overrides/".to_string())
    }
}

/// One entry of a pack manifest, reduced to its identity pair (project +
/// version) — the unit the diff classifies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackFileRef {
    pub project_id: String,
    pub file_id: String,
}

impl PackFileRef {
    #[cfg(test)]
    pub fn parse_pair(pid: u64, fid: u64) -> Self {
        Self {
            project_id: pid.to_string(),
            file_id: fid.to_string(),
        }
    }
}

/// What changed between the installed manifest and the new one. `updated`
/// entries share an identity with the removed old file (the old jar is
/// found through its path/sidecar, not through the new manifest).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PackDiff {
    pub added: Vec<PackFileRef>,
    pub updated: Vec<PackFileRef>,
    pub removed: Vec<PackFileRef>,
    pub unchanged: Vec<PackFileRef>,
}

impl PackDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty()
    }
}

/// Diff two identity → version maps: added / updated (same identity, new
/// version) / removed / unchanged. Shared by both pack formats.
pub fn diff_keyed_maps(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> PackDiff {
    let mut diff = PackDiff::default();
    for (key, new_ver) in new {
        match old.get(key) {
            None => diff.added.push(PackFileRef {
                project_id: key.clone(),
                file_id: new_ver.clone(),
            }),
            Some(old_ver) if old_ver != new_ver => diff.updated.push(PackFileRef {
                project_id: key.clone(),
                file_id: new_ver.clone(),
            }),
            Some(_) => diff.unchanged.push(PackFileRef {
                project_id: key.clone(),
                file_id: new_ver.clone(),
            }),
        }
    }
    for (key, old_ver) in old {
        if !new.contains_key(key) {
            diff.removed.push(PackFileRef {
                project_id: key.clone(),
                file_id: old_ver.clone(),
            });
        }
    }
    diff
}

/// Map a CF manifest `files` array to `project_id → file_id`. A project
/// appears at most once per manifest; later entries win (duplicates are
/// malformed anyway).
pub fn manifest_files(manifest: &serde_json::Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(files) = manifest["files"].as_array() else {
        return out;
    };
    for entry in files {
        let (Some(pid), Some(fid)) = (entry["projectID"].as_u64(), entry["fileID"].as_u64()) else {
            continue;
        };
        out.insert(pid.to_string(), fid.to_string());
    }
    out
}

/// Diff two CF manifests by project id.
pub fn diff_manifests(old: &serde_json::Value, new: &serde_json::Value) -> PackDiff {
    diff_keyed_maps(&manifest_files(old), &manifest_files(new))
}

/// Identity of one `modrinth.index.json` file entry: the pack project id,
/// or the path when a malformed entry carries no id (so renames are still
/// tracked instead of silently colliding on an empty key).
pub fn mrpack_entry_key(entry: &serde_json::Value) -> Option<String> {
    if let Some(pid) = entry["project_id"].as_str() {
        if !pid.is_empty() {
            return Some(pid.to_string());
        }
    }
    entry["path"].as_str().map(|p| format!("path:{}", p))
}

/// Version identity of an mrpack entry: `version_id`, falling back to the
/// first `versions` id and finally to the path (a path change must show up
/// as an update, never as an unnoticed no-op).
pub fn mrpack_entry_version(entry: &serde_json::Value) -> String {
    if let Some(v) = entry["version_id"].as_str() {
        if !v.is_empty() {
            return v.to_string();
        }
    }
    if let Some(v) = entry["versions"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
    {
        if !v.is_empty() {
            return v.to_string();
        }
    }
    entry["path"].as_str().unwrap_or_default().to_string()
}

/// Destination path of an mrpack entry, relative to `.minecraft`.
pub fn mrpack_entry_path(entry: &serde_json::Value) -> String {
    entry["path"].as_str().unwrap_or_default().to_string()
}

/// Strongest *manifest-declared* checksum of an mrpack entry, when declared.
///
/// For a pack archive that was verified against the provider's hash this is a
/// publisher-declared checksum inside that archive. It is not a locally
/// computed file hash and never proves a file that was merely present on disk.
/// The sidecar records this value so deep verification uses the same algorithm
/// the installer enforced (SHA-512/SHA-256/SHA-1). Invalid non-empty metadata
/// is rejected earlier by `install_mrpack_file`; this helper only reads already
/// validated manifests and returns `None` if nothing usable is present.
pub fn mrpack_entry_hash(entry: &serde_json::Value) -> Option<String> {
    let hashes = entry.get("hashes")?.as_object()?;
    let map: std::collections::HashMap<String, String> = hashes
        .iter()
        .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_string())))
        .collect();
    crate::integrity::HashSpec::from_metadata(&map)
        .ok()
        .flatten()
        .map(|hash| hash.hex().to_string())
}

/// Map an `modrinth.index.json` manifest to `identity → entry`, keeping only
/// the files a client install actually writes (server-only entries are
/// never on disk, so they must not participate in diffs or repairs).
pub fn mrpack_manifest_map(manifest: &serde_json::Value) -> BTreeMap<String, serde_json::Value> {
    let mut out = BTreeMap::new();
    let Some(files) = manifest["files"].as_array() else {
        return out;
    };
    for entry in files {
        if !crate::import::mrpack_client_required(entry) {
            continue;
        }
        if let Some(key) = mrpack_entry_key(entry) {
            out.insert(key, entry.clone());
        }
    }
    out
}

/// Diff two mrpack manifests by project id (path fallback for malformed
/// entries).
pub fn diff_mrpack_manifests(old: &serde_json::Value, new: &serde_json::Value) -> PackDiff {
    let to_versions = |m: &serde_json::Value| -> BTreeMap<String, String> {
        mrpack_manifest_map(m)
            .iter()
            .map(|(k, e)| (k.clone(), mrpack_entry_version(e)))
            .collect()
    };
    diff_keyed_maps(&to_versions(old), &to_versions(new))
}

/// Content type recorded in a sidecar for a pack file path.
pub fn content_type_for_rel(rel: &str) -> &'static str {
    match rel.replace('\\', "/").split('/').next() {
        Some("resourcepacks") => "resourcepack",
        Some("shaderpacks") => "shader",
        _ => "mod",
    }
}

/// Read `manifest.json` and the full override path list (relative to
/// `.minecraft`) from an installed CF pack zip — called while the temp
/// download still exists, before import removes it.
pub fn pack_zip_info(zip_path: &Path) -> Result<PackArchiveInfo, String> {
    pack_zip_info_with_override_budget(zip_path, MAX_OVERRIDE_HASH_BYTES)
}

/// Override hashing reads the same bytes that installation would later
/// extract, so an archive above the extraction total can never be installed.
/// Keep a separate counter: hashing is not an extraction and must not consume
/// an `ExtractBudget`.
const MAX_OVERRIDE_HASH_BYTES: u64 = crate::import::MAX_EXTRACT_TOTAL_BYTES;

/// Override-budget-parameterised form used by tests. Production callers go
/// through [`pack_zip_info`], which passes the real operation limit.
fn pack_zip_info_with_override_budget(
    zip_path: &Path,
    override_byte_budget: u64,
) -> Result<PackArchiveInfo, String> {
    let mut manifest_str = String::new();
    {
        let file = std::fs::File::open(zip_path)
            .map_err(|e| format!("Cannot open pack archive: {}", e))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("Cannot read pack archive: {}", e))?;
        crate::import::check_archive_duplicate_names(&archive).map_err(|e| e.to_string())?;
        crate::import::check_archive_entry_count(archive.len()).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("Cannot read pack entry: {}", e))?;
            if entry.name().ok().as_deref() == Some("manifest.json") {
                manifest_str = crate::import::read_zip_entry_text(
                    &mut entry,
                    crate::import::MAX_MANIFEST_BYTES,
                )
                .map_err(|e| format!("Cannot read manifest.json: {}", e))?;
                break;
            }
        }
    }
    if manifest_str.is_empty() {
        return Err("Pack archive has no manifest.json".to_string());
    }
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_str).map_err(|e| format!("Invalid manifest.json: {}", e))?;
    // The pack may put its files in a custom folder (manifest `overrides`).
    let prefix =
        crate::import::curseforge_overrides_prefix(&manifest).map_err(|e| e.to_string())?;

    let file =
        std::fs::File::open(zip_path).map_err(|e| format!("Cannot open pack archive: {}", e))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Cannot read pack archive: {}", e))?;
    crate::import::check_archive_duplicate_names(&archive).map_err(|e| e.to_string())?;
    crate::import::check_archive_entry_count(archive.len()).map_err(|e| e.to_string())?;
    let mut remaining_override_bytes = override_byte_budget;
    let mut hashes = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Cannot read pack entry: {}", e))?;
        let name = entry
            .name()
            .map(|name| name.into_owned())
            .map_err(|error| format!("Cannot read pack entry name: {error}"))?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = name.strip_prefix(&prefix) else {
            continue;
        };
        if rel.is_empty() || crate::import::check_safe_relative(rel).is_err() {
            continue;
        }
        if entry.size() > remaining_override_bytes {
            return Err("Pack overrides exceed the safe hashing budget".to_string());
        }
        let hash = sha1_of_reader(&mut entry, &mut remaining_override_bytes)?;
        hashes.insert(rel.to_string(), hash);
    }
    let overrides = hashes.keys().cloned().collect();
    Ok((manifest, overrides, hashes))
}

/// SHA-1 of a streamed zip entry (override files are hashed while reading the
/// archive, so the pack is never buffered in memory). `remaining` is the
/// operation-wide byte budget; it is charged with the bytes actually read, not
/// with the entry's declared uncompressed size.
fn sha1_of_reader(reader: &mut dyn std::io::Read, remaining: &mut u64) -> Result<String, String> {
    use sha1::Digest as _;
    let mut hasher = sha1::Sha1::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    // Read one byte past the remaining budget so an over-limit entry is
    // observable without ever buffering it.
    let mut limited = reader.take(remaining.saturating_add(1));
    loop {
        let read = limited
            .read(&mut buffer)
            .map_err(|e| format!("Cannot read pack entry: {}", e))?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        hasher.update(&buffer[..read]);
    }
    if total > *remaining {
        return Err("Pack overrides exceed the safe hashing budget".to_string());
    }
    *remaining -= total;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Read `modrinth.index.json` and the full override path list (relative to
/// `.minecraft`, both `overrides/` and `overrides-client/`) from an mrpack
/// zip — the exact set the importer extracts.
pub fn mrpack_zip_info(zip_path: &Path) -> Result<PackArchiveInfo, String> {
    mrpack_zip_info_with_override_budget(zip_path, MAX_OVERRIDE_HASH_BYTES)
}

/// Override-budget-parameterised form used by tests. Production callers go
/// through [`mrpack_zip_info`], which passes the real operation limit.
fn mrpack_zip_info_with_override_budget(
    zip_path: &Path,
    override_byte_budget: u64,
) -> Result<PackArchiveInfo, String> {
    let mut index_str = String::new();
    {
        let file = std::fs::File::open(zip_path)
            .map_err(|e| format!("Cannot open pack archive: {}", e))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("Cannot read pack archive: {}", e))?;
        crate::import::check_archive_duplicate_names(&archive).map_err(|e| e.to_string())?;
        crate::import::check_archive_entry_count(archive.len()).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("Cannot read pack entry: {}", e))?;
            if entry.name().ok().as_deref() == Some("modrinth.index.json") {
                index_str = crate::import::read_zip_entry_text(
                    &mut entry,
                    crate::import::MAX_MANIFEST_BYTES,
                )
                .map_err(|e| format!("Cannot read modrinth.index.json: {}", e))?;
                break;
            }
        }
    }
    if index_str.is_empty() {
        return Err("Pack archive has no modrinth.index.json".to_string());
    }
    let index: serde_json::Value = serde_json::from_str(&index_str)
        .map_err(|e| format!("Invalid modrinth.index.json: {}", e))?;

    let file =
        std::fs::File::open(zip_path).map_err(|e| format!("Cannot open pack archive: {}", e))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Cannot read pack archive: {}", e))?;
    crate::import::check_archive_duplicate_names(&archive).map_err(|e| e.to_string())?;
    crate::import::check_archive_entry_count(archive.len()).map_err(|e| e.to_string())?;
    let mut remaining_override_bytes = override_byte_budget;
    // Layered overrides: client-overrides/ wins over overrides/.
    let mut base = BTreeMap::new();
    let mut client = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Cannot read pack entry: {}", e))?;
        let name = entry
            .name()
            .map(|name| name.into_owned())
            .map_err(|error| format!("Cannot read pack entry name: {error}"))?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = crate::import::extract_mrpack_override(&name) else {
            continue;
        };
        if rel.is_empty() || crate::import::check_safe_relative(rel).is_err() {
            continue;
        }
        if entry.size() > remaining_override_bytes {
            return Err("Pack overrides exceed the safe hashing budget".to_string());
        }
        let hash = sha1_of_reader(&mut entry, &mut remaining_override_bytes)?;
        let is_client =
            name.starts_with("client-overrides/") || name.starts_with("overrides-client/");
        if is_client {
            client.insert(rel.to_string(), hash);
        } else {
            base.insert(rel.to_string(), hash);
        }
    }
    base.extend(client);
    let overrides = base.keys().cloned().collect();
    Ok((index, overrides, base))
}

/// Paths an update/repair must never write or delete: the user's worlds,
/// personal media and core settings. Everything else in the instance is
/// pack-owned content the pack update may manage.
pub fn is_protected_path(rel: &str) -> bool {
    // Normalise exactly like archive destinations: collapse `.`/empty
    // components, strip trailing dots/spaces (Windows does this at open time)
    // and case-fold. Fail closed on an invalid path.
    let Some(normalised) = crate::import::destination_key(rel) else {
        return true;
    };
    const DIRS: &[&str] = &["saves", "screenshots", "logs", "crash-reports"];
    if DIRS.iter().any(|dir| {
        normalised == *dir
            || normalised
                .strip_prefix(dir)
                .is_some_and(|suffix| suffix.starts_with('/'))
    }) {
        return true;
    }
    matches!(
        normalised.as_str(),
        "options.txt"
            | "optionsof.txt"
            | "servers.dat"
            | "usernamecache.json"
            | "usercache.json"
            | "eula.txt"
    )
}

/// Lowercase loader slug for lock storage and file queries.
pub fn loader_slug(loader: &crate::instances::LoaderType) -> &'static str {
    match loader {
        crate::instances::LoaderType::Fabric => "fabric",
        crate::instances::LoaderType::Forge => "forge",
        crate::instances::LoaderType::NeoForge => "neoforge",
        crate::instances::LoaderType::Vanilla => "",
    }
}

/// Loader slug declared by a CF pack manifest's primary `modLoaders` entry
/// (`"fabric-0.15.0"` → `fabric`), `""` when absent/vanilla.
pub fn manifest_loader_slug(manifest: &serde_json::Value) -> String {
    manifest["minecraft"]["modLoaders"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|v| v["primary"].as_bool().unwrap_or(false))
                .or_else(|| arr.first())
        })
        .and_then(|v| v["id"].as_str())
        .and_then(|id| id.split('-').next())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
        .to_string()
}

/// Is this override path backed by a sidecar (i.e. pack-managed content the
/// pack may remove), as opposed to a user config file? Only content folders
/// get sidecars — configs are never deleted by an update.
pub fn override_has_sidecar(instance_mc_dir: &Path, rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    let mut parts = norm.trim_start_matches('/').splitn(2, '/');
    let (Some(top), Some(rest)) = (parts.next(), parts.next()) else {
        return false;
    };
    if !matches!(top, "mods" | "resourcepacks" | "shaderpacks") || rest.contains('/') {
        return false;
    }
    crate::instances::read_sidecar_meta(&instance_mc_dir.join(top), rest).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn manifest(entries: &[(&str, &str)]) -> serde_json::Value {
        let files: Vec<serde_json::Value> = entries
            .iter()
            .map(|(pid, fid)| {
                serde_json::json!({ "projectID": pid.parse::<u64>().unwrap(), "fileID": fid.parse::<u64>().unwrap(), "required": true })
            })
            .collect();
        serde_json::json!({
            "minecraft": { "version": "1.20.1", "modLoaders": [{ "id": "forge-47.2.0", "primary": true }] },
            "files": files,
        })
    }

    fn mrpack(entries: &[serde_json::Value]) -> serde_json::Value {
        serde_json::json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "2.0.0",
            "name": "Test Pack",
            "dependencies": { "minecraft": "1.20.1", "fabric-loader": "0.15.11" },
            "files": entries,
        })
    }

    fn mrpack_entry(pid: &str, vid: &str, path: &str) -> serde_json::Value {
        serde_json::json!({
            "path": path,
            "hashes": { "sha1": "abc" },
            "env": { "client": "required", "server": "unsupported" },
            "downloads": ["https://cdn.modrinth.com/data/x.jar"],
            "fileSize": 1,
            "project_id": pid,
            "version_id": vid,
        })
    }

    #[test]
    fn mrpack_entry_hash_prefers_sha512_and_ignores_invalid_metadata() {
        let sha1 = "a".repeat(40);
        let sha256 = "b".repeat(64);
        let sha512 = "c".repeat(128);
        let entry = serde_json::json!({
            "hashes": {
                "sha1": sha1,
                "sha256": sha256,
                "sha512": sha512.clone(),
            }
        });
        assert_eq!(mrpack_entry_hash(&entry).as_deref(), Some(sha512.as_str()));

        let empty = serde_json::json!({"hashes": {}});
        assert_eq!(mrpack_entry_hash(&empty), None);
        let bad = serde_json::json!({"hashes": {"sha512": "not-a-hash"}});
        assert_eq!(mrpack_entry_hash(&bad), None);
    }

    #[test]
    fn diff_classifies_added_updated_removed_unchanged() {
        let old = manifest(&[("1", "10"), ("2", "20"), ("3", "30")]);
        let new = manifest(&[("2", "20"), ("3", "31"), ("4", "40")]);
        let d = diff_manifests(&old, &new);
        assert_eq!(d.unchanged, vec![PackFileRef::parse_pair(2, 20)]);
        assert_eq!(d.updated, vec![PackFileRef::parse_pair(3, 31)]);
        assert_eq!(d.added, vec![PackFileRef::parse_pair(4, 40)]);
        assert_eq!(d.removed, vec![PackFileRef::parse_pair(1, 10)]);
    }

    #[test]
    fn diff_of_identical_manifests_is_empty() {
        let m = manifest(&[("1", "10"), ("2", "20")]);
        let d = diff_manifests(&m, &m);
        assert!(d.is_empty());
        assert_eq!(d.unchanged.len(), 2);
    }

    #[test]
    fn mrpack_diff_classifies_by_project_and_version() {
        let old = mrpack(&[
            mrpack_entry("p1", "v1", "mods/a.jar"),
            mrpack_entry("p2", "v2", "mods/b.jar"),
            mrpack_entry("p3", "v3", "mods/c.jar"),
        ]);
        let new = mrpack(&[
            mrpack_entry("p2", "v2", "mods/b.jar"),
            mrpack_entry("p3", "v4", "mods/c-new.jar"),
            mrpack_entry("p4", "v5", "mods/d.jar"),
        ]);
        let d = diff_mrpack_manifests(&old, &new);
        assert_eq!(
            d.unchanged,
            vec![PackFileRef {
                project_id: "p2".into(),
                file_id: "v2".into()
            }]
        );
        assert_eq!(
            d.updated,
            vec![PackFileRef {
                project_id: "p3".into(),
                file_id: "v4".into()
            }]
        );
        assert_eq!(
            d.added,
            vec![PackFileRef {
                project_id: "p4".into(),
                file_id: "v5".into()
            }]
        );
        assert_eq!(
            d.removed,
            vec![PackFileRef {
                project_id: "p1".into(),
                file_id: "v1".into()
            }]
        );
    }

    #[test]
    fn mrpack_diff_skips_server_only_files_and_keys_path_fallback() {
        let server_only = serde_json::json!({
            "path": "mods/server.jar",
            "env": { "client": "unsupported", "server": "required" },
            "project_id": "srv",
            "version_id": "v1",
        });
        let no_pid = serde_json::json!({
            "path": "mods/orphan.jar",
            "env": { "client": "required" },
            "project_id": "",
            "version_id": "v9",
        });
        let old = mrpack(&[mrpack_entry("p1", "v1", "mods/a.jar"), server_only.clone()]);
        let new = mrpack(&[mrpack_entry("p1", "v1", "mods/a.jar"), no_pid.clone()]);
        let d = diff_mrpack_manifests(&old, &new);
        // Server-only entry never counts as removed (it was never installed).
        assert!(d.removed.is_empty());
        // Path-keyed orphan shows up as added under its fallback key.
        assert_eq!(d.added.len(), 1);
        assert_eq!(d.added[0].project_id, "path:mods/orphan.jar");
        assert_eq!(d.added[0].file_id, "v9");
    }

    #[test]
    fn protected_paths_cover_worlds_and_core_settings() {
        assert!(is_protected_path("saves/world/level.dat"));
        assert!(is_protected_path("Saves/New World/session.lock"));
        assert!(is_protected_path("screenshots/shot.png"));
        assert!(is_protected_path("logs/latest.log"));
        assert!(is_protected_path("crash-reports/crash.txt"));
        assert!(is_protected_path("options.txt"));
        assert!(is_protected_path("servers.dat"));
        // Pack-owned content stays manageable.
        assert!(!is_protected_path("config/forge.toml"));
        assert!(!is_protected_path("mods/some.jar"));
        assert!(!is_protected_path("resourcepacks/pack.zip"));
    }

    #[test]
    fn loader_slugs_round_trip() {
        assert_eq!(loader_slug(&crate::instances::LoaderType::Fabric), "fabric");
        assert_eq!(
            loader_slug(&crate::instances::LoaderType::NeoForge),
            "neoforge"
        );
        assert_eq!(loader_slug(&crate::instances::LoaderType::Vanilla), "");
        let m = manifest(&[]);
        assert_eq!(manifest_loader_slug(&m), "forge");
        let empty = serde_json::json!({ "minecraft": { "version": "1.20.1" } });
        assert_eq!(manifest_loader_slug(&empty), "");
    }

    #[test]
    fn content_type_follows_top_folder() {
        assert_eq!(content_type_for_rel("mods/a.jar"), "mod");
        assert_eq!(content_type_for_rel("resourcepacks/x.zip"), "resourcepack");
        assert_eq!(content_type_for_rel("shaderpacks/x.zip"), "shader");
        assert_eq!(content_type_for_rel("config/x.toml"), "mod");
    }

    #[test]
    fn pack_zip_info_reads_manifest_and_overrides() {
        let dir = std::env::temp_dir().join(format!("packlock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("pack.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("manifest.json", opts).unwrap();
            let m = manifest(&[("5", "50")]).to_string();
            zw.write_all(m.as_bytes()).unwrap();
            zw.start_file("overrides/config/mod.toml", opts).unwrap();
            zw.write_all(b"cfg").unwrap();
            zw.start_file("overrides/options.txt", opts).unwrap();
            zw.write_all(b"fov:90").unwrap();
            zw.start_file("overrides/", opts).unwrap();
            zw.finish().unwrap();
        }
        let (m, overrides, hashes) = pack_zip_info(&zip_path).unwrap();
        assert_eq!(manifest_files(&m).get("5").map(String::as_str), Some("50"));
        assert_eq!(overrides, vec!["config/mod.toml", "options.txt"]);
        let mut unlimited = u64::MAX;
        let expected_cfg = sha1_of_reader(&mut b"cfg".as_slice(), &mut unlimited).unwrap();
        assert_eq!(
            hashes.get("config/mod.toml").map(String::as_str),
            Some(expected_cfg.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mrpack_zip_info_reads_index_and_both_override_roots() {
        let dir = std::env::temp_dir().join(format!("mrpack-info-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("pack.mrpack");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("modrinth.index.json", opts).unwrap();
            let idx = mrpack(&[mrpack_entry("p1", "v1", "mods/a.jar")]).to_string();
            zw.write_all(idx.as_bytes()).unwrap();
            zw.start_file("overrides/config/a.toml", opts).unwrap();
            zw.write_all(b"a").unwrap();
            zw.start_file("overrides-client/config/client.toml", opts)
                .unwrap();
            zw.write_all(b"c").unwrap();
            zw.start_file("overrides/config/shared.toml", opts).unwrap();
            zw.write_all(b"base").unwrap();
            zw.start_file("client-overrides/config/shared.toml", opts)
                .unwrap();
            zw.write_all(b"client").unwrap();
            zw.start_file("overrides-server/config/server.toml", opts)
                .unwrap();
            zw.write_all(b"s").unwrap();
            zw.start_file("overrides/", opts).unwrap();
            zw.finish().unwrap();
        }
        let (idx, overrides, hashes) = mrpack_zip_info(&zip_path).unwrap();
        assert_eq!(
            mrpack_manifest_map(&idx).get("p1").map(mrpack_entry_path),
            Some("mods/a.jar".to_string())
        );
        assert_eq!(
            overrides,
            vec![
                "config/a.toml".to_string(),
                "config/client.toml".to_string(),
                "config/shared.toml".to_string()
            ]
        );
        let mut unlimited = u64::MAX;
        let expected_client = sha1_of_reader(&mut b"client".as_slice(), &mut unlimited).unwrap();
        assert_eq!(
            hashes.get("config/shared.toml").map(String::as_str),
            Some(expected_client.as_str()),
            "the client layer must define the installed content hash"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_zip_info_rejects_oversized_manifest() {
        let dir =
            std::env::temp_dir().join(format!("packlock-manifest-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("pack.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(&vec![
                b' ';
                (crate::import::MAX_MANIFEST_BYTES as usize) + 1
            ])
            .unwrap();
            zw.finish().unwrap();
        }
        let err = pack_zip_info(&zip_path).unwrap_err();
        assert!(err.contains("limit"), "got: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mrpack_zip_info_rejects_oversized_index() {
        let dir = std::env::temp_dir().join(format!("mrpack-index-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("pack.mrpack");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("modrinth.index.json", opts).unwrap();
            zw.write_all(&vec![
                b' ';
                (crate::import::MAX_MANIFEST_BYTES as usize) + 1
            ])
            .unwrap();
            zw.finish().unwrap();
        }
        let err = mrpack_zip_info(&zip_path).unwrap_err();
        assert!(err.contains("limit"), "got: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_zip_info_rejects_override_bytes_over_the_operation_budget() {
        let dir = std::env::temp_dir().join(format!("packlock-hash-budget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("pack.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(manifest(&[("5", "50")]).to_string().as_bytes())
                .unwrap();
            zw.start_file("overrides/config/a.toml", opts).unwrap();
            zw.write_all(b"abc").unwrap();
            zw.start_file("overrides/config/b.toml", opts).unwrap();
            zw.write_all(b"def").unwrap();
            zw.finish().unwrap();
        }
        let err = pack_zip_info_with_override_budget(&zip_path, 5).unwrap_err();
        assert!(err.contains("hashing budget"), "got: {err}");
        let (_, overrides, hashes) = pack_zip_info_with_override_budget(&zip_path, 6).unwrap();
        assert_eq!(overrides, vec!["config/a.toml", "config/b.toml"]);
        assert_eq!(hashes.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mrpack_zip_info_rejects_override_bytes_over_the_operation_budget() {
        let dir = std::env::temp_dir().join(format!("mrpack-hash-budget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("pack.mrpack");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("modrinth.index.json", opts).unwrap();
            zw.write_all(mrpack(&[]).to_string().as_bytes()).unwrap();
            zw.start_file("overrides/config/a.toml", opts).unwrap();
            zw.write_all(b"abc").unwrap();
            zw.start_file("client-overrides/config/b.toml", opts)
                .unwrap();
            zw.write_all(b"def").unwrap();
            zw.finish().unwrap();
        }
        let err = mrpack_zip_info_with_override_budget(&zip_path, 5).unwrap_err();
        assert!(err.contains("hashing budget"), "got: {err}");
        let (_, overrides, hashes) = mrpack_zip_info_with_override_budget(&zip_path, 6).unwrap();
        assert_eq!(overrides, vec!["config/a.toml", "config/b.toml"]);
        assert_eq!(hashes.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sha1_of_reader_streams_and_charges_only_actual_bytes() {
        struct Chunked {
            data: Vec<u8>,
            pos: usize,
            reads: usize,
        }
        impl std::io::Read for Chunked {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = (self.data.len() - self.pos).min(buf.len()).min(7);
                buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                self.reads += 1;
                Ok(n)
            }
        }

        let data = vec![b'x'; 200 * 1024];
        let mut reader = Chunked {
            data: data.clone(),
            pos: 0,
            reads: 0,
        };
        let mut remaining = 300 * 1024u64;
        let hash = sha1_of_reader(&mut reader, &mut remaining).unwrap();
        assert!(reader.reads > 1, "the entry must be consumed in chunks");
        assert_eq!(remaining, 300 * 1024 - data.len() as u64);

        use sha1::Digest as _;
        let mut expected = sha1::Sha1::new();
        expected.update(&data);
        assert_eq!(hash, format!("{:x}", expected.finalize()));
    }

    #[test]
    fn lock_round_trips_through_disk_under_new_name() {
        let dir = std::env::temp_dir().join(format!("pack-lock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = PackLock {
            provider: "curseforge".into(),
            pack_project_id: "123".into(),
            pack_name: "Test Pack".into(),
            file_id: "456".into(),
            file_name: "TestPack-1.0.zip".into(),
            file_display_name: "TestPack 1.0".into(),
            channel: "release".into(),
            installed_at: "2026-10-10T00:00:00Z".into(),
            mc_version: "1.20.1".into(),
            loader: "fabric".into(),
            manifest: manifest(&[]),
            overrides: vec!["config/a.toml".into()],
            overrides_prefix: "overrides/".into(),
            override_hashes: BTreeMap::new(),
        };
        lock.write(&dir).unwrap();
        assert!(PackLock::lock_path(&dir).is_file());
        assert!(
            !dir.join(".pack-lock.json.tmp").exists(),
            "atomic write must not leave a temp file behind"
        );
        let back = PackLock::read(&dir).unwrap();
        assert_eq!(back, lock);
        assert_eq!(back.loader_filter(), Some("fabric"));
        assert!(PackLock::read(Path::new(&dir.join("nope"))).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_lock_is_read_and_migrated_on_write() {
        let dir =
            std::env::temp_dir().join(format!("pack-lock-legacy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = PackLock {
            provider: "curseforge".into(),
            pack_project_id: "1".into(),
            pack_name: "Legacy".into(),
            file_id: "2".into(),
            file_name: "l.zip".into(),
            file_display_name: "L".into(),
            channel: "release".into(),
            installed_at: "2026-10-10T00:00:00Z".into(),
            mc_version: "1.20.1".into(),
            loader: String::new(),
            manifest: manifest(&[]),
            overrides: vec![],
            overrides_prefix: String::new(),
            override_hashes: BTreeMap::new(),
        };
        std::fs::write(
            PackLock::legacy_lock_path(&dir),
            serde_json::to_string_pretty(&lock).unwrap(),
        )
        .unwrap();
        // Readable under the old file name.
        let back = PackLock::read(&dir).unwrap();
        assert_eq!(back, lock);
        assert_eq!(back.loader_filter(), None);
        // First write migrates to the new name and drops the legacy file.
        back.write(&dir).unwrap();
        assert!(PackLock::lock_path(&dir).is_file());
        assert!(!PackLock::legacy_lock_path(&dir).exists());
        assert_eq!(PackLock::read(&dir).unwrap(), lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protected_paths_use_windows_normalisation() {
        assert!(is_protected_path("saves/world/level.dat"));
        assert!(is_protected_path("./saves/world/level.dat"));
        assert!(is_protected_path("saves./world/level.dat"));
        assert!(is_protected_path("saves"));
        assert!(is_protected_path("saves."));
        assert!(is_protected_path("saves\\world\\level.dat"));
        assert!(is_protected_path("options.txt"));
        assert!(is_protected_path("./options.txt"));
        assert!(is_protected_path("options.txt."));
        assert!(is_protected_path("options.txt "));
        assert!(is_protected_path("OPTIONS.TXT"));
        assert!(is_protected_path("servers.dat"));
        assert!(is_protected_path("screenshots/shot.png"));
        assert!(!is_protected_path("config/example.toml"));
        assert!(!is_protected_path("mods/example.jar"));
        assert!(!is_protected_path("saves_backup/world/level.dat"));
    }

    #[test]
    fn protected_paths_fail_closed_on_windows_trailing_forms() {
        // `.. `, `...` and `. ` resolve differently once Win32 strips trailing
        // dots/spaces, so a protected-file lookup must fail closed rather than
        // return an alias that looks unrelated to the raw string.
        for path in [
            ".. ",
            "saves/../options.txt",
            "saves\\.. \\options.txt",
            "options.txt... ",
            "servers.dat.",
            "screenshots.../shot.png",
            "logs/.. /latest.log",
        ] {
            assert!(
                is_protected_path(path),
                "ambiguous Windows path must be treated as protected: {path:?}"
            );
        }
        assert!(is_protected_path("saves/.. /world/level.dat"));
        assert!(is_protected_path("saves."));
        assert!(is_protected_path("screenshots "));
    }
}

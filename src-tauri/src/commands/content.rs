//! Content-architecture commands (stage 3): the async dependency-graph
//! worklist that feeds the pure resolver in [`crate::content`], and batch
//! compatibility classification replacing the old per-mod frontend polling.

use crate::commands::instances::validate_instance_name;
use crate::compatibility::{analyze_installed_mods, analyze_planned_mods, CompatibilityReport};
use crate::config::AppConfig;
use crate::content::{
    self, DepEdge, GraphInput, InstalledContent, InstalledProject, PlanFile, ProjectKey,
    ProjectNameEntry, Resolution, UnresolvedItem, VersionNode, DEP_EMBEDDED, DEP_INCOMPATIBLE,
    DEP_OPTIONAL, DEP_REQUIRED,
};
use crate::instances;
use crate::modrinth;
use crate::AppState;
use sha2::Digest;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use tauri::State;

/// Analyze one instance from its current installed-file and cached metadata snapshot.
fn analyze_instance_compatibility(
    config: &AppConfig,
    instance_name: &str,
) -> Result<CompatibilityReport, String> {
    validate_instance_name(instance_name)?;
    let instances_dir = config.instances_dir();
    let instance = instances::get_instance(&instances_dir, instance_name)
        .map_err(|error| error.to_string())?;
    let mods_dir = instance.mods_dir(&instances_dir);
    match std::fs::metadata(&mods_dir) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!(
                "Mods path is not a directory: {}",
                mods_dir.display()
            ));
        }
        Ok(_) => {
            let entries = std::fs::read_dir(&mods_dir).map_err(|error| error.to_string())?;
            for entry in entries {
                entry.map_err(|error| error.to_string())?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let installed = content::list_installed(&mods_dir, "mod");
    let metadata = crate::commands::mods::get_mod_metadata_read_only(config, instance_name)
        .map_err(|error| error.to_string())?;
    Ok(analyze_installed_mods(&instance, &installed, &metadata))
}

/// Hash the exact enabled and disabled JAR bytes used by installation review.
/// Filenames and contents both participate so replacements and renames invalidate it.
pub fn mod_snapshot_fingerprint(mods_dir: &std::path::Path) -> Result<String, String> {
    let entries = mod_snapshot_entries(mods_dir)?;
    mod_snapshot_entries_fingerprint(&entries)
}

pub(crate) fn mod_snapshot_entries(
    mods_dir: &std::path::Path,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut entries = std::collections::BTreeMap::new();
    match std::fs::read_dir(mods_dir) {
        Ok(dir) => {
            for item in dir {
                let item = item.map_err(|e| e.to_string())?;
                let path = item.path();
                let name = item.file_name().to_string_lossy().into_owned();
                if !(name.ends_with(".jar") || name.ends_with(".jar.disabled")) {
                    continue;
                }
                let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                if !meta.is_file() || meta.file_type().is_symlink() {
                    return Err(format!("Mod snapshot contains a non-regular file: {name}"));
                }
                let digest = crate::download::hash_file_sha256(&path).map_err(|e| e.to_string())?;
                entries.insert(name, digest);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    Ok(entries)
}

pub(crate) fn mod_snapshot_entries_fingerprint(
    entries: &std::collections::BTreeMap<String, String>,
) -> Result<String, String> {
    let canonical = serde_json::to_vec(&entries).map_err(|e| e.to_string())?;
    Ok(hex::encode(sha2::Sha256::digest(canonical)))
}

/// Refuse to advance an install batch when the instance changed outside the
/// batch since its last accepted snapshot. The caller refreshes the expected
/// value after each successful file installed by that same batch.
pub(crate) fn verify_install_batch_snapshot(
    mods_dir: &std::path::Path,
    expected: &str,
) -> Result<String, String> {
    let actual = mod_snapshot_fingerprint(mods_dir)?;
    if actual != expected {
        return Err(
            "Installed mods changed after compatibility review; review the install again".into(),
        );
    }
    Ok(actual)
}

pub(crate) fn advance_install_batch_snapshot(
    previous: &std::collections::BTreeMap<String, String>,
    actual: &std::collections::BTreeMap<String, String>,
    installed_mod: Option<(&str, &str, Option<&str>)>,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut expected = previous.clone();
    if let Some((file_name, sha256, replaced_file)) = installed_mod {
        if let Some(replaced_file) = replaced_file {
            remove_mod_enabled_disabled_pair(&mut expected, replaced_file);
        }
        let destination_existed = previous.contains_key(file_name);
        expected.remove(file_name);
        // The transaction parks the destination's disabled twin only when
        // the destination itself exists (that is the condition used before
        // calling stash_old_content_files). Preserve an orphan twin otherwise.
        if destination_existed {
            remove_mod_enabled_disabled_twin(&mut expected, file_name);
        }
        expected.insert(file_name.to_string(), sha256.to_string());
    }
    if &expected != actual {
        return Err(
            "Installed mods changed after compatibility review; review the install again".into(),
        );
    }
    Ok(expected)
}

fn remove_mod_enabled_disabled_pair(
    entries: &mut std::collections::BTreeMap<String, String>,
    name: &str,
) {
    entries.remove(name);
    remove_mod_enabled_disabled_twin(entries, name);
}

fn remove_mod_enabled_disabled_twin(
    entries: &mut std::collections::BTreeMap<String, String>,
    name: &str,
) {
    let twin = if let Some(enabled) = name.strip_suffix(".disabled") {
        enabled.to_string()
    } else if name.ends_with(".jar") {
        format!("{name}.disabled")
    } else {
        return;
    };
    entries.remove(&twin);
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallCompatibilityReport {
    pub report: CompatibilityReport,
    pub snapshot_fingerprint: String,
    pub candidate_metadata_warnings: Vec<CandidateMetadataWarning>,
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CandidateMetadataIssue {
    InvalidPlanMetadata,
    ProviderLookupFailed,
    CandidateUnavailable,
    InvalidChecksum,
    DownloadOrChecksumFailed,
    CacheUnavailable,
    CachePublishFailed,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateMetadataWarning {
    pub candidate_name: String,
    pub issue: CandidateMetadataIssue,
}

/// Analyze the complete resolver-produced install plan before touching the
/// instance. Candidate archives are kept in a SHA-1-addressed cache outside
/// the instance and parsed by the installed-mod parser.
#[tauri::command]
pub async fn cmd_analyze_install_compatibility(
    state: State<'_, AppState>,
    instance_name: String,
    candidates: Vec<content::PlanItem>,
) -> Result<InstallCompatibilityReport, String> {
    validate_instance_name(&instance_name)?;
    if candidates.is_empty() || candidates.len() > 128 {
        return Err("Invalid compatibility candidate batch size".to_string());
    }
    let config = state.config.lock().map_err(|e| e.to_string())?.clone();
    let cache_dir = config.data_dir.join("compatibility-candidates");
    let cache_available = ensure_candidate_cache_dir(&config.data_dir, &cache_dir).is_ok();
    let curseforge_api_key = config.curseforge_api_key.clone();
    let mut materialized = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let usable_path = if cache_available {
            materialize_candidate_metadata(&candidate, &cache_dir, &curseforge_api_key).await
        } else {
            Err(CandidateMetadataIssue::CacheUnavailable)
        };
        materialized.push((candidate, usable_path));
    }
    tokio::task::spawn_blocking(move || {
        analyze_install_candidates(&config, &instance_name, materialized)
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn materialize_candidate_metadata(
    candidate: &content::PlanItem,
    cache_dir: &std::path::Path,
    curseforge_api_key: &str,
) -> Result<PathBuf, CandidateMetadataIssue> {
    if candidate.provider == "curseforge" {
        let project_id = candidate
            .project_id
            .parse::<u64>()
            .map_err(|_| CandidateMetadataIssue::InvalidPlanMetadata)?;
        let file_id = candidate
            .file
            .file_id
            .as_deref()
            .ok_or(CandidateMetadataIssue::InvalidPlanMetadata)?
            .parse::<u64>()
            .map_err(|_| CandidateMetadataIssue::InvalidPlanMetadata)?;
        crate::content_install::ensure_api_key(curseforge_api_key)
            .map_err(|_| CandidateMetadataIssue::ProviderLookupFailed)?;
        let response = crate::curseforge::get_files_by_ids(&[file_id], curseforge_api_key)
            .await
            .map_err(|_| CandidateMetadataIssue::ProviderLookupFailed)?;
        let file = response
            .into_iter()
            .find(|file| {
                file.id == file_id && file.mod_id == project_id && file.is_available != Some(false)
            })
            .ok_or(CandidateMetadataIssue::CandidateUnavailable)?;
        let sha1 = file
            .sha1_hash()
            .ok_or(CandidateMetadataIssue::InvalidChecksum)?;
        if !candidate
            .file
            .sha1
            .as_deref()
            .is_some_and(|expected| expected.eq_ignore_ascii_case(sha1))
            || !crate::download::is_valid_asset_hash(sha1)
        {
            return Err(CandidateMetadataIssue::InvalidChecksum);
        }
        let path = candidate_cache_path(cache_dir, sha1)
            .map_err(|_| CandidateMetadataIssue::CacheUnavailable)?;
        if cached_candidate_is_valid(cache_dir, &path, sha1) {
            return Ok(path);
        }
        let staging = CandidateCacheStage::create(cache_dir)
            .map_err(|_| CandidateMetadataIssue::CacheUnavailable)?;
        let staged_jar = staging.path.join("candidate.jar");
        let hash = crate::integrity::HashSpec::from_sha1(sha1)
            .ok()
            .flatten()
            .ok_or(CandidateMetadataIssue::InvalidChecksum)?;
        crate::curseforge::download_cf_native(
            project_id,
            file_id,
            &file.file_name,
            &hash,
            Some(file.file_length),
            &staged_jar,
            curseforge_api_key,
        )
        .await
        .map_err(|_| CandidateMetadataIssue::DownloadOrChecksumFailed)?;
        return publish_candidate_cache_file(cache_dir, &path, &staged_jar, sha1)
            .ok_or(CandidateMetadataIssue::CachePublishFailed);
    }
    let sha1 = candidate
        .file
        .sha1
        .as_deref()
        .ok_or(CandidateMetadataIssue::InvalidPlanMetadata)?;
    if !crate::download::is_valid_asset_hash(sha1) || candidate.file.url.is_empty() {
        return Err(CandidateMetadataIssue::InvalidPlanMetadata);
    }
    let path = candidate_cache_path(cache_dir, sha1)
        .map_err(|_| CandidateMetadataIssue::CacheUnavailable)?;
    if cached_candidate_is_valid(cache_dir, &path, sha1) {
        return Ok(path);
    }
    let staging = CandidateCacheStage::create(cache_dir)
        .map_err(|_| CandidateMetadataIssue::CacheUnavailable)?;
    let staged_jar = staging.path.join("candidate.jar");
    let hash = crate::integrity::HashSpec::from_sha1(sha1)
        .ok()
        .flatten()
        .ok_or(CandidateMetadataIssue::InvalidChecksum)?;
    crate::download::download_file_verified(&candidate.file.url, &staged_jar, &hash)
        .await
        .map_err(|_| CandidateMetadataIssue::DownloadOrChecksumFailed)?;
    publish_candidate_cache_file(cache_dir, &path, &staged_jar, sha1)
        .ok_or(CandidateMetadataIssue::CachePublishFailed)
}

fn ensure_candidate_cache_dir(data_dir: &Path, cache_dir: &Path) -> std::io::Result<()> {
    crate::import::ensure_no_reparse_points(data_dir, cache_dir)?;
    std::fs::create_dir_all(cache_dir)?;
    crate::import::ensure_no_reparse_points(data_dir, cache_dir)?;
    let metadata = std::fs::symlink_metadata(cache_dir)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Compatibility candidate cache is not a real directory",
        ));
    }
    Ok(())
}

fn candidate_cache_path(cache_dir: &Path, sha1: &str) -> std::io::Result<PathBuf> {
    if !crate::download::is_valid_asset_hash(sha1) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Invalid candidate SHA-1",
        ));
    }
    let path = cache_dir.join(format!("{}.jar", sha1.to_ascii_lowercase()));
    crate::import::ensure_no_reparse_points(cache_dir, &path)?;
    Ok(path)
}

fn cached_candidate_is_valid(cache_dir: &Path, path: &Path, sha1: &str) -> bool {
    if crate::import::ensure_no_reparse_points(cache_dir, path).is_err() {
        return false;
    }
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    metadata.is_file()
        && !metadata.file_type().is_symlink()
        && crate::download::verify_sha1(path, sha1).unwrap_or(false)
}

struct CandidateCacheStage {
    path: PathBuf,
}

impl CandidateCacheStage {
    fn create(cache_dir: &Path) -> std::io::Result<Self> {
        for _ in 0..8 {
            let path = cache_dir.join(format!(".candidate-{}", uuid::Uuid::new_v4()));
            match std::fs::create_dir(&path) {
                Ok(()) => {
                    crate::import::ensure_no_reparse_points(cache_dir, &path)?;
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Could not allocate a unique compatibility candidate staging directory",
        ))
    }
}

impl Drop for CandidateCacheStage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn publish_candidate_cache_file(
    cache_dir: &Path,
    destination: &Path,
    staged_jar: &Path,
    sha1: &str,
) -> Option<PathBuf> {
    if !cached_candidate_is_valid(cache_dir, staged_jar, sha1) {
        return None;
    }
    crate::import::ensure_no_reparse_points(cache_dir, destination).ok()?;
    match std::fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            if crate::download::verify_sha1(destination, sha1).unwrap_or(false) {
                return Some(destination.to_path_buf());
            }
            std::fs::remove_file(destination).ok()?;
        }
        Ok(_) => return None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    std::fs::rename(staged_jar, destination).ok()?;
    Some(destination.to_path_buf())
}

fn analyze_install_candidates(
    config: &AppConfig,
    instance_name: &str,
    candidates: Vec<(content::PlanItem, Result<PathBuf, CandidateMetadataIssue>)>,
) -> Result<InstallCompatibilityReport, String> {
    let instances_dir = config.instances_dir();
    let instance =
        instances::get_instance(&instances_dir, instance_name).map_err(|e| e.to_string())?;
    let mods_dir = instance.mods_dir(&instances_dir);
    let before = mod_snapshot_fingerprint(&mods_dir)?;
    let installed = content::list_installed(&mods_dir, "mod");
    // A local parser/cache failure must lower report completeness rather than
    // prevent the user from seeing an explicit unknown result. The analyzer
    // emits unknown findings for every installed file without metadata.
    let installed_metadata =
        crate::commands::mods::get_mod_metadata_read_only(config, instance_name)
            .unwrap_or_default();
    let mut parsed = Vec::with_capacity(candidates.len());
    let mut candidate_metadata_warnings = Vec::new();
    for (candidate, cached_result) in candidates {
        let provider = match candidate.provider.as_str() {
            "modrinth" | "curseforge" => candidate.provider.as_str(),
            _ => "modrinth",
        };
        let file = InstalledContent {
            filename: format!("planned:{}:{}", provider, candidate.project_id),
            content_type: "mod".to_string(),
            provider: provider.to_string(),
            project_id: Some(candidate.project_id.clone()),
            version_id: Some(candidate.version_id.clone()),
            file_id: candidate.file.file_id.clone(),
            project_name: Some(candidate.name.clone()),
            version_number: Some(candidate.version_label.clone()),
            hash: candidate.file.sha1.clone(),
            enabled: true,
            installed_at: None,
        };
        let metadata = cached_result.as_ref().ok().map(|path| {
            crate::commands::mods::parse_candidate_mod_metadata(
                path,
                &format!("planned:{}:{}", provider, candidate.project_id),
                provider,
                &candidate.project_id,
                &instance,
            )
        });
        if let Err(issue) = cached_result {
            candidate_metadata_warnings.push(CandidateMetadataWarning {
                candidate_name: candidate.name.clone(),
                issue,
            });
        }
        parsed.push((
            file,
            metadata.unwrap_or_else(|| crate::commands::mods::ModMetadata {
                filename: format!("planned:{}:{}", provider, candidate.project_id),
                name: candidate.name,
                version: candidate.version_label,
                mod_id: None,
                authors: vec![],
                homepage: None,
                provider: provider.to_string(),
                loaders: vec![],
                version_known: false,
                enabled: true,
                file_size: 0,
                icon: None,
                slug: None,
                project_id: Some(candidate.project_id),
                slug_verified: true,
                mod_entries: vec![],
                metadata_complete: false,
            }),
        ));
    }
    let report = analyze_planned_mods(&instance, &installed, &installed_metadata, &parsed);
    let after = mod_snapshot_fingerprint(&mods_dir)?;
    if before != after {
        return Err(
            "Installed mods changed during compatibility analysis; analyze again".to_string(),
        );
    }
    Ok(InstallCompatibilityReport {
        report,
        snapshot_fingerprint: before,
        candidate_metadata_warnings,
    })
}

/// Analyze installed mods locally using cached JAR metadata. This is separate
/// from the provider catalog check and never performs a network request.
#[tauri::command]
pub async fn cmd_analyze_instance_mod_compatibility(
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<CompatibilityReport, String> {
    validate_instance_name(&instance_name)?;
    let config = state
        .config
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    tokio::task::spawn_blocking(move || analyze_instance_compatibility(&config, &instance_name))
        .await
        .map_err(|error| error.to_string())?
}

/// Content folders a content command may touch (mirrors the frontend maps).
const ALLOWED_SUBFOLDERS: &[&str] = &["mods", "resourcepacks", "shaderpacks"];

/// Resolve and validate the instance content directory for a command.
/// Returns the directory and the normalized subfolder name. The config lock
/// is dropped before returning, so callers may `.await` safely.
fn content_dir(
    state: &AppState,
    instance_name: &str,
    subfolder: &str,
) -> Result<(PathBuf, String), String> {
    validate_instance_name(instance_name)?;
    let sub = subfolder
        .trim_matches('/')
        .trim_matches('\\')
        .to_ascii_lowercase();
    if !ALLOWED_SUBFOLDERS.contains(&sub.as_str()) {
        return Err(format!("Subfolder '{}' is not allowed.", subfolder));
    }
    let config = state.config.lock().map_err(|e| e.to_string())?;
    let instance = instances::get_instance(&config.instances_dir(), instance_name)
        .map_err(|e| e.to_string())?;
    Ok((
        instance.minecraft_dir(&config.instances_dir()).join(&sub),
        sub,
    ))
}

/// Modrinth ids are short base58 strings; reject anything else so a crafted
/// id can never be interpolated into an API URL.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

// ==================== Phase 1: the network worklist ====================

/// Fetches root versions, walks `required` dependency edges breadth-first and
/// collects everything [`content::build_resolution`] needs: nodes, project
/// titles and phase-1 unresolved reports. Fetch failures on dependencies are
/// NOT reported here — the resolver detects the missing node on its edge and
/// reports it with full source context (and richer phase-1 reasons win the
/// dedup because they are seeded first).
///
/// Both providers run through the same worklist: Modrinth versions use raw
/// version ids, while CurseForge concrete versions use
/// `cf:{project_id}:{file_id}` (a CF file, not a Modrinth version — never
/// passed to the Modrinth API). Project-only waiters and project metadata are
/// keyed by [`ProjectKey`], so the same numeric id can exist in both catalogs.
/// CurseForge dependency edges are always provider-pure, so a CF node's
/// dependencies resolve against CF and vice versa.
/// A concrete (pinned) required dependency only satisfies the edge when the
/// exact version is installed. Any other installed version must be fetched so
/// the resolver can replace it (or report a conflict).
fn pinned_dependency_needs_fetch(installed_version: Option<&str>, required: &str) -> bool {
    installed_version != Some(required)
}

struct GraphFetcher {
    mc_version: Option<String>,
    loader: Option<String>,
    installed_pids: HashSet<ProjectKey>,
    /// Installed version per project, when the sidecar exposes one. A pinned
    /// required dependency is only skipped when this exact version is present;
    /// otherwise the pinned node must be fetched so the resolver can replace
    /// the installed one (or surface a conflict).
    installed_versions: HashMap<ProjectKey, String>,
    roots: HashSet<String>,
    nodes: HashMap<String, VersionNode>,
    /// Full project identity → (title, icon) for every project the graph
    /// mentions, including optional/incompatible targets without a node.
    projects: HashMap<ProjectKey, (String, Option<String>)>,
    /// Project-only required edges still awaiting a version choice; filled in
    /// only when no node for the project exists (a pin elsewhere already
    /// resolved it otherwise). Keyed by provider + project id.
    need_resolve: HashSet<ProjectKey>,
    unresolved: Vec<UnresolvedItem>,
    attempted: HashSet<String>,
    queued: HashSet<String>,
    /// CurseForge API key (empty when unconfigured — CF metadata calls then
    /// fail soft and CDN-only downloads still work later).
    cf_key: String,
    /// `file_id` → file metadata fetched while resolving CF entries.
    cf_files: HashMap<u64, crate::curseforge::CfFile>,
}

impl GraphFetcher {
    fn new(
        root_version_ids: &[String],
        mc_version: Option<String>,
        loader: Option<String>,
        installed_pids: HashSet<ProjectKey>,
        installed_versions: HashMap<ProjectKey, String>,
        cf_key: String,
    ) -> Self {
        Self {
            mc_version,
            loader,
            installed_pids,
            installed_versions,
            roots: root_version_ids.iter().cloned().collect(),
            nodes: HashMap::new(),
            projects: HashMap::new(),
            need_resolve: HashSet::new(),
            unresolved: Vec::new(),
            attempted: HashSet::new(),
            queued: HashSet::new(),
            cf_key,
            cf_files: HashMap::new(),
        }
    }

    async fn ensure_project(&mut self, key: &ProjectKey) {
        if self.projects.contains_key(key) {
            return;
        }
        let pid = key.project_id();
        let meta = if key.provider() == "curseforge" {
            match crate::curseforge::get_mod(pid.parse().unwrap_or(0), &self.cf_key).await {
                Ok(p) => {
                    let url = p
                        .logo
                        .as_ref()
                        .and_then(|l| l.best_url())
                        .map(|u| u.to_string());
                    (p.name, url)
                }
                Err(_) => (pid.to_string(), None),
            }
        } else {
            match modrinth::get_project(pid).await {
                Ok(p) => (p.title, p.icon_url),
                // A dead project lookup must not sink the whole resolution.
                Err(_) => (pid.to_string(), None),
            }
        };
        self.projects.insert(key.clone(), meta);
    }

    fn project_name(&self, key: &ProjectKey) -> String {
        self.projects
            .get(key)
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| key.project_id().to_string())
    }

    /// Cached project titles in the transport shape consumed by `GraphInput`.
    fn graph_project_names(&self) -> Vec<ProjectNameEntry> {
        self.projects
            .iter()
            .map(|(key, (title, _))| ProjectNameEntry {
                provider: key.provider().to_string(),
                project_id: key.project_id().to_string(),
                name: title.clone(),
            })
            .collect()
    }

    fn enqueue(&mut self, queue: &mut VecDeque<String>, vid: &str) {
        if self.queued.insert(vid.to_string()) {
            queue.push_back(vid.to_string());
        }
    }

    /// Resolve one structured `cf:{project_id}:{file_id}` entry into a node.
    /// Concrete CF files are known by id — only metadata needs fetching.
    /// Root failures abort the resolution like Modrinth root failures do;
    /// dependency failures are left for the resolver to report on the edge.
    async fn process_cf_version(
        &mut self,
        vid: &str,
        queue: &mut VecDeque<String>,
    ) -> Result<(), String> {
        let _ = queue;
        let vid = vid.to_string();
        let raw = &vid[3..];
        let mut parts = raw.splitn(2, ':');
        let (Some(pid_str), Some(fid_str)) = (parts.next(), parts.next()) else {
            return Ok(());
        };
        let (Ok(pid), Ok(fid)) = (pid_str.parse::<u64>(), fid_str.parse::<u64>()) else {
            return Ok(());
        };
        let is_root = self.roots.contains(&vid);
        let file = match self.cf_files.get(&fid) {
            Some(f) => Some(f.clone()),
            None => match crate::curseforge::get_mod_file(pid, fid, &self.cf_key).await {
                Ok(f) => {
                    self.cf_files.insert(fid, f.clone());
                    Some(f)
                }
                Err(e) => {
                    if is_root {
                        return Err(format!("Failed to resolve CurseForge file {}: {}", vid, e));
                    }
                    return Ok(());
                }
            },
        };
        let Some(cf_file) = file else { return Ok(()) };

        let project_key = ProjectKey::new("curseforge", pid_str);
        self.ensure_project(&project_key).await;
        let (name, icon) = self
            .projects
            .get(&project_key)
            .cloned()
            .unwrap_or_else(|| (pid_str.to_string(), None));

        let plan_file = PlanFile {
            // Empty: the CF chain (signed URL → CDN mirrors) is resolved at
            // download time from (project_id, file_id).
            url: String::new(),
            filename: cf_file.file_name.clone(),
            sha1: cf_file.sha1_hash().map(|s| s.to_string()),
            file_id: Some(fid.to_string()),
        };

        let mut deps: Vec<DepEdge> = Vec::new();
        for d in &cf_file.dependencies {
            let Some(kind) = content::normalize_cf_dep_type(d.relation_type) else {
                continue;
            };
            let dep_pid = d.mod_id.to_string();
            let dep_key = ProjectKey::new("curseforge", dep_pid.as_str());
            if kind == DEP_REQUIRED && !self.installed_pids.contains(&dep_key) {
                // Choice deferred to the resolve cycle (newest CF file for
                // this instance's MC/loader).
                self.need_resolve.insert(dep_key);
            } else if kind != DEP_REQUIRED {
                // Titles for optional entries and conflict messages.
                self.ensure_project(&dep_key).await;
            }
            deps.push(DepEdge {
                source_version_id: vid.clone(),
                dep_type: kind.to_string(),
                project_id: Some(dep_pid),
                version_id: None,
            });
        }

        self.nodes.insert(
            vid.clone(),
            VersionNode {
                version_id: vid.clone(),
                project_id: pid_str.to_string(),
                name,
                version_label: cf_file.display_name.clone(),
                icon_url: icon,
                file: plan_file,
                deps,
                provider: "curseforge".to_string(),
            },
        );
        Ok(())
    }

    async fn run(mut self, root_version_ids: &[String]) -> Result<GraphInput, String> {
        let mut queue: VecDeque<String> = VecDeque::new();
        for vid in root_version_ids {
            self.enqueue(&mut queue, vid);
        }

        loop {
            while let Some(vid) = queue.pop_front() {
                if !self.attempted.insert(vid.clone()) {
                    continue;
                }
                if vid.starts_with("cf:") {
                    self.process_cf_version(&vid, &mut queue).await?;
                    continue;
                }
                let version = match modrinth::get_version_by_id(&vid).await {
                    Ok(v) => v,
                    Err(e) => {
                        // A root the user picked must resolve; dependency
                        // failures surface later, on their edges.
                        if self.roots.contains(&vid) {
                            return Err(format!("Failed to resolve version {}: {}", vid, e));
                        }
                        continue;
                    }
                };
                let file = version
                    .files
                    .iter()
                    .find(|f| f.primary)
                    .or_else(|| version.files.first())
                    .map(|f| PlanFile {
                        url: f.url.clone(),
                        filename: f.filename.clone(),
                        sha1: f.hashes.get("sha1").cloned(),
                        file_id: None,
                    });
                let Some(file) = file else {
                    if self.roots.contains(&vid) {
                        return Err(format!("Version {} has no downloadable file", vid));
                    }
                    continue;
                };

                let project_key = ProjectKey::new("modrinth", version.project_id.as_str());
                self.ensure_project(&project_key).await;
                let (name, icon) = self
                    .projects
                    .get(&project_key)
                    .cloned()
                    .unwrap_or_else(|| (version.project_id.clone(), None));

                let mut deps: Vec<DepEdge> = Vec::new();
                for d in &version.dependencies {
                    let kind = content::normalize_dep_type(&d.dependency_type);
                    if kind == DEP_EMBEDDED {
                        continue;
                    }
                    match kind {
                        DEP_REQUIRED => match (&d.version_id, &d.project_id) {
                            // Explicit pin: fetch that exact version.
                            (Some(dep_vid), pid) => {
                                let known_pid = pid.clone().or_else(|| {
                                    self.nodes.get(dep_vid).map(|n| n.project_id.clone())
                                });
                                deps.push(DepEdge {
                                    source_version_id: vid.clone(),
                                    dep_type: DEP_REQUIRED.to_string(),
                                    project_id: known_pid.clone(),
                                    version_id: Some(dep_vid.clone()),
                                });
                                if let Some(p) = &known_pid {
                                    let dep_key = ProjectKey::new("modrinth", p.as_str());
                                    // Skip only when the exact pinned version
                                    // is installed. An older/other installed
                                    // version must be fetched and planned.
                                    if !pinned_dependency_needs_fetch(
                                        self.installed_versions.get(&dep_key).map(String::as_str),
                                        dep_vid,
                                    ) {
                                        continue;
                                    }
                                }
                                self.enqueue(&mut queue, dep_vid);
                            }
                            // Project-only: defer the choice until every pin
                            // is fetched (order-independent).
                            (None, Some(dep_pid)) => {
                                deps.push(DepEdge {
                                    source_version_id: vid.clone(),
                                    dep_type: DEP_REQUIRED.to_string(),
                                    project_id: Some(dep_pid.clone()),
                                    version_id: None,
                                });
                                let dep_key = ProjectKey::new("modrinth", dep_pid.as_str());
                                if !self.installed_pids.contains(&dep_key) {
                                    self.need_resolve.insert(dep_key);
                                }
                            }
                            (None, None) => {}
                        },
                        DEP_OPTIONAL => {
                            if let Some(pid) = &d.project_id {
                                // Title so the UI can name the optional entry.
                                self.ensure_project(&ProjectKey::new("modrinth", pid.as_str()))
                                    .await;
                            }
                            deps.push(DepEdge {
                                source_version_id: vid.clone(),
                                dep_type: DEP_OPTIONAL.to_string(),
                                project_id: d.project_id.clone(),
                                version_id: d.version_id.clone(),
                            });
                        }
                        _ => {
                            // incompatible: title for the conflict message.
                            if let Some(pid) = &d.project_id {
                                self.ensure_project(&ProjectKey::new("modrinth", pid.as_str()))
                                    .await;
                            }
                            deps.push(DepEdge {
                                source_version_id: vid.clone(),
                                dep_type: DEP_INCOMPATIBLE.to_string(),
                                project_id: d.project_id.clone(),
                                version_id: d.version_id.clone(),
                            });
                        }
                    }
                }

                self.nodes.insert(
                    vid.clone(),
                    VersionNode {
                        version_id: vid,
                        project_id: version.project_id.clone(),
                        name,
                        version_label: version.version_number.clone(),
                        icon_url: icon,
                        file,
                        deps,
                        provider: "modrinth".to_string(),
                    },
                );
            }

            // Queue drained: resolve deferred project-only references whose
            // project already has no node (pins are all known now).
            if self.need_resolve.is_empty() {
                break;
            }
            let pending: Vec<ProjectKey> =
                std::mem::take(&mut self.need_resolve).into_iter().collect();
            for key in pending {
                if self.installed_pids.contains(&key)
                    || self
                        .nodes
                        .values()
                        .any(|n| ProjectKey::new(&n.provider, n.project_id.as_str()) == key)
                {
                    continue;
                }
                if key.provider() == "curseforge" {
                    let pid = key.project_id().to_string();
                    let pid_num: u64 = match pid.parse() {
                        Ok(n) => n,
                        Err(_) => continue,
                    };
                    match crate::curseforge::get_mod_files(
                        pid_num,
                        self.mc_version.as_deref(),
                        self.loader.as_deref(),
                        0,
                        &self.cf_key,
                    )
                    .await
                    {
                        // The list comes sorted newest-first with unavailable
                        // files filtered — take the newest release.
                        Ok(resp) if !resp.data.is_empty() => {
                            let file = resp.data[0].clone();
                            self.cf_files.insert(file.id, file);
                            let vid = format!("cf:{}:{}", pid, resp.data[0].id);
                            self.enqueue(&mut queue, &vid);
                        }
                        Ok(_) => {
                            self.ensure_project(&key).await;
                            let source = self.project_source_for(&key);
                            self.unresolved.push(UnresolvedItem {
                                provider: key.provider().to_string(),
                                project_id: pid.clone(),
                                project_name: self.project_name(&key),
                                source_provider: source.0.provider().to_string(),
                                source_project_id: source.0.project_id().to_string(),
                                source_name: source.1,
                                reason: "no_compatible_version".to_string(),
                            });
                        }
                        Err(_) => {
                            self.ensure_project(&key).await;
                            let source = self.project_source_for(&key);
                            self.unresolved.push(UnresolvedItem {
                                provider: key.provider().to_string(),
                                project_id: pid.clone(),
                                project_name: self.project_name(&key),
                                source_provider: source.0.provider().to_string(),
                                source_project_id: source.0.project_id().to_string(),
                                source_name: source.1,
                                reason: "unavailable".to_string(),
                            });
                        }
                    }
                    continue;
                }
                match modrinth::get_versions(
                    key.project_id(),
                    self.mc_version.as_deref(),
                    self.loader.as_deref(),
                )
                .await
                {
                    Ok(vs) if !vs.is_empty() => {
                        let vid = vs[0].id.clone();
                        self.enqueue(&mut queue, &vid);
                    }
                    Ok(_) => {
                        // No version for this (MC, loader) — reported with a
                        // real project title for the warning panel.
                        self.ensure_project(&key).await;
                        let source = self.project_source_for(&key);
                        self.unresolved.push(UnresolvedItem {
                            provider: key.provider().to_string(),
                            project_id: key.project_id().to_string(),
                            project_name: self.project_name(&key),
                            source_provider: source.0.provider().to_string(),
                            source_project_id: source.0.project_id().to_string(),
                            source_name: source.1,
                            reason: "no_compatible_version".to_string(),
                        });
                    }
                    Err(_) => {
                        self.ensure_project(&key).await;
                        let source = self.project_source_for(&key);
                        self.unresolved.push(UnresolvedItem {
                            provider: key.provider().to_string(),
                            project_id: key.project_id().to_string(),
                            project_name: self.project_name(&key),
                            source_provider: source.0.provider().to_string(),
                            source_project_id: source.0.project_id().to_string(),
                            source_name: source.1,
                            reason: "unavailable".to_string(),
                        });
                    }
                }
            }
        }

        // Back-fill project_id for all DepEdges where target version node is known
        let vid_to_pid: std::collections::HashMap<String, String> = self
            .nodes
            .iter()
            .map(|(vid, node)| (vid.clone(), node.project_id.clone()))
            .collect();

        for node in self.nodes.values_mut() {
            for dep in &mut node.deps {
                if dep.project_id.is_none() {
                    if let Some(vid) = &dep.version_id {
                        if let Some(pid) = vid_to_pid.get(vid) {
                            dep.project_id = Some(pid.clone());
                        }
                    }
                }
            }
        }

        // A required edge that named a concrete version but whose version
        // fetch failed has no project_id yet, so the resolver's dep_key()
        // cannot report it. Surface it here instead of silently installing
        // the parent without its dependency.
        let missing_required: Vec<UnresolvedItem> = self
            .nodes
            .values()
            .flat_map(|node| {
                node.deps.iter().filter_map(|dep| {
                    if dep.dep_type != DEP_REQUIRED || dep.project_id.is_some() {
                        return None;
                    }
                    let version_id = dep.version_id.as_deref()?;
                    if self.nodes.contains_key(version_id) {
                        return None;
                    }
                    Some(UnresolvedItem {
                        provider: node.provider.clone(),
                        project_id: version_id.to_string(),
                        project_name: format!("Unknown dependency ({version_id})"),
                        source_provider: node.provider.clone(),
                        source_project_id: node.project_id.clone(),
                        source_name: node.name.clone(),
                        reason: "unavailable".to_string(),
                    })
                })
            })
            .collect();
        self.unresolved.extend(missing_required);

        let project_names = self.graph_project_names();
        Ok(GraphInput {
            nodes: self.nodes,
            roots: root_version_ids.to_vec(),
            unresolved: self.unresolved,
            project_names,
        })
    }

    /// Best-effort attribution for a deferred project-only failure: the first
    /// node that references the project (dedup keeps one warning anyway).
    fn project_source_for(&self, target: &ProjectKey) -> (ProjectKey, String) {
        for node in self.nodes.values() {
            let matches = node.deps.iter().any(|d| {
                let Some(pid) = d.project_id.as_deref().or_else(|| {
                    d.version_id
                        .as_deref()
                        .and_then(|vid| self.nodes.get(vid).map(|n| n.project_id.as_str()))
                }) else {
                    return false;
                };
                let provider = d
                    .version_id
                    .as_deref()
                    .and_then(|vid| self.nodes.get(vid))
                    .map(|n| n.provider.as_str())
                    .unwrap_or(&node.provider);
                ProjectKey::new(provider, pid) == *target
            });
            if matches {
                return (
                    ProjectKey::new(&node.provider, node.project_id.as_str()),
                    node.name.clone(),
                );
            }
        }
        (ProjectKey::new(target.provider(), ""), String::new())
    }
}

// ==================== Commands ====================

/// Resolve the recursive required-dependency graph for the selected root
/// versions (roadmap item 14) and return the ordered install plan with
/// conflicts (item 15), optional/already-installed skips and unresolved
/// warnings. Phase 1 (network) runs here; ordering and conflict logic is the
/// pure `content::build_resolution`.
#[tauri::command]
pub async fn cmd_resolve_dependencies(
    state: State<'_, AppState>,
    instance_name: String,
    subfolder: String,
    root_version_ids: Vec<String>,
    mc_version: Option<String>,
    loader: Option<String>,
) -> Result<Resolution, String> {
    if root_version_ids.is_empty() {
        return Err("No content versions selected".to_string());
    }
    if root_version_ids.len() > 64 {
        return Err("Too many selected versions".to_string());
    }
    for id in &root_version_ids {
        if let Some(raw) = id.strip_prefix("cf:") {
            // Structured CF root: cf:{project_id}:{file_id}, both numeric.
            let mut parts = raw.splitn(2, ':');
            let (Some(pid), Some(fid)) = (parts.next(), parts.next()) else {
                return Err("Invalid CurseForge version id".to_string());
            };
            if pid.is_empty()
                || fid.is_empty()
                || !pid.chars().all(|c| c.is_ascii_digit())
                || !fid.chars().all(|c| c.is_ascii_digit())
            {
                return Err("Invalid CurseForge version id".to_string());
            }
        } else if !valid_id(id) {
            return Err("Invalid version id".to_string());
        }
    }

    let (dir, sub) = content_dir(&state, &instance_name, &subfolder)?;
    let content_type = content::content_type_for_dir(&sub);

    let installed = content::list_installed(&dir, content_type);
    let installed_projects: Vec<InstalledProject> = installed
        .iter()
        .map(|c| {
            let stem = crate::instances::content_stem(&c.filename);
            let pid = c
                .project_id
                .clone()
                .unwrap_or_else(|| format!("local:{}", stem));
            let name = c.project_name.clone().unwrap_or_else(|| stem.to_string());
            InstalledProject {
                provider: c.provider.clone(),
                project_id: pid,
                name,
                version_id: c.version_id.clone(),
            }
        })
        .collect();
    let installed_pids = installed_projects
        .iter()
        .map(|p| ProjectKey::new(&p.provider, p.project_id.as_str()))
        .collect();
    let installed_versions = installed_projects
        .iter()
        .filter_map(|p| {
            p.version_id.as_ref().map(|version| {
                (
                    ProjectKey::new(&p.provider, p.project_id.as_str()),
                    version.clone(),
                )
            })
        })
        .collect();
    let cf_key = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.curseforge_api_key.clone()
    };

    let fetcher = GraphFetcher::new(
        &root_version_ids,
        mc_version,
        loader,
        installed_pids,
        installed_versions,
        cf_key,
    );
    let graph = fetcher.run(&root_version_ids).await?;
    Ok(content::build_resolution(&graph, &installed_projects))
}

/// One file's compatibility status.
#[derive(Debug, serde::Serialize)]
pub struct CompatResult {
    pub filename: String,
    /// One of the [`content::COMPAT_*`] states.
    pub status: String,
}

/// Batch compatibility classification (roadmap item 16): one call replaces
/// the old per-mod 200 ms frontend polling loop. Files with a project id on
/// a queryable provider (Modrinth, CurseForge) are classified against that
/// provider — everything else is reported as `unknown`. `filenames` restricts
/// the batch to files not classified yet (incremental refresh); `None`
/// classifies the whole content folder.
#[tauri::command]
pub async fn cmd_check_content_compatibilities(
    state: State<'_, AppState>,
    instance_name: String,
    subfolder: String,
    mc_version: Option<String>,
    loader: Option<String>,
    filenames: Option<Vec<String>>,
) -> Result<Vec<CompatResult>, String> {
    let (dir, sub) = content_dir(&state, &instance_name, &subfolder)?;
    let content_type = content::content_type_for_dir(&sub);
    let wanted: Option<HashSet<String>> = filenames.map(|f| f.into_iter().take(4000).collect());

    let targets: Vec<InstalledContent> = content::list_installed(&dir, content_type)
        .into_iter()
        .filter(|c| {
            matches!(c.provider.as_str(), "modrinth" | "curseforge") && c.project_id.is_some()
        })
        .filter(|c| wanted.as_ref().is_none_or(|w| w.contains(&c.filename)))
        .collect();
    let cf_key = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.curseforge_api_key.clone()
    };

    let mut out = Vec::with_capacity(targets.len());
    for (i, item) in targets.iter().enumerate() {
        let Some(pid) = item.project_id.as_deref() else {
            continue;
        };
        if i > 0 {
            // One shared budget: Modrinth's unauthenticated rate limit and
            // the (undocumented) CF limit both tolerate this cadence; it is
            // the same 200 ms the old per-item frontend loop used.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        let status = if item.provider == "curseforge" {
            classify_cf_one(pid, mc_version.as_deref(), loader.as_deref(), &cf_key).await
        } else {
            classify_one(pid, mc_version.as_deref(), loader.as_deref()).await
        };
        out.push(CompatResult {
            filename: item.filename.clone(),
            status: status.to_string(),
        });
    }
    Ok(out)
}

/// Query Modrinth for one project and classify it. Any network/API failure
/// yields `unknown` — a blip must never claim incompatibility.
async fn classify_one(
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> &'static str {
    let strict = match modrinth::get_versions(project_id, mc_version, loader).await {
        Ok(v) => v.len(),
        Err(_) => return content::COMPAT_UNKNOWN,
    };
    if strict > 0 {
        return content::classify_compat(true, strict, None);
    }
    // Loader-only fallback: the loader constraint may hold even when no build
    // targets this exact Minecraft version — that state is *unverified*, not
    // compatible (the old frontend silently called it compatible).
    let loader_only = match loader {
        Some(l) if !l.is_empty() && !l.eq_ignore_ascii_case("vanilla") => {
            match modrinth::get_versions(project_id, None, loader).await {
                Ok(v) => Some(v.len()),
                Err(_) => return content::COMPAT_UNKNOWN,
            }
        }
        _ => None,
    };
    content::classify_compat(true, strict, loader_only)
}

/// CurseForge half of [`classify_one`]: same states, CF file listing as the
/// version source (newest-first, unavailable files already filtered). A
/// missing/failed listing is `unknown` — a blip must never claim
/// incompatibility.
async fn classify_cf_one(
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    api_key: &str,
) -> &'static str {
    let Ok(pid) = project_id.parse::<u64>() else {
        return content::COMPAT_UNKNOWN;
    };
    let strict = match crate::curseforge::get_mod_files(pid, mc_version, loader, 0, api_key).await {
        Ok(r) => r.data.len(),
        Err(_) => return content::COMPAT_UNKNOWN,
    };
    if strict > 0 {
        return content::classify_compat(true, strict, None);
    }
    let loader_only = match loader {
        Some(l) if !l.is_empty() && !l.eq_ignore_ascii_case("vanilla") => {
            match crate::curseforge::get_mod_files(pid, None, loader, 0, api_key).await {
                Ok(r) => Some(r.data.len()),
                Err(_) => return content::COMPAT_UNKNOWN,
            }
        }
        _ => None,
    };
    content::classify_compat(true, strict, loader_only)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CompatibilityTemp(std::path::PathBuf);

    impl Drop for CompatibilityTemp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn compatibility_fixture() -> (CompatibilityTemp, AppConfig, String) {
        let unique = format!(
            "vl-compat-command-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let temp_path = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&temp_path).unwrap();
        let config = AppConfig {
            data_dir: temp_path.clone(),
            ..AppConfig::default()
        };
        let name = "Compatibility Fixture".to_string();
        let instance = instances::Instance::new(
            &name,
            "1.21.1",
            instances::LoaderType::Fabric,
            Some("0.16.9".into()),
        );
        let instance_dir = config.instances_dir().join(&name);
        std::fs::create_dir_all(instance_dir.join(".minecraft")).unwrap();
        std::fs::write(
            instance.config_file(&config.instances_dir()),
            serde_json::to_vec(&instance).unwrap(),
        )
        .unwrap();
        (CompatibilityTemp(temp_path), config, name)
    }

    #[cfg(unix)]
    #[test]
    fn candidate_cache_rejects_a_symlinked_cache_directory() {
        use std::os::unix::fs::symlink;

        let (_temp, config, _) = compatibility_fixture();
        let outside = config.data_dir.join("outside-cache");
        std::fs::create_dir(&outside).unwrap();
        let cache = config.data_dir.join("compatibility-candidates");
        symlink(&outside, &cache).unwrap();

        assert!(ensure_candidate_cache_dir(&config.data_dir, &cache).is_err());
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn candidate_cache_does_not_accept_a_symlinked_cached_jar() {
        use std::os::unix::fs::symlink;

        let (_temp, config, _) = compatibility_fixture();
        let cache = config.data_dir.join("compatibility-candidates");
        ensure_candidate_cache_dir(&config.data_dir, &cache).unwrap();
        let outside_file = config.data_dir.join("outside.jar");
        std::fs::write(&outside_file, b"candidate").unwrap();
        let sha1 = "a".repeat(40);
        let cached_path = cache.join(format!("{sha1}.jar"));
        symlink(&outside_file, &cached_path).unwrap();

        assert!(!cached_candidate_is_valid(&cache, &cached_path, &sha1));
    }

    #[cfg(windows)]
    #[test]
    fn candidate_cache_rejects_a_junctioned_cache_directory() {
        let (_temp, config, _) = compatibility_fixture();
        let outside = config.data_dir.join("outside-cache");
        std::fs::create_dir(&outside).unwrap();
        let cache = config.data_dir.join("compatibility-candidates");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&cache)
            .arg(&outside)
            .status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("skipping junction test: mklink /J failed");
            return;
        }

        assert!(ensure_candidate_cache_dir(&config.data_dir, &cache).is_err());
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
    }

    #[test]
    fn local_compatibility_accepts_a_real_empty_mods_directory() {
        let (_temp, config, name) = compatibility_fixture();
        let mods = config
            .instances_dir()
            .join(&name)
            .join(".minecraft")
            .join("mods");
        std::fs::create_dir_all(&mods).unwrap();

        let report = analyze_instance_compatibility(&config, &name).unwrap();

        assert!(report.complete);
        assert_eq!(report.files_analyzed, 0);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn mod_snapshot_fingerprint_tracks_jar_names_and_contents() {
        let (_temp, config, name) = compatibility_fixture();
        let mods = config
            .instances_dir()
            .join(&name)
            .join(".minecraft")
            .join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let empty = mod_snapshot_fingerprint(&mods).unwrap();
        std::fs::write(mods.join("first.jar"), b"one").unwrap();
        let first = mod_snapshot_fingerprint(&mods).unwrap();
        assert_ne!(empty, first);
        std::fs::write(mods.join("first.jar"), b"two").unwrap();
        let changed = mod_snapshot_fingerprint(&mods).unwrap();
        assert_ne!(first, changed);
        std::fs::rename(mods.join("first.jar"), mods.join("renamed.jar")).unwrap();
        assert_ne!(changed, mod_snapshot_fingerprint(&mods).unwrap());
    }

    #[test]
    fn install_batch_snapshot_advances_own_changes_and_rejects_external_changes() {
        let (_temp, config, name) = compatibility_fixture();
        let mods = config
            .instances_dir()
            .join(&name)
            .join(".minecraft")
            .join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let reviewed = mod_snapshot_fingerprint(&mods).unwrap();

        // A successful earlier item in this batch changes the snapshot. That
        // change becomes the new baseline for the next item.
        std::fs::write(mods.join("installed-by-batch.jar"), b"batch item").unwrap();
        let after_batch_item = mod_snapshot_fingerprint(&mods).unwrap();
        assert!(verify_install_batch_snapshot(&mods, &reviewed).is_err());
        let expected_for_next_item = after_batch_item;
        assert_eq!(
            verify_install_batch_snapshot(&mods, &expected_for_next_item).unwrap(),
            expected_for_next_item
        );

        // An unrelated mutation between two batch items must stop the batch.
        std::fs::write(mods.join("external-change.jar"), b"external item").unwrap();
        assert!(verify_install_batch_snapshot(&mods, &expected_for_next_item).is_err());
    }

    #[test]
    fn install_batch_delta_accepts_only_the_file_installed_by_the_batch() {
        let previous = std::collections::BTreeMap::from([("old.jar".into(), "old-hash".into())]);
        let actual = std::collections::BTreeMap::from([("new.jar".into(), "new-hash".into())]);
        let expected = advance_install_batch_snapshot(
            &previous,
            &actual,
            Some(("new.jar", "new-hash", Some("old.jar"))),
        )
        .expect("the declared batch file delta is accepted");
        assert_eq!(expected, actual);

        let external_change = std::collections::BTreeMap::from([
            ("new.jar".into(), "new-hash".into()),
            ("external.jar".into(), "external-hash".into()),
        ]);
        assert!(advance_install_batch_snapshot(&expected, &external_change, None,).is_err());
    }

    #[test]
    fn install_batch_delta_accepts_replacement_of_enabled_and_disabled_twin() {
        let previous = std::collections::BTreeMap::from([
            ("old.jar".into(), "old-hash".into()),
            ("old.jar.disabled".into(), "disabled-hash".into()),
        ]);
        let actual = std::collections::BTreeMap::from([("new.jar".into(), "new-hash".into())]);

        assert_eq!(
            advance_install_batch_snapshot(
                &previous,
                &actual,
                Some(("new.jar", "new-hash", Some("old.jar"))),
            )
            .expect("the transaction parks both old enabled states"),
            actual
        );
    }

    #[test]
    fn unavailable_candidate_metadata_is_reported_as_unknown_with_a_safe_reason() {
        let (_temp, config, name) = compatibility_fixture();
        let candidate = content::PlanItem {
            project_id: "project-1".into(),
            version_id: "version-1".into(),
            name: "Example Mod".into(),
            version_label: "1.0".into(),
            icon_url: None,
            file: content::PlanFile {
                url: "https://example.invalid/mod.jar".into(),
                filename: "example.jar".into(),
                sha1: Some("a".repeat(40)),
                file_id: None,
            },
            depth: 0,
            required_by: vec![],
            is_root: true,
            provider: "modrinth".into(),
        };

        let result = analyze_install_candidates(
            &config,
            &name,
            vec![(
                candidate,
                Err(CandidateMetadataIssue::DownloadOrChecksumFailed),
            )],
        )
        .unwrap();

        assert!(!result.report.complete);
        assert!(result.report.findings.iter().any(|finding| {
            finding.status == crate::compatibility::CompatibilityStatus::Unknown
                && finding.code == "metadata_incomplete"
        }));
        assert_eq!(result.candidate_metadata_warnings.len(), 1);
        assert_eq!(
            result.candidate_metadata_warnings[0].candidate_name,
            "Example Mod"
        );
        assert!(matches!(
            result.candidate_metadata_warnings[0].issue,
            CandidateMetadataIssue::DownloadOrChecksumFailed
        ));
    }

    #[test]
    fn local_compatibility_treats_an_absent_mods_directory_as_empty() {
        let (_temp, config, name) = compatibility_fixture();

        let report = analyze_instance_compatibility(&config, &name).unwrap();

        assert!(report.complete);
        assert_eq!(report.files_analyzed, 0);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn local_compatibility_does_not_restore_or_change_parked_files() {
        let (_temp, config, name) = compatibility_fixture();
        let mods = config
            .instances_dir()
            .join(&name)
            .join(".minecraft")
            .join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let parked = mods.join(format!("pending.jar{}", instances::STASH_SUFFIX));
        std::fs::write(&parked, b"parked user file").unwrap();

        let report = analyze_instance_compatibility(&config, &name).unwrap();

        assert!(report.complete);
        assert_eq!(report.files_analyzed, 0);
        assert!(parked.exists());
        assert!(!mods.join("pending.jar").exists());
    }

    #[test]
    fn malformed_installed_jar_returns_an_incomplete_unknown_report() {
        let (_temp, config, name) = compatibility_fixture();
        let mods = config
            .instances_dir()
            .join(&name)
            .join(".minecraft")
            .join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::write(mods.join("broken.jar"), b"not a jar archive").unwrap();

        let report = analyze_instance_compatibility(&config, &name).unwrap();

        assert!(!report.complete);
        assert_eq!(report.files_analyzed, 1);
        assert!(report.findings.iter().any(|finding| {
            finding.status == crate::compatibility::CompatibilityStatus::Unknown
                && finding
                    .affected_files
                    .iter()
                    .any(|file| file == "broken.jar")
        }));
    }

    #[test]
    fn non_directory_mods_path_is_an_error_not_a_clean_report() {
        let (_temp, config, name) = compatibility_fixture();
        let mods = config
            .instances_dir()
            .join(&name)
            .join(".minecraft")
            .join("mods");
        std::fs::write(&mods, b"not a directory").unwrap();

        let result = analyze_instance_compatibility(&config, &name);

        assert!(result.is_err());
    }

    #[test]
    fn graph_fetcher_projects_separate_same_id_by_provider() {
        let mut fetcher = GraphFetcher::new(
            &[],
            None,
            None,
            HashSet::new(),
            HashMap::new(),
            String::new(),
        );
        fetcher.projects.insert(
            ProjectKey::new("curseforge", "12345"),
            ("CF Project".to_string(), Some("cf-icon".to_string())),
        );
        fetcher.projects.insert(
            ProjectKey::new("modrinth", "12345"),
            ("MR Project".to_string(), Some("mr-icon".to_string())),
        );

        assert_eq!(fetcher.projects.len(), 2);
        assert_eq!(
            fetcher.project_name(&ProjectKey::new("curseforge", "12345")),
            "CF Project"
        );
        assert_eq!(
            fetcher.project_name(&ProjectKey::new("modrinth", "12345")),
            "MR Project"
        );

        let names = fetcher.graph_project_names();
        assert_eq!(names.len(), 2);
        assert!(names.iter().any(|entry| {
            entry.provider == "curseforge"
                && entry.project_id == "12345"
                && entry.name == "CF Project"
        }));
        assert!(names.iter().any(|entry| {
            entry.provider == "modrinth"
                && entry.project_id == "12345"
                && entry.name == "MR Project"
        }));
    }

    #[test]
    fn pinned_dependency_requires_the_exact_installed_version() {
        assert!(
            !pinned_dependency_needs_fetch(Some("v-required"), "v-required"),
            "the exact installed version satisfies the pin"
        );
        assert!(
            pinned_dependency_needs_fetch(Some("v-other"), "v-required"),
            "a different installed version must be replaced/fetched"
        );
        assert!(
            pinned_dependency_needs_fetch(None, "v-required"),
            "an unversioned installed file cannot satisfy a concrete pin"
        );
    }
}

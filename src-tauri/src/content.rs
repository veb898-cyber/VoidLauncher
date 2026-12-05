//! Unified installed-content model, dependency-graph resolution and
//! compatibility classification — stage 3 "Content architecture"
//! (roadmap items 13-16).
//!
//! [`InstalledContent`] normalizes `.index/` sidecars (and both historical
//! legacy layouts) into one record per installed file, so every subsystem
//! reads the same shape no matter how the file got on disk.
//!
//! [`build_resolution`] is a *pure* function over a pre-fetched dependency
//! graph: the network worklist lives in `commands::content`, while ordering,
//! conflict and skip logic live here where unit tests need no server.
//!
//! [`classify_compat`] turns Modrinth version queries into the four
//! normalized compatibility states instead of a bare boolean.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

// ==================== Installed-content model (item 13) ====================

/// Content type derived from the instance subfolder a file lives in.
pub fn content_type_for_dir(subfolder: &str) -> &'static str {
    match subfolder {
        "mods" => "mod",
        "resourcepacks" => "resourcepack",
        "shaderpacks" => "shader",
        _ => "unknown",
    }
}

/// Normalize a provider name recorded in a sidecar. Anything unknown
/// (historical sidecars sometimes leaked loader names in here) becomes
/// `"unknown"` so consumers only ever see the three real providers.
pub fn normalize_provider(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("modrinth") => "modrinth".to_string(),
        Some("curseforge") => "curseforge".to_string(),
        Some("local") => "local".to_string(),
        _ => "unknown".to_string(),
    }
}

/// Provider part of a project identity: trimmed, lowercase, and legacy
/// empty strings are treated as Modrinth (the graph's historical default).
pub fn normalize_project_provider(raw: &str) -> String {
    let provider = raw.trim().to_ascii_lowercase();
    if provider.is_empty() {
        "modrinth".to_string()
    } else {
        provider
    }
}

/// Identity of a project across catalogs.
///
/// A project id is only unique inside its provider: CurseForge `12345` and
/// Modrinth `12345` are different projects. All project-level maps in the
/// resolver must key on this type, never on `project_id` alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectKey {
    provider: String,
    project_id: String,
}

impl ProjectKey {
    pub fn new(provider: &str, project_id: impl Into<String>) -> Self {
        Self {
            provider: normalize_project_provider(provider),
            project_id: project_id.into(),
        }
    }

    /// Normalized provider (`modrinth`, `curseforge`, `local`, ...).
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// Provider-local project identifier.
    pub fn project_id(&self) -> &str {
        &self.project_id
    }
}

/// One installed content file with its sidecar metadata normalized into a
/// single shape (roadmap item 13). Files without any sidecar (manual drops)
/// still produce a record with `provider: "unknown"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledContent {
    /// On-disk file name, including `.disabled` when disabled.
    pub filename: String,
    /// `mod` / `resourcepack` / `shader` — derived from the folder, the
    /// authoritative source, not from the sidecar.
    pub content_type: String,
    /// `modrinth` / `curseforge` / `local` / `unknown`.
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// Enabled state is read from the filename (`.disabled` suffix), which
    /// the game loader actually honors; the sidecar copy is informational.
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<String>,
}

impl InstalledContent {
    /// Read and normalize the sidecar for `filename`. Missing fields become
    /// `None`; a sidecar-less file still yields a usable record.
    /// Falls back to Prism / packwiz `.pw.toml` metadata in `.index/`.
    pub fn read(content_dir: &Path, filename: &str, content_type: &str) -> Self {
        let meta = crate::instances::read_sidecar_meta(content_dir, filename);
        let field = |key: &str| {
            meta.as_ref()
                .and_then(|m| m[key].as_str())
                .map(str::to_string)
        };

        let (pw_provider, pw_version, pw_project_id, pw_name) = if meta.is_none() {
            let pw_index = crate::instances::load_packwiz_index_cached(content_dir);
            crate::instances::packwiz_meta(&pw_index, filename)
                .map(|p| {
                    (
                        Some(p.provider.clone()),
                        Some(p.version.clone()),
                        Some(p.project_id.clone()),
                        Some(p.name.clone()),
                    )
                })
                .unwrap_or((None, None, None, None))
        } else {
            (None, None, None, None)
        };

        let provider_str = meta
            .as_ref()
            .and_then(|m| m["provider"].as_str())
            .map(|s| s.to_string())
            .or(pw_provider);

        Self {
            filename: filename.to_string(),
            content_type: content_type.to_string(),
            provider: normalize_provider(provider_str.as_deref()),
            project_id: field("project_id").or(pw_project_id),
            version_id: field("version_id"),
            file_id: field("file_id"),
            project_name: field("project_name").or(pw_name),
            version_number: field("version_number").or(pw_version),
            // Pre-1.0 installers wrote the verified download hash as "sha1".
            hash: field("hash").or_else(|| field("sha1")),
            enabled: !filename.ends_with(".disabled"),
            installed_at: field("installed_at"),
        }
    }
}

/// The values a sidecar records when a file is (re)installed. This is a
/// *superset* of the historical five-field sidecar: old readers only look at
/// `provider` / `project_id` / `project_name` / `version_id` /
/// `version_number`, and JSON readers ignore unknown keys, so files written
/// by newer builds stay readable by older ones and vice versa.
pub struct SidecarWrite<'a> {
    pub provider: &'a str,
    pub content_type: &'a str,
    pub project_id: Option<&'a str>,
    pub project_name: Option<&'a str>,
    pub version_id: Option<&'a str>,
    pub version_number: Option<&'a str>,
    pub file_id: Option<&'a str>,
    pub hash: Option<&'a str>,
}

/// Write the unified sidecar into the `.index/` folder (Prism layout) and
/// drop any stale legacy-layout files. Callers that install content must treat
/// a failure as an install failure and roll the file back; diagnostic/test
/// callers may ignore the error.
pub fn write_sidecar(
    content_dir: &Path,
    filename: &str,
    w: &SidecarWrite<'_>,
) -> std::io::Result<()> {
    // Sidecar names must stay a single path component. Callers pass content
    // filenames, but this function is also a public boundary within the crate.
    if filename.is_empty() || filename == "." || filename == ".." || filename.contains(['/', '\\'])
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid sidecar filename",
        ));
    }
    let mut sidecar = serde_json::json!({
        "provider": w.provider,
        "content_type": w.content_type,
        "enabled": true,
        "installed_at": chrono::Utc::now().to_rfc3339(),
    });
    if let Some(obj) = sidecar.as_object_mut() {
        for (key, value) in [
            ("project_id", w.project_id),
            ("project_name", w.project_name),
            ("version_id", w.version_id),
            ("version_number", w.version_number),
            ("file_id", w.file_id),
            ("hash", w.hash),
        ] {
            if let Some(v) = value {
                obj.insert(key.to_string(), serde_json::Value::String(v.to_string()));
            }
        }
    }
    let path = crate::instances::sidecar_meta_path(content_dir, filename);
    crate::import::ensure_no_reparse_points(content_dir, &path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::import::ensure_no_reparse_points(content_dir, &path)?;
    std::fs::write(&path, sidecar.to_string())?;
    let _ = std::fs::remove_file(crate::instances::legacy_sidecar_path(content_dir, filename));
    // Historical full-filename layout (`foo.jar.voidlauncher.json`). The
    // reader still probes it, so a successful write must retire it as well;
    // otherwise a stale sidecar could describe this file if the new one is
    // ever removed.
    let full_legacy = content_dir.join(format!("{filename}.voidlauncher.json"));
    if crate::import::ensure_no_reparse_points(content_dir, &full_legacy).is_ok() {
        let _ = std::fs::remove_file(full_legacy);
    }
    Ok(())
}

/// Exact bytes of every sidecar file `read_sidecar_meta` can consult for one
/// content filename, captured before a metadata write so a failed install can
/// put the previous metadata back.
pub(crate) struct SidecarSnapshotEntry {
    pub path: PathBuf,
    pub contents: Option<Vec<u8>>,
}

fn sidecar_snapshot_paths(content_dir: &Path, filename: &str) -> Vec<PathBuf> {
    let Some(filename) = Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
    else {
        return Vec::new();
    };
    vec![
        crate::instances::sidecar_meta_path(content_dir, filename),
        crate::instances::legacy_sidecar_path(content_dir, filename),
        content_dir.join(format!("{filename}.voidlauncher.json")),
    ]
}

pub(crate) fn snapshot_sidecars(
    content_dir: &Path,
    filenames: &[&str],
) -> Vec<SidecarSnapshotEntry> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for filename in filenames {
        for path in sidecar_snapshot_paths(content_dir, filename) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
        .into_iter()
        .map(|path| {
            // Never follow a junction/symlink while capturing rollback data.
            let contents = if crate::import::ensure_no_reparse_points(content_dir, &path).is_ok()
                && path.is_file()
            {
                std::fs::read(&path).ok()
            } else {
                None
            };
            SidecarSnapshotEntry { path, contents }
        })
        .collect()
}

/// Put the captured sidecar bytes back after a failed metadata write. A path
/// that did not exist before the attempt is removed, so a partially written
/// sidecar cannot be mistaken for the previous one.
pub(crate) fn restore_sidecars(
    content_dir: &Path,
    snapshots: &[SidecarSnapshotEntry],
) -> Result<(), String> {
    let mut errors: Vec<String> = Vec::new();
    for snapshot in snapshots {
        if crate::import::ensure_no_reparse_points(content_dir, &snapshot.path).is_err() {
            errors.push(format!("{}: unsafe metadata path", snapshot.path.display()));
            continue;
        }
        match &snapshot.contents {
            Some(contents) => {
                if let Some(parent) = snapshot.path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Err(error) = std::fs::write(&snapshot.path, contents) {
                    errors.push(format!("{}: {error}", snapshot.path.display()));
                }
            }
            None => {
                if snapshot.path.is_file() {
                    if let Err(error) = std::fs::remove_file(&snapshot.path) {
                        errors.push(format!("{}: {error}", snapshot.path.display()));
                    }
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// List every installed content file in `content_dir`, sidecar-less manual
/// drops included, sorted by filename for stable output.
pub fn list_installed(content_dir: &Path, content_type: &str) -> Vec<InstalledContent> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(content_dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        // Hidden entries (.index folder contents, OS junk) and launcher
        // metadata are not content.
        if name.starts_with('.') {
            continue;
        }
        if name.ends_with(".voidlauncher.json") || name.ends_with(".pw.toml") {
            continue;
        }
        if name.ends_with(crate::instances::STASH_SUFFIX) {
            continue;
        }
        let base = name.strip_suffix(".disabled").unwrap_or(&name);
        let matches_type = match content_type {
            "mod" => base.ends_with(".jar"),
            "resourcepack" | "shader" => base.ends_with(".zip"),
            _ => false,
        };
        if !matches_type {
            continue;
        }
        out.push(InstalledContent::read(content_dir, &name, content_type));
    }
    out.sort_by(|a, b| a.filename.cmp(&b.filename));
    out
}

// ==================== Dependency graph (items 14-15) ====================

pub const DEP_REQUIRED: &str = "required";
pub const DEP_OPTIONAL: &str = "optional";
pub const DEP_INCOMPATIBLE: &str = "incompatible";
pub const DEP_EMBEDDED: &str = "embedded";

pub const CONFLICT_VERSION_MISMATCH: &str = "version_mismatch";
pub const CONFLICT_INCOMPATIBLE: &str = "incompatible";

/// Normalize Modrinth's `dependency_type` (case-insensitive) to our kinds.
/// `embedded` dependencies ship inside the jar and must never be fetched;
/// unknown future types map to `optional` so they are never auto-installed.
pub fn normalize_dep_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "required" => DEP_REQUIRED,
        "incompatible" | "dontdepend" => DEP_INCOMPATIBLE,
        "embedded" => DEP_EMBEDDED,
        _ => DEP_OPTIONAL,
    }
}

/// Normalize a CurseForge `relationType` (numeric enum) to our dependency
/// kinds. `None` means "skip the edge entirely": embedded (1), tool (4) and
/// include (6) dependencies ship inside the pack or are build-time helpers,
/// and unknown future values must never be auto-installed either.
pub fn normalize_cf_dep_type(relation_type: u32) -> Option<&'static str> {
    match relation_type {
        2 => Some(DEP_REQUIRED),
        3 => Some(DEP_OPTIONAL),
        5 => Some(DEP_INCOMPATIBLE),
        _ => None,
    }
}

/// The downloadable file of a planned version — everything the frontend
/// needs to pass to `cmd_download_compatibility_batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanFile {
    pub url: String,
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    /// CurseForge file id: CF files have no direct HTTPS URL in the plan
    /// (`url` is empty) — the backend resolves the signed/CDN chain from
    /// (project_id, file_id) at download time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
}

/// One dependency edge of a fetched version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepEdge {
    /// Version the edge originates from (for conflict messages).
    pub source_version_id: String,
    /// Normalized [`DEP_*`] kind.
    pub dep_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Explicit pin when the API named a concrete version; `None` for
    /// project-only references (resolved against the graph, see
    /// [`build_resolution`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
}

/// A fetched Modrinth version, ready for graph resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionNode {
    pub version_id: String,
    pub project_id: String,
    /// Project display title (never the raw version name).
    pub name: String,
    pub version_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    pub file: PlanFile,
    #[serde(default)]
    pub deps: Vec<DepEdge>,
    /// Origin provider: `""`/`modrinth` or `curseforge`. A node's dependency
    /// edges inherit this provider (CF files only depend on CF projects).
    #[serde(default)]
    pub provider: String,
}

/// A required dependency phase 1 could not resolve to a version. Reported to
/// the user as a warning; it does not block installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedItem {
    /// Provider of the unresolved target project.
    #[serde(default)]
    pub provider: String,
    pub project_id: String,
    pub project_name: String,
    /// Provider of the project that declared the edge.
    #[serde(default)]
    pub source_provider: String,
    pub source_project_id: String,
    pub source_name: String,
    /// Machine-readable reason: `no_compatible_version` / `unavailable`.
    pub reason: String,
}

/// A project already present on disk (per its sidecar).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledProject {
    #[serde(default)]
    pub provider: String,
    pub project_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
}

/// The pre-fetched graph handed to [`build_resolution`]: produced by the
/// network worklist in `commands::content`, consumed here purely.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphInput {
    /// Keyed by version id.
    pub nodes: HashMap<String, VersionNode>,
    /// Root version ids the user selected, in selection order.
    pub roots: Vec<String>,
    /// Failures recorded during fetching (deduplicated against the ones the
    /// resolver itself discovers).
    #[serde(default)]
    pub unresolved: Vec<UnresolvedItem>,
    /// Project title cache covering projects without a node
    /// (optional/incompatible targets, unresolved reports). A list, not a
    /// `project_id` map: the same id may exist in both catalogs.
    #[serde(default)]
    pub project_names: Vec<ProjectNameEntry>,
}

/// One cached project title. `provider` is normalized through
/// [`ProjectKey`] by the resolver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectNameEntry {
    #[serde(default)]
    pub provider: String,
    pub project_id: String,
    pub name: String,
}

/// One entry of the ordered install plan. Post-order: dependencies always
/// precede the versions that require them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub project_id: String,
    pub version_id: String,
    pub name: String,
    pub version_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    pub file: PlanFile,
    /// Distance from the nearest root (roots are 0).
    pub depth: usize,
    /// Display titles of the versions requiring this one (first is the
    /// primary parent in the UI).
    pub required_by: Vec<String>,
    pub is_root: bool,
    /// Origin provider (`modrinth`/`curseforge`); serialized as
    /// `modrinth` when the graph predates the field.
    #[serde(default)]
    pub provider: String,
}

/// Why a dependency blocks installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictReason {
    /// Provider of the project that declared the conflicting edge.
    #[serde(default)]
    pub source_provider: String,
    pub source_project_id: String,
    pub source_name: String,
    /// Version id of the source that declared the requirement (when known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_version_id: Option<String>,
    /// The other version's label for `version_mismatch`; empty for
    /// `incompatible`.
    pub requirement: String,
    /// Exact version id required by the source, when the provider named one.
    /// The UI uses this to offer a precise replacement instead of guessing
    /// from a human-readable label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement_version_id: Option<String>,
    /// [`CONFLICT_VERSION_MISMATCH`] / [`CONFLICT_INCOMPATIBLE`].
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// Provider of the conflicting target project.
    #[serde(default)]
    pub provider: String,
    pub project_id: String,
    pub project_name: String,
    pub reasons: Vec<ConflictReason>,
}

/// Optional dependencies, surfaced for the UI but never auto-installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionalItem {
    #[serde(default)]
    pub provider: String,
    pub project_id: String,
    pub name: String,
    pub source_name: String,
}

/// Required dependencies already on disk — skipped, not re-downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedItem {
    #[serde(default)]
    pub provider: String,
    pub project_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Resolution {
    /// Post-order install plan (roots last).
    pub install: Vec<PlanItem>,
    /// Non-empty ⇒ installation must be blocked.
    pub conflicts: Vec<Conflict>,
    pub optional: Vec<OptionalItem>,
    pub skipped: Vec<SkippedItem>,
    /// Warnings only; installation may proceed.
    pub unresolved: Vec<UnresolvedItem>,
}

#[derive(Debug)]
struct Entered {
    version_id: String,
    depth: usize,
}

/// Resolve the graph into an install order with conflicts, skips and
/// warnings (roadmap items 14-15). Pure and deterministic for a given
/// input: no I/O, no clocks, stable output ordering.
///
/// Rules:
/// - Required edges plan their target before the requester (post-order);
///   each project is planned at most once, `required_by` lists every source.
/// - An explicit pin that disagrees with an already-planned version of the
///   same project is a `version_mismatch` conflict; project-only references
///   adopt whatever version is already planned.
/// - `incompatible` edges are checked *after* the whole traversal, so the
///   conflict is found regardless of visit order.
/// - Required targets already installed are skipped, not re-downloaded.
/// - Optional dependencies are reported but never planned; embedded ones
///   never reach the graph.
/// - Unresolved entries whose project ended up planned or installed are
///   dropped (a later edge resolved them).
pub fn build_resolution(input: &GraphInput, installed: &[InstalledProject]) -> Resolution {
    let mut walk = Walk::new(input, installed);
    for vid in &input.roots {
        walk.visit(vid, 0, "");
    }
    walk.finish_incompatible();
    walk.finish()
}

#[derive(Debug)]
struct DeferredIncompatible {
    target: ProjectKey,
    source: ProjectKey,
    source_name: String,
    source_version_id: String,
}

struct Walk<'a> {
    input: &'a GraphInput,
    installed: HashMap<ProjectKey, &'a InstalledProject>,
    /// Version explicitly chosen by the user for each root project. A
    /// dependency edge must never silently re-plan that project at a newer
    /// version: the root visit supplies the pinned version.
    root_pins: HashMap<ProjectKey, String>,
    /// Titles for projects that may not have a node (optional/incompatible
    /// targets, unresolved reports), keyed by the full project identity.
    project_names: HashMap<ProjectKey, String>,
    entered: HashMap<ProjectKey, Entered>,
    sources: HashMap<ProjectKey, Vec<String>>,
    order: Vec<ProjectKey>,
    skipped: HashMap<ProjectKey, SkippedItem>,
    optional: HashMap<ProjectKey, OptionalItem>,
    unresolved: Vec<UnresolvedItem>,
    conflicts: HashMap<ProjectKey, Conflict>,
    deferred_incompatible: Vec<DeferredIncompatible>,
}

fn key_of_node(node: &VersionNode) -> ProjectKey {
    ProjectKey::new(&node.provider, node.project_id.as_str())
}

impl<'a> Walk<'a> {
    fn new(input: &'a GraphInput, installed: &'a [InstalledProject]) -> Self {
        let root_pins = input
            .roots
            .iter()
            .filter_map(|vid| {
                input
                    .nodes
                    .get(vid)
                    .map(|node| (key_of_node(node), vid.clone()))
            })
            .collect();
        Self {
            input,
            installed: installed
                .iter()
                .map(|p| (ProjectKey::new(&p.provider, p.project_id.as_str()), p))
                .collect(),
            root_pins,
            project_names: input
                .project_names
                .iter()
                .map(|e| {
                    (
                        ProjectKey::new(&e.provider, e.project_id.as_str()),
                        e.name.clone(),
                    )
                })
                .collect(),
            entered: HashMap::new(),
            sources: HashMap::new(),
            order: Vec::new(),
            skipped: HashMap::new(),
            optional: HashMap::new(),
            unresolved: input.unresolved.clone(),
            conflicts: HashMap::new(),
            deferred_incompatible: Vec::new(),
        }
    }

    fn visit(&mut self, version_id: &str, depth: usize, source_name: &str) {
        let Some(node) = self.input.nodes.get(version_id).cloned() else {
            return;
        };
        let key = key_of_node(&node);
        if let Some(e) = self.entered.get(&key) {
            if e.version_id == version_id {
                self.push_source(&key, source_name);
            }
            return;
        }
        self.entered.insert(
            key.clone(),
            Entered {
                version_id: version_id.to_string(),
                depth,
            },
        );
        self.push_source(&key, source_name);
        for dep in node.deps.clone() {
            self.process_dep(&dep, &node);
        }
        self.order.push(key);
    }

    /// Resolve the target project identity for an edge. Edges do not carry a
    /// provider field: a known target version is authoritative, otherwise the
    /// edge inherits the declaring node's provider.
    fn dep_key(&self, dep: &DepEdge, source: &VersionNode) -> Option<ProjectKey> {
        let pid = dep.project_id.as_deref().or_else(|| {
            dep.version_id
                .as_deref()
                .and_then(|vid| self.input.nodes.get(vid).map(|n| n.project_id.as_str()))
        })?;
        let provider = dep
            .version_id
            .as_deref()
            .and_then(|vid| self.input.nodes.get(vid))
            .map(|n| n.provider.as_str())
            .unwrap_or(&source.provider);
        Some(ProjectKey::new(provider, pid))
    }

    fn process_dep(&mut self, dep: &DepEdge, source: &VersionNode) {
        match dep.dep_type.as_str() {
            DEP_REQUIRED => self.process_required(dep, source),
            DEP_OPTIONAL => {
                let Some(key) = self.dep_key(dep, source) else {
                    return;
                };
                if self.optional.contains_key(&key) {
                    return;
                }
                let name = self.name_for(&key);
                self.optional.insert(
                    key.clone(),
                    OptionalItem {
                        provider: key.provider().to_string(),
                        project_id: key.project_id().to_string(),
                        name,
                        source_name: source.name.clone(),
                    },
                );
            }
            _ => {
                // incompatible (embedded edges are dropped before the graph)
                let Some(target) = self.dep_key(dep, source) else {
                    return;
                };
                self.deferred_incompatible.push(DeferredIncompatible {
                    target,
                    source: key_of_node(source),
                    source_name: source.name.clone(),
                    source_version_id: source.version_id.clone(),
                });
            }
        }
    }

    fn installed_for(&self, key: &ProjectKey) -> Option<&'a InstalledProject> {
        self.installed.get(key).copied()
    }

    fn process_required(&mut self, dep: &DepEdge, source: &VersionNode) {
        let Some(key) = self.dep_key(dep, source) else {
            // The edge names a concrete version that was never fetched and
            // carries no project id, so no ProjectKey can be formed. Silently
            // returning here would claim a successful install with a missing
            // REQUIRED dependency; report it instead.
            if let Some(vid) = dep.version_id.as_deref() {
                self.unresolved.push(UnresolvedItem {
                    provider: normalize_project_provider(&source.provider).to_string(),
                    project_id: vid.to_string(),
                    project_name: format!("version {}", vid),
                    source_provider: normalize_project_provider(&source.provider).to_string(),
                    source_project_id: source.project_id.clone(),
                    source_name: source.name.clone(),
                    reason: "unavailable".to_string(),
                });
            }
            return;
        };
        let source_key = key_of_node(source);
        // Self-dependency: nothing to plan.
        if key == source_key {
            return;
        }
        // The user's explicit root pin is authoritative. A dependency edge
        // may require this project, but must not choose another version for
        // it: planning one here would win the first-visit race and silently
        // replace the version the user picked. A concrete conflicting
        // requirement is surfaced as a blocking version_mismatch instead.
        if let Some(root_vid) = self.root_pins.get(&key).cloned() {
            if let Some(vid) = dep.version_id.as_deref() {
                if vid != root_vid {
                    let requirement = self
                        .input
                        .nodes
                        .get(vid)
                        .map(|n| n.version_label.clone())
                        .unwrap_or_else(|| vid.to_string());
                    let name = self.name_for(&key);
                    self.add_conflict(
                        &key,
                        &name,
                        ConflictReason {
                            source_provider: normalize_project_provider(&source.provider),
                            source_project_id: source.project_id.clone(),
                            source_name: source.name.clone(),
                            source_version_id: Some(source.version_id.clone()),
                            requirement,
                            requirement_version_id: Some(vid.to_string()),
                            kind: CONFLICT_VERSION_MISMATCH.to_string(),
                        },
                    );
                }
            }
            return;
        }
        if let Some(inst) = self.installed_for(&key) {
            // An installed project satisfies the dependency only when the
            // edge does not pin a different concrete version. The old code
            // skipped every installed project unconditionally, so a mod that
            // required a newer library silently launched with a broken one.
            let satisfied = dep
                .version_id
                .as_deref()
                .is_none_or(|required| inst.version_id.as_deref() == Some(required));
            if satisfied {
                self.skipped
                    .entry(key.clone())
                    .or_insert_with(|| SkippedItem {
                        provider: key.provider().to_string(),
                        project_id: key.project_id().to_string(),
                        name: inst.name.clone(),
                    });
                return;
            }
            // Fall through: an explicit different pin is planned below.
        }
        match dep.version_id.as_deref() {
            Some(vid) => self.plan_target(&key, vid, source),
            None => {
                // Project-only reference: accept whatever version of the
                // project is already planned; otherwise adopt the project's
                // node from the graph, or report it unresolved.
                if self.entered.contains_key(&key) {
                    self.push_source(&key, &source.name);
                    return;
                }
                match self.node_for_key(&key) {
                    Some(vid) => self.plan_target(&key, &vid, source),
                    None => self.add_unresolved(&key, source, "unavailable"),
                }
            }
        }
    }

    fn plan_target(&mut self, key: &ProjectKey, vid: &str, source: &VersionNode) {
        if let Some(e) = self.entered.get(key) {
            if e.version_id == vid {
                self.push_source(key, &source.name);
            } else {
                // Two explicit pins of the same project disagree.
                let requirement = self
                    .input
                    .nodes
                    .get(vid)
                    .map(|n| n.version_label.clone())
                    .unwrap_or_else(|| vid.to_string());
                let name = self.name_for(key);
                self.add_conflict(
                    key,
                    &name,
                    ConflictReason {
                        source_provider: normalize_project_provider(&source.provider),
                        source_project_id: source.project_id.clone(),
                        source_name: source.name.clone(),
                        source_version_id: Some(source.version_id.clone()),
                        requirement,
                        requirement_version_id: Some(vid.to_string()),
                        kind: CONFLICT_VERSION_MISMATCH.to_string(),
                    },
                );
            }
            return;
        }
        if !self.input.nodes.contains_key(vid) {
            self.add_unresolved(key, source, "unavailable");
            return;
        }
        let depth = self
            .entered
            .get(&key_of_node(source))
            .map(|e| e.depth + 1)
            .unwrap_or(1);
        self.visit(vid, depth, &source.name);
    }

    fn finish_incompatible(&mut self) {
        for deferred in std::mem::take(&mut self.deferred_incompatible) {
            let target = deferred.target;
            let planned = self.entered.get(&target);
            if planned.is_none() && self.installed_for(&target).is_none() {
                continue;
            }
            let name = match planned {
                Some(e) => self
                    .input
                    .nodes
                    .get(&e.version_id)
                    .map(|n| n.name.clone())
                    .unwrap_or_else(|| self.name_for(&target)),
                None => self.name_for(&target),
            };
            self.add_conflict(
                &target,
                &name,
                ConflictReason {
                    source_provider: deferred.source.provider().to_string(),
                    source_project_id: deferred.source.project_id().to_string(),
                    source_name: deferred.source_name,
                    source_version_id: Some(deferred.source_version_id),
                    requirement: String::new(),
                    requirement_version_id: None,
                    kind: CONFLICT_INCOMPATIBLE.to_string(),
                },
            );
        }
    }

    fn finish(self) -> Resolution {
        let root_keys: HashSet<ProjectKey> = self
            .input
            .roots
            .iter()
            .filter_map(|vid| self.input.nodes.get(vid))
            .map(key_of_node)
            .collect();

        let install = self
            .order
            .iter()
            .filter_map(|key| {
                let e = self.entered.get(key)?;
                let node = self.input.nodes.get(&e.version_id)?;
                Some(PlanItem {
                    project_id: key.project_id().to_string(),
                    version_id: e.version_id.clone(),
                    name: node.name.clone(),
                    version_label: node.version_label.clone(),
                    icon_url: node.icon_url.clone(),
                    file: node.file.clone(),
                    depth: e.depth,
                    required_by: self.sources.get(key).cloned().unwrap_or_default(),
                    is_root: root_keys.contains(key),
                    provider: key.provider().to_string(),
                })
            })
            .collect();

        // A warning about a project that ended up planned or installed is
        // stale: some later edge resolved it.
        let mut seen = HashSet::new();
        let unresolved = self
            .unresolved
            .into_iter()
            .filter(|u| {
                let key = ProjectKey::new(&u.provider, u.project_id.as_str());
                if self.entered.contains_key(&key) || self.skipped.contains_key(&key) {
                    return false;
                }
                seen.insert((
                    key,
                    normalize_project_provider(&u.source_provider),
                    u.source_project_id.clone(),
                ))
            })
            .collect();

        let mut conflicts: Vec<Conflict> = self.conflicts.into_values().collect();
        conflicts.sort_by(|a, b| {
            (a.provider.as_str(), a.project_id.as_str())
                .cmp(&(b.provider.as_str(), b.project_id.as_str()))
        });
        let mut optional: Vec<OptionalItem> = self.optional.into_values().collect();
        optional.sort_by(|a, b| {
            (a.provider.as_str(), a.project_id.as_str())
                .cmp(&(b.provider.as_str(), b.project_id.as_str()))
        });
        let mut skipped: Vec<SkippedItem> = self.skipped.into_values().collect();
        skipped.sort_by(|a, b| {
            (a.provider.as_str(), a.project_id.as_str())
                .cmp(&(b.provider.as_str(), b.project_id.as_str()))
        });

        Resolution {
            install,
            conflicts,
            optional,
            skipped,
            unresolved,
        }
    }

    fn node_for_key(&self, key: &ProjectKey) -> Option<String> {
        self.input
            .nodes
            .values()
            .filter(|n| key_of_node(n) == *key)
            .map(|n| n.version_id.clone())
            .min()
    }

    fn name_for(&self, key: &ProjectKey) -> String {
        if let Some(e) = self.entered.get(key) {
            if let Some(n) = self.input.nodes.get(&e.version_id) {
                return n.name.clone();
            }
        }
        if let Some(n) = self.project_names.get(key) {
            return n.clone();
        }
        if let Some(n) = self
            .input
            .nodes
            .values()
            .filter(|n| key_of_node(n) == *key)
            .map(|n| n.name.clone())
            .min()
        {
            return n;
        }
        if let Some(inst) = self.installed.get(key) {
            return inst.name.clone();
        }
        key.project_id().to_string()
    }

    fn push_source(&mut self, key: &ProjectKey, name: &str) {
        if name.is_empty() {
            return;
        }
        let entry = self.sources.entry(key.clone()).or_default();
        if !entry.iter().any(|s| s == name) {
            entry.push(name.to_string());
        }
    }

    fn add_unresolved(&mut self, key: &ProjectKey, source: &VersionNode, reason: &str) {
        let project_name = self.name_for(key);
        self.unresolved.push(UnresolvedItem {
            provider: key.provider().to_string(),
            project_id: key.project_id().to_string(),
            project_name,
            source_provider: normalize_project_provider(&source.provider),
            source_project_id: source.project_id.clone(),
            source_name: source.name.clone(),
            reason: reason.to_string(),
        });
    }

    fn add_conflict(&mut self, key: &ProjectKey, name: &str, reason: ConflictReason) {
        let entry = self
            .conflicts
            .entry(key.clone())
            .or_insert_with(|| Conflict {
                provider: key.provider().to_string(),
                project_id: key.project_id().to_string(),
                project_name: name.to_string(),
                reasons: Vec::new(),
            });
        if entry.project_name == entry.project_id && name != key.project_id() {
            entry.project_name = name.to_string();
        }
        let dup = entry.reasons.iter().any(|r| {
            normalize_project_provider(&r.source_provider) == reason.source_provider
                && r.source_project_id == reason.source_project_id
                && r.requirement == reason.requirement
                && r.kind == reason.kind
        });
        if !dup {
            entry.reasons.push(reason);
        }
    }
}

// ==================== Compatibility states (item 16) ====================

pub const COMPAT_COMPATIBLE: &str = "compatible";
pub const COMPAT_UNVERIFIED: &str = "unverified";
pub const COMPAT_INCOMPATIBLE: &str = "incompatible";
pub const COMPAT_UNKNOWN: &str = "unknown";

/// Classify a project's compatibility from two version queries:
/// `strict` is the number of versions for (mc_version, loader), `loader_only`
/// the number for the loader alone (`None` when no fallback applies, e.g. a
/// Vanilla instance or a successful strict query).
///
/// - `strict > 0` → `compatible`: both constraints are proven.
/// - `strict == 0`, `loader_only > 0` → `unverified`: the loader is satisfied
///   but no build targets this exact Minecraft version yet. The old frontend
///   silently treated this as compatible — that was the dangerous heuristic
///   this function exists to replace.
/// - `strict == 0`, no loader-only matches → `incompatible`.
/// - `has_metadata == false` → `unknown` (no provider identity to query).
pub fn classify_compat(
    has_metadata: bool,
    strict: usize,
    loader_only: Option<usize>,
) -> &'static str {
    if !has_metadata {
        return COMPAT_UNKNOWN;
    }
    if strict > 0 {
        return COMPAT_COMPATIBLE;
    }
    match loader_only {
        Some(n) if n > 0 => COMPAT_UNVERIFIED,
        _ => COMPAT_INCOMPATIBLE,
    }
}

// ==================== Tests ====================

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn create_junction(link: &std::path::Path, target: &std::path::Path) -> bool {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new("cmd");
        command.arg("/C");
        command.raw_arg(format!(
            "mklink /J \"{}\" \"{}\"",
            link.display(),
            target.display()
        ));
        command
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "voidlauncher_content_{}_{}",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn full_write<'a>() -> SidecarWrite<'a> {
        SidecarWrite {
            provider: "modrinth",
            content_type: "mod",
            project_id: Some("abc"),
            project_name: Some("Sodium"),
            version_id: Some("v1"),
            version_number: Some("0.6.0"),
            file_id: Some("f42"),
            hash: Some("deadbeef"),
        }
    }

    #[test]
    fn write_sidecar_roundtrips_all_unified_fields() {
        let dir = temp_dir("roundtrip");
        let mods = dir.join("mods");
        std::fs::create_dir_all(&mods).unwrap();

        // Seed both historical layouts; the successful write must retire them.
        std::fs::write(mods.join("sodium.voidlauncher.json"), "{}").unwrap();
        std::fs::write(mods.join("sodium.jar.voidlauncher.json"), "{}").unwrap();

        write_sidecar(&mods, "sodium.jar", &full_write()).unwrap();
        let got = InstalledContent::read(&mods, "sodium.jar", "mod");

        assert_eq!(got.filename, "sodium.jar");
        assert_eq!(got.content_type, "mod");
        assert_eq!(got.provider, "modrinth");
        assert_eq!(got.project_id.as_deref(), Some("abc"));
        assert_eq!(got.project_name.as_deref(), Some("Sodium"));
        assert_eq!(got.version_id.as_deref(), Some("v1"));
        assert_eq!(got.version_number.as_deref(), Some("0.6.0"));
        assert_eq!(got.file_id.as_deref(), Some("f42"));
        assert_eq!(got.hash.as_deref(), Some("deadbeef"));
        assert!(got.enabled);
        assert!(got.installed_at.is_some());
        // Legacy layout must have been cleaned up.
        assert!(!mods.join("sodium.voidlauncher.json").exists());
        assert!(!mods.join("sodium.jar.voidlauncher.json").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_sidecar_rejects_path_components() {
        let dir = temp_dir("sidecar_path");
        let error = write_sidecar(&dir, "../escape.jar", &full_write())
            .expect_err("sidecar names must stay inside the content directory");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!dir.join("..").join("escape.jar.voidlauncher.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_sidecars_and_disabled_files_normalize() {
        let dir = temp_dir("legacy");
        let mods = dir.join("resourcepacks");
        std::fs::create_dir_all(mods.join(".index")).unwrap();

        // Historical five-field sidecar (no content_type/enabled/hash).
        std::fs::write(
            mods.join(".index").join("faithful.voidlauncher.json"),
            r#"{"provider":"local"}"#,
        )
        .unwrap();
        let got = InstalledContent::read(&mods, "faithful.zip", "resourcepack");
        assert_eq!(got.provider, "local");
        assert_eq!(got.content_type, "resourcepack");
        assert_eq!(got.project_id, None);
        assert_eq!(got.hash, None);
        assert!(got.enabled);

        // Junk provider (a loader name leaked in historically) → unknown.
        std::fs::write(
            mods.join(".index").join("old.voidlauncher.json"),
            r#"{"provider":"Fabric","project_id":"p1","sha1":"abc"}"#,
        )
        .unwrap();
        let got = InstalledContent::read(&mods, "old.zip", "resourcepack");
        assert_eq!(got.provider, "unknown");
        assert_eq!(got.project_id.as_deref(), Some("p1"));
        assert_eq!(
            got.hash.as_deref(),
            Some("abc"),
            "legacy sha1 key maps to hash"
        );

        // Disabled state comes from the filename, not the sidecar.
        std::fs::write(mods.join(".index").join("off.voidlauncher.json"), "{}").unwrap();
        let got = InstalledContent::read(&mods, "off.zip.disabled", "resourcepack");
        assert!(!got.enabled);

        // No sidecar at all: still a usable record.
        std::fs::write(mods.join("manual.zip"), b"zip").unwrap();
        let got = InstalledContent::read(&mods, "manual.zip", "resourcepack");
        assert_eq!(got.provider, "unknown");
        assert_eq!(got.project_id, None);
        assert!(got.enabled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn write_sidecar_rejects_an_index_junction() {
        let dir = temp_dir("sidecar_junction");
        let mods = dir.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let outside = temp_dir("sidecar_junction_outside");
        let index = mods.join(".index");
        if !create_junction(&index, &outside) {
            eprintln!("skipping junction test: mklink /J failed");
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(&outside);
            return;
        }

        let error = write_sidecar(
            &mods,
            "foo.jar",
            &SidecarWrite {
                provider: "local",
                content_type: "mod",
                project_id: None,
                project_name: None,
                version_id: None,
                version_number: None,
                file_id: None,
                hash: None,
            },
        )
        .expect_err("the `.index` junction must be rejected");
        assert!(error.to_string().contains("reparse point"), "{error}");
        assert!(
            !outside.join("foo.voidlauncher.json").exists(),
            "sidecar must not be written through the junction"
        );

        let _ = std::fs::remove_dir(&index);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn list_installed_filters_junk_and_sorts() {
        let dir = temp_dir("list");
        let mods = dir.join("mods");
        std::fs::create_dir_all(mods.join(".index")).unwrap();
        for f in [
            "b.jar",
            "a.jar",
            "a.jar.disabled",
            ".hidden.jar",
            "notes.txt",
            "pack.zip",
            "old.jar.voidlauncher-old",
        ] {
            std::fs::write(mods.join(f), b"x").unwrap();
        }
        std::fs::write(mods.join(".index").join("a.voidlauncher.json"), "{}").unwrap();

        let got = list_installed(&mods, "mod");
        let names: Vec<&str> = got.iter().map(|c| c.filename.as_str()).collect();
        assert_eq!(names, vec!["a.jar", "a.jar.disabled", "b.jar"]);
        assert!(got.iter().all(|c| c.content_type == "mod"));

        // Missing folder → empty, not a panic.
        assert!(list_installed(&dir.join("nope"), "mod").is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- Graph helpers ----

    fn node(vid: &str, pid: &str, name: &str, label: &str, deps: Vec<DepEdge>) -> VersionNode {
        VersionNode {
            version_id: vid.to_string(),
            project_id: pid.to_string(),
            name: name.to_string(),
            version_label: label.to_string(),
            icon_url: None,
            file: PlanFile {
                url: format!("https://cdn.example/{}.jar", vid),
                filename: format!("{}.jar", vid),
                sha1: Some(format!("sha-{}", vid)),
                file_id: None,
            },
            deps,
            provider: String::new(),
        }
    }

    fn provider_node(
        vid: &str,
        pid: &str,
        provider: &str,
        name: &str,
        label: &str,
        deps: Vec<DepEdge>,
    ) -> VersionNode {
        let mut n = node(vid, pid, name, label, deps);
        n.provider = provider.to_string();
        n
    }

    fn req(source: &str, pid: &str, vid: Option<&str>) -> DepEdge {
        DepEdge {
            source_version_id: source.to_string(),
            dep_type: DEP_REQUIRED.to_string(),
            project_id: Some(pid.to_string()),
            version_id: vid.map(String::from),
        }
    }

    fn edge_of_kind(source: &str, kind: &str, pid: &str) -> DepEdge {
        DepEdge {
            source_version_id: source.to_string(),
            dep_type: kind.to_string(),
            project_id: Some(pid.to_string()),
            version_id: None,
        }
    }

    fn graph(nodes: Vec<VersionNode>, roots: &[&str]) -> GraphInput {
        GraphInput {
            nodes: nodes
                .into_iter()
                .map(|n| (n.version_id.clone(), n))
                .collect(),
            roots: roots.iter().map(|s| s.to_string()).collect(),
            unresolved: Vec::new(),
            project_names: Vec::new(),
        }
    }

    fn project_name(provider: &str, pid: &str, name: &str) -> ProjectNameEntry {
        ProjectNameEntry {
            provider: provider.to_string(),
            project_id: pid.to_string(),
            name: name.to_string(),
        }
    }

    fn installed(pid: &str, name: &str) -> InstalledProject {
        InstalledProject {
            provider: "modrinth".to_string(),
            project_id: pid.to_string(),
            name: name.to_string(),
            version_id: None,
        }
    }

    fn installed_version(pid: &str, name: &str, version: &str) -> InstalledProject {
        InstalledProject {
            version_id: Some(version.to_string()),
            ..installed(pid, name)
        }
    }

    fn plan_ids(res: &Resolution) -> Vec<&str> {
        res.install.iter().map(|p| p.project_id.as_str()).collect()
    }

    #[test]
    fn dependency_edge_does_not_override_an_explicit_root_pin() {
        // The user pinned Sodium "vs" and also selected a mod "vm" that
        // requires Sodium by project only. The mod is listed first: its
        // dependency resolution used to claim the Sodium project with the
        // newest node, silently replacing the pinned version.
        let g = graph(
            vec![
                node("vm", "m", "Movie Mod", "1.0.0", vec![req("vm", "s", None)]),
                node("vs", "s", "Sodium", "0.6.0-pinned", vec![]),
                node("vs-new", "s", "Sodium", "0.7.0-latest", vec![]),
            ],
            &["vm", "vs"],
        );
        let res = build_resolution(&g, &[]);
        let sodium = res
            .install
            .iter()
            .find(|p| p.project_id == "s")
            .expect("Sodium must be installed");
        assert_eq!(sodium.version_id, "vs", "the explicit pin must win");
        assert!(res.conflicts.is_empty());
    }

    #[test]
    fn concrete_dependency_version_conflicting_with_a_root_pin_is_reported() {
        // A dependency that names a concrete Sodium version different from
        // the user's pin cannot be silently satisfied: report a blocking
        // version_mismatch and keep the pinned version in the plan.
        let g = graph(
            vec![
                node(
                    "vm",
                    "m",
                    "Movie Mod",
                    "1.0.0",
                    vec![req("vm", "s", Some("vs-new"))],
                ),
                node("vs", "s", "Sodium", "0.6.0-pinned", vec![]),
                node("vs-new", "s", "Sodium", "0.7.0-latest", vec![]),
            ],
            &["vs", "vm"],
        );
        let res = build_resolution(&g, &[]);
        let sodium = res
            .install
            .iter()
            .find(|p| p.project_id == "s")
            .expect("Sodium must be installed");
        assert_eq!(sodium.version_id, "vs");
        assert_eq!(res.conflicts.len(), 1, "the mismatch must block install");
        let reason = &res.conflicts[0].reasons[0];
        assert_eq!(reason.kind, CONFLICT_VERSION_MISMATCH);
        assert_eq!(reason.requirement, "0.7.0-latest");
        assert_eq!(reason.requirement_version_id.as_deref(), Some("vs-new"));
        assert_eq!(reason.source_version_id.as_deref(), Some("vm"));
        assert_eq!(reason.source_name, "Movie Mod");
    }

    #[test]
    fn required_version_selected_as_root_satisfies_dependency_without_conflict() {
        // Iris (va) requires Sodium c2. With c2 selected as a root, the same
        // graph that reports a mismatch for c1 must resolve cleanly. This is
        // the exact "change Sodium to the required version" flow.
        let g = graph(
            vec![
                node(
                    "va",
                    "iris",
                    "Iris Shaders",
                    "mc26.3-0.9.2-fabric",
                    vec![req("va", "sodium", Some("c2"))],
                ),
                node("c1", "sodium", "Sodium", "mc26.3-0.9.4-fabric", vec![]),
                node("c2", "sodium", "Sodium", "mc26.3-0.9.2-fabric", vec![]),
            ],
            &["va", "c2"],
        );
        let res = build_resolution(&g, &[]);
        assert!(
            res.conflicts.is_empty(),
            "the required version must clear the conflict"
        );
        let sodium = res
            .install
            .iter()
            .find(|plan| plan.project_id == "sodium")
            .expect("Sodium must be installed");
        assert_eq!(sodium.version_id, "c2");
    }

    #[test]
    fn chain_orders_dependencies_before_parents() {
        // A → B → C: post-order must install C, then B, then A.
        let g = graph(
            vec![
                node(
                    "va",
                    "a",
                    "Alpha",
                    "1.0.0",
                    vec![req("va", "b", Some("vb"))],
                ),
                node("vb", "b", "Beta", "2.0.0", vec![req("vb", "c", Some("vc"))]),
                node("vc", "c", "Gamma", "3.0.0", vec![]),
            ],
            &["va"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["c", "b", "a"]);
        assert!(res.conflicts.is_empty());
        assert!(res.unresolved.is_empty());

        let c = &res.install[0];
        assert_eq!(c.depth, 2, "C is two hops from the root");
        assert_eq!(c.required_by, vec!["Beta"]);
        let b = &res.install[1];
        assert_eq!(b.required_by, vec!["Alpha"]);
        let a = &res.install[2];
        assert!(a.is_root && !b.is_root && !c.is_root);
        assert_eq!(a.file.sha1.as_deref(), Some("sha-va"));
        assert_eq!(a.file.filename, "va.jar");
    }

    #[test]
    fn diamond_plans_shared_dependency_once() {
        // A → {B, C}; B → D; C → D. D appears once, required by both.
        let g = graph(
            vec![
                node(
                    "va",
                    "a",
                    "Alpha",
                    "1.0",
                    vec![req("va", "b", Some("vb")), req("va", "c", Some("vc"))],
                ),
                node("vb", "b", "Beta", "1.0", vec![req("vb", "d", Some("vd"))]),
                node("vc", "c", "Gamma", "1.0", vec![req("vc", "d", Some("vd"))]),
                node("vd", "d", "Delta", "1.0", vec![]),
            ],
            &["va"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["d", "b", "c", "a"]);
        let d = &res.install[0];
        assert_eq!(d.required_by, vec!["Beta", "Gamma"]);
        assert!(res.conflicts.is_empty());
    }

    #[test]
    fn cycle_terminates_and_plans_each_project_once() {
        let g = graph(
            vec![
                node("va", "a", "Alpha", "1.0", vec![req("va", "b", Some("vb"))]),
                node("vb", "b", "Beta", "1.0", vec![req("vb", "a", Some("va"))]),
            ],
            &["va"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["b", "a"]);
        assert!(res.conflicts.is_empty());
    }

    #[test]
    fn disagreeing_pins_conflict_and_plan_one_version() {
        // A pins C@1, B pins C@2: one install entry, one conflict.
        let g = graph(
            vec![
                node("va", "a", "Alpha", "1.0", vec![req("va", "c", Some("c1"))]),
                node("vb", "b", "Beta", "1.0", vec![req("vb", "c", Some("c2"))]),
                node("c1", "c", "Cache", "1.0", vec![]),
                node("c2", "c", "Cache", "2.0", vec![]),
            ],
            &["va", "vb"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["c", "a", "b"]);

        assert_eq!(res.conflicts.len(), 1);
        let conflict = &res.conflicts[0];
        assert_eq!(conflict.project_id, "c");
        assert_eq!(conflict.project_name, "Cache");
        assert_eq!(conflict.reasons.len(), 1);
        let reason = &conflict.reasons[0];
        assert_eq!(reason.kind, CONFLICT_VERSION_MISMATCH);
        assert_eq!(reason.source_project_id, "b");
        assert_eq!(reason.source_name, "Beta");
        assert_eq!(reason.requirement, "2.0");
        assert_eq!(reason.requirement_version_id.as_deref(), Some("c2"));
        assert_eq!(reason.source_version_id.as_deref(), Some("vb"));
    }

    #[test]
    fn project_only_reference_adopts_planned_version_without_conflict() {
        // A pins C@1, B just needs "some C": no conflict, single plan entry.
        let g = graph(
            vec![
                node("va", "a", "Alpha", "1.0", vec![req("va", "c", Some("c1"))]),
                node("vb", "b", "Beta", "1.0", vec![req("vb", "c", None)]),
                node("c1", "c", "Cache", "1.0", vec![]),
            ],
            &["va", "vb"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["c", "a", "b"]);
        assert!(res.conflicts.is_empty());
        assert_eq!(res.install[0].required_by, vec!["Alpha", "Beta"]);
    }

    #[test]
    fn incompatible_edge_conflicts_regardless_of_visit_order() {
        // Roots ordered [A, B]: B's required C is planned only *after* A's
        // incompatible edge was collected — the deferred check must still fire.
        let g = graph(
            vec![
                node(
                    "va",
                    "a",
                    "Alpha",
                    "1.0",
                    vec![edge_of_kind("va", DEP_INCOMPATIBLE, "c")],
                ),
                node("vb", "b", "Beta", "1.0", vec![req("vb", "c", Some("c1"))]),
                node("c1", "c", "Cache", "1.0", vec![]),
            ],
            &["va", "vb"],
        );
        let res = build_resolution(&g, &[]);
        assert!(plan_ids(&res).contains(&"c"), "C is still planned");
        assert_eq!(res.conflicts.len(), 1);
        assert_eq!(res.conflicts[0].project_id, "c");
        let reason = &res.conflicts[0].reasons[0];
        assert_eq!(reason.kind, CONFLICT_INCOMPATIBLE);
        assert_eq!(reason.source_project_id, "a");
        assert_eq!(reason.source_name, "Alpha");
        assert_eq!(reason.source_version_id.as_deref(), Some("va"));
    }

    #[test]
    fn incompatible_against_installed_project_conflicts() {
        let g = graph(
            vec![node(
                "va",
                "a",
                "Alpha",
                "1.0",
                vec![edge_of_kind("va", DEP_INCOMPATIBLE, "c")],
            )],
            &["va"],
        );
        let res = build_resolution(&g, &[installed("c", "Cache")]);
        assert_eq!(res.conflicts.len(), 1);
        assert_eq!(res.conflicts[0].project_name, "Cache");
    }

    #[test]
    fn installed_required_dependency_is_skipped_not_planned() {
        let g = graph(
            vec![node(
                "va",
                "a",
                "Alpha",
                "1.0",
                vec![req("va", "b", Some("vb"))],
            )],
            &["va"],
        );
        let res = build_resolution(&g, &[installed_version("b", "Beta", "vb")]);
        assert_eq!(plan_ids(&res), vec!["a"]);
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.skipped[0].project_id, "b");
        assert_eq!(res.skipped[0].name, "Beta");
        assert!(res.unresolved.is_empty());
    }

    #[test]
    fn installed_dependency_with_a_different_version_is_replaced() {
        let g = graph(
            vec![
                node("va", "a", "Alpha", "1.0", vec![req("va", "b", Some("vb"))]),
                node("vb", "b", "Beta", "2.0", vec![]),
            ],
            &["va"],
        );
        let res = build_resolution(&g, &[installed_version("b", "Beta", "vb-old")]);
        assert_eq!(
            plan_ids(&res),
            vec!["b", "a"],
            "the version pinned by the dependency must be planned"
        );
        let planned = res
            .install
            .iter()
            .find(|item| item.project_id == "b")
            .expect("required dependency must be planned");
        assert_eq!(planned.version_id, "vb");
        assert!(res.skipped.is_empty());
    }

    #[test]
    fn optional_dependencies_are_reported_but_never_planned() {
        let mut g = graph(
            vec![
                node(
                    "va",
                    "a",
                    "Alpha",
                    "1.0",
                    vec![
                        edge_of_kind("va", DEP_OPTIONAL, "x"),
                        req("va", "b", Some("vb")),
                    ],
                ),
                node("vb", "b", "Beta", "1.0", vec![]),
            ],
            &["va"],
        );
        g.project_names.push(project_name("modrinth", "x", "X-Ray"));
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["b", "a"]);
        assert_eq!(res.optional.len(), 1);
        assert_eq!(res.optional[0].project_id, "x");
        assert_eq!(res.optional[0].name, "X-Ray");
        assert_eq!(res.optional[0].source_name, "Alpha");
    }

    #[test]
    fn unresolved_entries_pass_through_deduped_and_stale_ones_drop() {
        let stale = UnresolvedItem {
            provider: "modrinth".to_string(),
            project_id: "c".to_string(),
            project_name: "Cache".to_string(),
            source_provider: "modrinth".to_string(),
            source_project_id: "z".to_string(),
            source_name: "Zeta".to_string(),
            reason: "no_compatible_version".to_string(),
        };
        let keep = UnresolvedItem {
            provider: "modrinth".to_string(),
            project_id: "y".to_string(),
            project_name: "Why".to_string(),
            source_provider: "modrinth".to_string(),
            source_project_id: "a".to_string(),
            source_name: "Alpha".to_string(),
            reason: "no_compatible_version".to_string(),
        };
        let mut g = graph(
            vec![node(
                "va",
                "a",
                "Alpha",
                "1.0",
                vec![req("va", "c", Some("c1"))],
            )],
            &["va"],
        );
        g.unresolved = vec![stale.clone(), stale.clone(), keep.clone()];

        // C is resolvable now: its stale warning must disappear, the
        // unrelated warning survives, and the duplicate collapses.
        g.nodes
            .insert("c1".to_string(), node("c1", "c", "Cache", "1.0", vec![]));
        let res = build_resolution(&g, &[]);
        assert_eq!(res.unresolved.len(), 1);
        assert_eq!(res.unresolved[0].project_id, "y");
    }

    #[test]
    fn required_edge_with_only_a_missing_version_id_is_reported_unresolved() {
        // The fetch of `ghost` failed and the API gave no project_id. The
        // resolver cannot even form a ProjectKey; it must still surface the
        // required dependency instead of reporting a complete installation.
        let g = graph(
            vec![provider_node(
                "va",
                "a",
                "modrinth",
                "Alpha",
                "1.0",
                vec![DepEdge {
                    source_version_id: "va".to_string(),
                    dep_type: DEP_REQUIRED.to_string(),
                    project_id: None,
                    version_id: Some("ghost".to_string()),
                }],
            )],
            &["va"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["a"]);
        assert_eq!(res.unresolved.len(), 1);
        assert_eq!(res.unresolved[0].project_id, "ghost");
        assert_eq!(res.unresolved[0].source_name, "Alpha");
        assert_eq!(res.unresolved[0].reason, "unavailable");
    }

    #[test]
    fn missing_dependency_node_reports_unresolved() {
        // Edge points at a version that was never fetched (phase-1 failure).
        let g = graph(
            vec![node(
                "va",
                "a",
                "Alpha",
                "1.0",
                vec![req("va", "ghost", Some("vg"))],
            )],
            &["va"],
        );
        let res = build_resolution(&g, &[]);
        assert_eq!(plan_ids(&res), vec!["a"]);
        assert_eq!(res.unresolved.len(), 1);
        assert_eq!(res.unresolved[0].project_id, "ghost");
        assert_eq!(res.unresolved[0].source_name, "Alpha");
        assert_eq!(res.unresolved[0].reason, "unavailable");
    }

    #[test]
    fn dependency_type_normalization() {
        assert_eq!(normalize_dep_type("Required"), DEP_REQUIRED);
        assert_eq!(normalize_dep_type("optional"), DEP_OPTIONAL);
        assert_eq!(normalize_dep_type("Incompatible"), DEP_INCOMPATIBLE);
        assert_eq!(normalize_dep_type("dontdepend"), DEP_INCOMPATIBLE);
        assert_eq!(normalize_dep_type("embedded"), DEP_EMBEDDED);
        assert_eq!(normalize_dep_type("future-kind"), DEP_OPTIONAL);
    }

    #[test]
    fn curseforge_relation_type_normalization() {
        assert_eq!(normalize_cf_dep_type(2), Some(DEP_REQUIRED));
        assert_eq!(normalize_cf_dep_type(3), Some(DEP_OPTIONAL));
        assert_eq!(normalize_cf_dep_type(5), Some(DEP_INCOMPATIBLE));
        // Embedded / tool / include / unknown: never fetched.
        assert_eq!(normalize_cf_dep_type(1), None);
        assert_eq!(normalize_cf_dep_type(4), None);
        assert_eq!(normalize_cf_dep_type(6), None);
        assert_eq!(normalize_cf_dep_type(99), None);
    }

    #[test]
    fn test_different_projects_with_same_name_do_not_satisfy_dependency_without_matching_id() {
        // Project "proj-a" requires project "proj-b" (display name "Zoom").
        // An existing installed mod is "proj-c" (also named "Zoom").
        // Because proj-c != proj-b, proj-b must NOT be skipped by name; it must be planned.
        let required_dep = DepEdge {
            source_version_id: "v-root".to_string(),
            dep_type: DEP_REQUIRED.to_string(),
            project_id: Some("proj-b".to_string()),
            version_id: None,
        };
        let mut g = graph(
            vec![
                node("v-root", "proj-a", "Root Mod", "1.0", vec![required_dep]),
                node("v-dep", "proj-b", "Zoom", "1.0", vec![]),
            ],
            &["v-root"],
        );
        g.project_names
            .push(project_name("modrinth", "proj-b", "Zoom"));

        let res = build_resolution(
            &g,
            &[InstalledProject {
                provider: "modrinth".to_string(),
                project_id: "proj-c".to_string(),
                name: "Zoom".to_string(),
                version_id: None,
            }],
        );

        // proj-b must be planned to install, NOT skipped by name match
        assert!(
            res.skipped.is_empty(),
            "Different project with same name must NOT be skipped"
        );
        assert!(
            res.install.iter().any(|item| item.project_id == "proj-b"),
            "Required dependency must be planned"
        );
    }

    #[test]
    fn plan_items_carry_provider_and_cf_file_id() {
        let mut n = node("cf:9:1", "9", "CF Mod", "1.0", vec![]);
        n.provider = "curseforge".to_string();
        n.file.url = String::new();
        n.file.file_id = Some("1".to_string());
        let g = graph(vec![n], &["cf:9:1"]);
        let res = build_resolution(&g, &[]);
        assert_eq!(res.install.len(), 1);
        let item = &res.install[0];
        assert_eq!(item.provider, "curseforge");
        assert_eq!(item.file.url, "");
        assert_eq!(item.file.file_id.as_deref(), Some("1"));
    }

    #[test]
    fn mixed_provider_roots_with_same_project_id_are_both_planned() {
        let cf = provider_node(
            "cf:12345:1",
            "12345",
            "curseforge",
            "CF Root",
            "1.0",
            vec![],
        );
        let mr = provider_node(
            "mr-version-12345",
            "12345",
            "modrinth",
            "MR Root",
            "2.0",
            vec![],
        );
        let g = graph(vec![cf, mr], &["cf:12345:1", "mr-version-12345"]);

        let res = build_resolution(&g, &[]);

        assert_eq!(res.install.len(), 2, "both roots must be installed");
        assert!(res.conflicts.is_empty());
        assert!(res.install.iter().all(|item| item.is_root));
        assert!(res
            .install
            .iter()
            .any(|item| item.provider == "curseforge" && item.project_id == "12345"));
        assert!(res
            .install
            .iter()
            .any(|item| item.provider == "modrinth" && item.project_id == "12345"));
    }

    #[test]
    fn mixed_provider_required_dependencies_with_same_id_do_not_conflict() {
        let cf_root = provider_node(
            "cf:root:1",
            "cf-root",
            "curseforge",
            "CF Root",
            "1.0",
            vec![req("cf:root:1", "12345", Some("cf:dep:1"))],
        );
        let mr_root = provider_node(
            "mr-root-v",
            "mr-root",
            "modrinth",
            "MR Root",
            "1.0",
            vec![req("mr-root-v", "12345", Some("mr-dep-v"))],
        );
        let cf_dep = provider_node("cf:dep:1", "12345", "curseforge", "CF Dep", "1.0", vec![]);
        let mr_dep = provider_node("mr-dep-v", "12345", "modrinth", "MR Dep", "1.0", vec![]);
        let g = graph(
            vec![cf_root, mr_root, cf_dep, mr_dep],
            &["cf:root:1", "mr-root-v"],
        );

        let res = build_resolution(&g, &[]);

        assert_eq!(
            res.install.len(),
            4,
            "both dependency trees must be planned"
        );
        assert!(
            res.conflicts.is_empty(),
            "different providers must not version-conflict"
        );
        assert!(res.skipped.is_empty());
        assert_eq!(
            res.install
                .iter()
                .filter(|item| item.project_id == "12345")
                .count(),
            2,
            "the dependency ID must appear once per provider"
        );
        assert!(res
            .install
            .iter()
            .any(|item| item.provider == "curseforge" && item.name == "CF Dep"));
        assert!(res
            .install
            .iter()
            .any(|item| item.provider == "modrinth" && item.name == "MR Dep"));
    }

    #[test]
    fn same_id_optional_and_skipped_entries_keep_provider() {
        let cf_root = provider_node(
            "cf:root:1",
            "cf-root",
            "curseforge",
            "CF Root",
            "1.0",
            vec![
                edge_of_kind("cf:root:1", DEP_OPTIONAL, "12345"),
                req("cf:root:1", "12345", None),
            ],
        );
        let mr_root = provider_node(
            "mr-root-v",
            "mr-root",
            "modrinth",
            "MR Root",
            "1.0",
            vec![
                edge_of_kind("mr-root-v", DEP_OPTIONAL, "12345"),
                req("mr-root-v", "12345", None),
            ],
        );
        let mut g = graph(vec![cf_root, mr_root], &["cf:root:1", "mr-root-v"]);
        g.project_names = vec![
            project_name("curseforge", "12345", "CF Shared"),
            project_name("modrinth", "12345", "MR Shared"),
        ];
        let installed = vec![
            InstalledProject {
                provider: "curseforge".to_string(),
                project_id: "12345".to_string(),
                name: "CF Installed".to_string(),
                version_id: None,
            },
            InstalledProject {
                provider: "modrinth".to_string(),
                project_id: "12345".to_string(),
                name: "MR Installed".to_string(),
                version_id: None,
            },
        ];

        let res = build_resolution(&g, &installed);

        assert_eq!(res.optional.len(), 2);
        assert_eq!(
            res.optional
                .iter()
                .find(|item| item.provider == "curseforge")
                .map(|item| item.name.as_str()),
            Some("CF Shared")
        );
        assert_eq!(
            res.optional
                .iter()
                .find(|item| item.provider == "modrinth")
                .map(|item| item.name.as_str()),
            Some("MR Shared")
        );
        assert_eq!(res.skipped.len(), 2);
        assert_eq!(
            res.skipped
                .iter()
                .find(|item| item.provider == "curseforge")
                .map(|item| item.name.as_str()),
            Some("CF Installed")
        );
        assert_eq!(
            res.skipped
                .iter()
                .find(|item| item.provider == "modrinth")
                .map(|item| item.name.as_str()),
            Some("MR Installed")
        );
    }

    #[test]
    fn result_items_carry_provider_for_all_sections() {
        let root = provider_node(
            "cf:root:1",
            "cf-root",
            "curseforge",
            "CF Root",
            "1.0",
            vec![
                edge_of_kind("cf:root:1", DEP_OPTIONAL, "opt"),
                req("cf:root:1", "inst", None),
                req("cf:root:1", "missing", None),
                edge_of_kind("cf:root:1", DEP_INCOMPATIBLE, "planned"),
                req("cf:root:1", "planned", Some("cf:planned:1")),
            ],
        );
        let planned = provider_node(
            "cf:planned:1",
            "planned",
            "curseforge",
            "Planned",
            "1.0",
            vec![],
        );
        let g = graph(vec![root, planned], &["cf:root:1"]);
        let installed = vec![InstalledProject {
            provider: "curseforge".to_string(),
            project_id: "inst".to_string(),
            name: "Installed".to_string(),
            version_id: None,
        }];

        let res = build_resolution(&g, &installed);

        assert!(res.install.iter().all(|item| item.provider == "curseforge"));
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.skipped[0].provider, "curseforge");
        assert_eq!(res.optional.len(), 1);
        assert_eq!(res.optional[0].provider, "curseforge");
        assert_eq!(res.conflicts.len(), 1);
        assert_eq!(res.conflicts[0].provider, "curseforge");
        assert_eq!(res.conflicts[0].reasons[0].source_provider, "curseforge");
        assert!(res
            .unresolved
            .iter()
            .any(|item| item.provider == "curseforge" && item.project_id == "missing"));
        assert!(res
            .unresolved
            .iter()
            .filter(|item| item.project_id == "missing")
            .all(|item| item.source_provider == "curseforge"));
    }

    #[test]
    fn project_key_normalizes_legacy_empty_and_case() {
        assert_eq!(ProjectKey::new("", "x").provider(), "modrinth");
        assert_eq!(
            ProjectKey::new("CurseForge", "12345").provider(),
            "curseforge"
        );
        assert_eq!(ProjectKey::new(" modrinth ", "x").project_id(), "x");
        assert_eq!(
            ProjectKey::new(" Modrinth ", "x"),
            ProjectKey::new("modrinth", "x")
        );
        assert_eq!(ProjectKey::new("", "x"), ProjectKey::new("modrinth", "x"));
        assert_ne!(
            ProjectKey::new("curseforge", "12345"),
            ProjectKey::new("modrinth", "12345")
        );
    }

    #[test]
    fn classify_compat_produces_all_four_states() {
        assert_eq!(classify_compat(true, 12, None), COMPAT_COMPATIBLE);
        assert_eq!(classify_compat(true, 0, Some(7)), COMPAT_UNVERIFIED);
        assert_eq!(classify_compat(true, 0, Some(0)), COMPAT_INCOMPATIBLE);
        assert_eq!(classify_compat(true, 0, None), COMPAT_INCOMPATIBLE);
        assert_eq!(classify_compat(false, 9, Some(9)), COMPAT_UNKNOWN);
    }

    #[test]
    fn test_manual_jar_with_local_stem_never_satisfies_catalog_dependency_by_name() {
        let required_dep = DepEdge {
            source_version_id: "v-root".to_string(),
            dep_type: DEP_REQUIRED.to_string(),
            project_id: Some("P-CATALOG-DEP".to_string()),
            version_id: None,
        };
        let mut g = graph(
            vec![
                node("v-root", "P-ROOT", "Root Mod", "1.0", vec![required_dep]),
                node("v-dep", "P-CATALOG-DEP", "Sodium", "0.5", vec![]),
            ],
            &["v-root"],
        );
        g.project_names
            .push(project_name("modrinth", "P-CATALOG-DEP", "Sodium"));

        // An unknown local jar with the same display name "Sodium" but project_id "local:sodium"
        let res = build_resolution(
            &g,
            &[InstalledProject {
                provider: "local".to_string(),
                project_id: "local:sodium".to_string(),
                name: "Sodium".to_string(),
                version_id: None,
            }],
        );

        // Must NOT skip P-CATALOG-DEP based on name! It must plan the required dependency.
        assert!(
            res.skipped.is_empty(),
            "Local unverified jar must NOT be skipped as matching dependency"
        );
        assert!(
            res.install
                .iter()
                .any(|item| item.project_id == "P-CATALOG-DEP"),
            "Catalog dependency must be planned"
        );
    }

    #[test]
    fn test_installed_content_reads_packwiz_metadata_fallback() {
        let dir = temp_dir("pw_fallback");
        let mods_dir = dir.join("mods");
        let index_dir = mods_dir.join(".index");
        std::fs::create_dir_all(&index_dir).unwrap();

        let pw_content = "filename = 'sodium-0.5.jar'\nname = 'Sodium'\n[update.modrinth]\nmod-id = 'AANobbMI'\nversion = 'v0.5.11'\n";
        std::fs::write(index_dir.join("sodium.pw.toml"), pw_content).unwrap();
        std::fs::write(mods_dir.join("sodium-0.5.jar"), b"PKdummy").unwrap();

        let installed = InstalledContent::read(&mods_dir, "sodium-0.5.jar", "mod");
        assert_eq!(installed.project_id.as_deref(), Some("AANobbMI"));
        assert_eq!(installed.project_name.as_deref(), Some("Sodium"));
        assert_eq!(installed.provider, "modrinth");
        assert_eq!(installed.version_number.as_deref(), Some("v0.5.11"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolver_skips_when_dep_edge_has_null_project_id_but_target_is_installed() {
        // Root A requires B, but the Modrinth DepEdge has project_id: None and version_id: Some("vb").
        // Node vb has project_id: "mod-b".
        // The installed list has "mod-b" installed.
        // The resolver MUST resolve the target project from vb, find it installed, and NOT plan vb!
        let dep_without_pid = DepEdge {
            source_version_id: "va".to_string(),
            dep_type: DEP_REQUIRED.to_string(),
            project_id: None,
            version_id: Some("vb".to_string()),
        };

        let g = graph(
            vec![
                node("va", "mod-a", "Mod A", "1.0", vec![dep_without_pid]),
                node("vb", "mod-b", "Mod B", "2.0", vec![]),
            ],
            &["va"],
        );

        let res = build_resolution(&g, &[installed_version("mod-b", "Mod B", "vb")]);

        // Only mod-a should be planned for install; mod-b is already installed!
        assert_eq!(plan_ids(&res), vec!["mod-a"]);
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.skipped[0].project_id, "mod-b");
        assert_eq!(res.skipped[0].name, "Mod B");
    }

    #[test]
    fn test_curseforge_and_modrinth_identical_project_ids_do_not_collide() {
        // CurseForge project 50000 is installed on disk
        let cf_installed = InstalledProject {
            provider: "curseforge".to_string(),
            project_id: "50000".to_string(),
            name: "CF Mod".to_string(),
            version_id: None,
        };

        // Modrinth root version requiring Modrinth project 50000
        let mut root = node(
            "mr:root:1",
            "mr-root",
            "Modrinth Root",
            "1.0",
            vec![req("mr:root:1", "50000", Some("mr:dep:1"))],
        );
        root.provider = "modrinth".to_string();

        let mut dep_node = node("mr:dep:1", "50000", "Modrinth Dep", "1.0", vec![]);
        dep_node.provider = "modrinth".to_string();

        let g = graph(vec![root, dep_node], &["mr:root:1"]);

        // 1. With ONLY the CurseForge mod installed, Modrinth dependency 50000 must NOT be satisfied!
        let res1 = build_resolution(&g, std::slice::from_ref(&cf_installed));
        assert_eq!(
            res1.skipped.len(),
            0,
            "CurseForge mod 50000 must not satisfy Modrinth dependency 50000"
        );
        assert!(
            res1.install.iter().any(|item| item.project_id == "50000"),
            "Modrinth dep must be installed"
        );

        // 2. When the Modrinth mod 50000 is installed, it correctly satisfies the Modrinth dependency
        let mr_installed = installed_version("50000", "MR Mod", "mr:dep:1");
        let res2 = build_resolution(&g, &[cf_installed, mr_installed]);
        assert_eq!(
            res2.skipped.len(),
            1,
            "Modrinth mod 50000 satisfies Modrinth dependency"
        );
        assert_eq!(res2.skipped[0].project_id, "50000");
        assert!(!res2.install.iter().any(|item| item.project_id == "50000"));
    }
}

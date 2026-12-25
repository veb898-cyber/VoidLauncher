use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::Semaphore;

use crate::error::{LauncherError, Result};
use crate::instances::{self, Instance, LoaderType};
use crate::modloaders;

pub const ATL_DOWNLOAD_BASE: &str = "https://download.nodecdn.net/containers/atl/";
pub const ATL_INDEX_URL: &str =
    "https://download.nodecdn.net/containers/atl/launcher/json/packsnew.json";
/// Pack icons are served as static files keyed by the pack's safe name
/// (lowercased); the packs index itself carries no icon field.
pub const ATL_IMAGES_BASE: &str = "https://download.nodecdn.net/containers/atl/launcher/images";

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct AtPackVersion {
    pub version: String,
    pub minecraft: String,
    #[serde(default)]
    pub is_recommended: bool,
    #[serde(default)]
    pub can_update: bool,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct AtPack {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Pack icon from the ATL index (base64 PNG, may include the data: prefix).
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub versions: Vec<AtPackVersion>,
}

impl AtPack {
    pub fn safe_name(&self) -> String {
        self.name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect()
    }

    /// CDN URL of the pack icon (mirrors ATLauncher's own `<safe name>.png`
    /// layout). Not every pack has an image on the CDN; the UI falls back to
    /// a placeholder when the URL 404s.
    pub fn icon_url(&self) -> String {
        format!(
            "{}/{}.png",
            ATL_IMAGES_BASE,
            self.safe_name().to_lowercase()
        )
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct AtLoaderMetadata {
    pub minecraft: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub loader: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AtLoader {
    #[serde(rename = "type")]
    pub type_: String,
    #[serde(default)]
    pub metadata: Option<AtLoaderMetadata>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct AtMod {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub md5: Option<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub filesize: Option<u64>,
    #[serde(rename = "type", default)]
    pub type_: String,
    #[serde(default)]
    pub download: String,
    #[serde(default)]
    pub client: bool,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub library: bool,
    /// ATLauncher `extractTo`: destination class (`root`, `mods`,
    /// `coremods`) for an `extract` mod. It is NOT a folder inside the
    /// archive; `extractFolder` is.
    #[serde(default, alias = "extractTo")]
    pub extract_to: Option<String>,
    /// ATLauncher `extractFolder`: path inside the downloaded archive whose
    /// contents are copied to `extract_to`.
    #[serde(default, alias = "extractFolder")]
    pub extract_folder: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AtConfigsZip {
    #[serde(default)]
    pub filesize: Option<u64>,
    #[serde(default)]
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AtPackVersionDetail {
    pub version: String,
    pub minecraft: String,
    #[serde(default)]
    pub loader: Option<AtLoader>,
    #[serde(default)]
    pub mods: Vec<AtMod>,
    #[serde(default)]
    pub configs: Option<AtConfigsZip>,
    #[allow(dead_code)]
    #[serde(default)]
    pub main_class: Option<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub memory: Option<u64>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtModpackEntry {
    pub id: u64,
    pub name: String,
    pub safe_name: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub versions: Vec<AtPackVersion>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtVersionDetailEntry {
    pub version: String,
    pub minecraft: String,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub mods: Vec<AtMod>,
    pub has_configs: bool,
}

static PACKS_CACHE: OnceLock<tokio::sync::Mutex<Option<Vec<AtPack>>>> = OnceLock::new();
static ATL_CACHE_DIR: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn packs_cache() -> &'static tokio::sync::Mutex<Option<Vec<AtPack>>> {
    PACKS_CACHE.get_or_init(|| tokio::sync::Mutex::new(None))
}

/// Set the data dir used to persist the packs index (called at startup).
pub fn set_atl_cache_dir(dir: PathBuf) {
    *ATL_CACHE_DIR
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap() = Some(dir);
}

fn atl_cache_file() -> Option<PathBuf> {
    ATL_CACHE_DIR
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap()
        .as_ref()
        .map(|d| d.join("atl_packs_cache.json"))
}

fn read_packs_from_disk() -> Option<Vec<AtPack>> {
    let path = atl_cache_file()?;
    let data = std::fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn write_packs_to_disk(packs: &[AtPack]) {
    if let Some(path) = atl_cache_file() {
        if let Ok(json) = serde_json::to_string(packs) {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, json);
        }
    }
}

const ATL_RETRY_DELAYS_MS: [u64; 3] = [500, 1000, 2000];

pub async fn fetch_packs() -> Result<Vec<AtPack>> {
    {
        let cache = packs_cache().lock().await;
        if let Some(packs) = cache.as_ref() {
            return Ok(packs.clone());
        }
    }
    crate::download::ensure_proxy_resolved().await;
    let client = crate::download::global_http_client()?;
    let mut last_err = None;
    for attempt in 0..=ATL_RETRY_DELAYS_MS.len() {
        match crate::download::send_with_fallback(
            client
                .get(ATL_INDEX_URL)
                .timeout(std::time::Duration::from_secs(20)),
        )
        .await
        {
            Ok(resp) => {
                if !resp.status().is_success() {
                    last_err = Some(LauncherError::Download(format!(
                        "ATLauncher packs index returned {}",
                        resp.status()
                    )));
                } else {
                    match resp.json::<Vec<AtPack>>().await {
                        Ok(packs) => {
                            let packs = with_icon_urls(packs);
                            write_packs_to_disk(&packs);
                            let mut cache = packs_cache().lock().await;
                            *cache = Some(packs.clone());
                            return Ok(packs);
                        }
                        Err(e) => last_err = Some(LauncherError::Network(e)),
                    }
                }
            }
            Err(e) => last_err = Some(LauncherError::Network(e)),
        }
        if let Some(&delay_ms) = ATL_RETRY_DELAYS_MS.get(attempt) {
            crate::events::emit_fetch_retry(
                "atlauncher",
                attempt + 2,
                ATL_RETRY_DELAYS_MS.len() + 1,
                "Retrying ATLauncher packs index",
            );
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
    }
    if let Some(cached) = read_packs_from_disk() {
        let cached = with_icon_urls(cached);
        let mut cache = packs_cache().lock().await;
        *cache = Some(cached.clone());
        return Ok(cached);
    }
    Err(last_err.unwrap_or_else(|| {
        LauncherError::Download("ATLauncher packs index download failed".to_string())
    }))
}

fn with_icon_urls(mut packs: Vec<AtPack>) -> Vec<AtPack> {
    for pack in packs.iter_mut() {
        if pack.icon.is_none() {
            pack.icon = Some(pack.icon_url());
        }
    }
    packs
}

pub async fn fetch_version_detail(safe_name: &str, version: &str) -> Result<AtPackVersionDetail> {
    let url = format!(
        "{}packs/{}/versions/{}/Configs.json",
        ATL_DOWNLOAD_BASE, safe_name, version
    );
    crate::download::ensure_proxy_resolved().await;
    let client = crate::download::global_http_client()?;
    let mut last_err = None;
    for attempt in 0..=ATL_RETRY_DELAYS_MS.len() {
        match crate::download::send_with_fallback(
            client.get(&url).timeout(std::time::Duration::from_secs(20)),
        )
        .await
        {
            Ok(resp) => {
                if !resp.status().is_success() {
                    last_err = Some(LauncherError::Download(format!(
                        "ATLauncher Configs.json returned {} for {}",
                        resp.status(),
                        url
                    )));
                } else {
                    match resp.json::<AtPackVersionDetail>().await {
                        Ok(detail) => return Ok(detail),
                        Err(e) => last_err = Some(LauncherError::Network(e)),
                    }
                }
            }
            Err(e) => last_err = Some(LauncherError::Network(e)),
        }
        if let Some(&delay_ms) = ATL_RETRY_DELAYS_MS.get(attempt) {
            crate::events::emit_fetch_retry(
                "atlauncher",
                attempt + 2,
                ATL_RETRY_DELAYS_MS.len() + 1,
                "Retrying ATLauncher pack info",
            );
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
    }
    Err(last_err.unwrap_or_else(|| {
        LauncherError::Download(format!("ATLauncher Configs.json download failed: {}", url))
    }))
}

fn loader_enum(type_: &str) -> Option<LoaderType> {
    match type_.to_lowercase().as_str() {
        "fabric" => Some(LoaderType::Fabric),
        "forge" => Some(LoaderType::Forge),
        "neoforge" => Some(LoaderType::NeoForge),
        _ => None,
    }
}

fn loader_display_name(type_: &str) -> &str {
    match type_.to_lowercase().as_str() {
        "fabric" => "Fabric",
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        _ => type_,
    }
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ModpackProgressPayload {
    pub stage: String,
    pub current: usize,
    pub total: usize,
    pub message: String,
}

fn emit_progress(
    app: Option<&AppHandle>,
    stage: &str,
    current: usize,
    total: usize,
    message: &str,
) {
    if let Some(app) = app {
        let _ = app.emit(
            "import-progress",
            ModpackProgressPayload {
                stage: stage.to_string(),
                current,
                total,
                message: message.to_string(),
            },
        );
    }
}

fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "mod".to_string()
    } else {
        trimmed.to_string()
    }
}

fn mod_dest_dir(type_: &str) -> Option<&'static str> {
    match type_.to_lowercase().as_str() {
        "mods" | "dependency" | "ic2lib" | "denlib" | "jar" => Some("mods"),
        "coremods" => Some("coremods"),
        "resourcepack" => Some("resourcepacks"),
        "texturepack" => Some("texturepacks"),
        "shaderpack" => Some("shaderpacks"),
        "datapack" => Some("datapacks"),
        "plugins" => Some("plugins"),
        _ => None,
    }
}

fn write_atl_sidecar(dest: &Path, name: &str, version: Option<&str>) {
    let filename = dest.file_name().and_then(|n| n.to_str()).unwrap_or(name);
    // Sidecar lives next to the content file (mods/, resourcepacks/,
    // shaderpacks/) so list_packs / list_mods can find it — not always in mods/.
    let content_dir = dest.parent().unwrap_or_else(|| Path::new("."));
    let sidecar = serde_json::json!({
        "provider": "atlauncher",
        "project_name": name,
        "version_number": version,
    });
    let path = instances::sidecar_meta_path(content_dir, filename);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, sidecar.to_string());
}

fn verify_md5(path: &Path, expected: &str) -> bool {
    use md5::Digest;
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let hash = format!("{:x}", md5::Md5::digest(&bytes));
    hash == expected.to_lowercase()
}

/// An existing ATLauncher file may only be skipped when its publisher MD5
/// matches. A same-named stale/corrupt file is not "already installed", and a
/// missing checksum cannot make an existing file trusted.
fn atl_existing_file_is_current(dest: &Path, m: &AtMod) -> bool {
    if m.optional || !dest.is_file() {
        return false;
    }
    m.md5
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_some_and(|md5| verify_md5(dest, md5))
}

async fn download_atl_mod(m: &AtMod, dest: &Path, client: &reqwest::Client) -> Result<()> {
    // ATLauncher publishes an MD5, not a SHA-1/SHA-256. This is a separate
    // legacy publisher-hash category; a missing checksum must not silently
    // turn into an unverified download.
    let md5 = m
        .md5
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            LauncherError::Instance(format!(
                "ATLauncher file {} has no publisher MD5; refusing to download it",
                m.name
            ))
        })?;
    let url = match m.download.as_str() {
        "server" => m
            .url
            .as_ref()
            .map(|u| format!("{}{}", ATL_DOWNLOAD_BASE, u)),
        "direct" => m.url.clone(),
        _ => None,
    }
    .ok_or_else(|| LauncherError::Instance(format!("No downloadable URL for {}", m.name)))?;

    if !crate::is_allowed_download_host(&url) {
        return Err(LauncherError::Download(format!(
            "Host not in allowlist: {}",
            url
        )));
    }

    if dest.exists() && verify_md5(dest, md5) {
        return Ok(());
    }

    let resp = crate::download::send_with_fallback(
        client.get(&url).timeout(std::time::Duration::from_secs(60)),
    )
    .await?;
    if !resp.status().is_success() {
        return Err(LauncherError::Download(format!(
            "Download returned {} for {}",
            resp.status(),
            url
        )));
    }
    let bytes = resp.bytes().await?;
    let Some(parent) = dest.parent() else {
        return Err(LauncherError::Download(format!(
            "Destination {} has no parent directory",
            dest.display()
        )));
    };
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(
        ".voidlauncher-atl-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(&staging, &bytes)?;
    publish_atl_staged_file(dest, &staging, md5, &m.name)
}

/// Verify and publish an ATLauncher download without ever overwriting the
/// previous file before the publisher MD5 has passed. A mismatch or a failed
/// publish removes the staging file and leaves/restores the old content.
fn publish_atl_staged_file(dest: &Path, staging: &Path, md5: &str, name: &str) -> Result<()> {
    if !verify_md5(staging, md5) {
        let _ = std::fs::remove_file(staging);
        return Err(LauncherError::Download(format!(
            "MD5 mismatch for {}",
            name
        )));
    }
    let Some(parent) = dest.parent() else {
        let _ = std::fs::remove_file(staging);
        return Err(LauncherError::Download(format!(
            "Destination {} has no parent directory",
            dest.display()
        )));
    };
    let filename = dest
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .ok_or_else(|| LauncherError::Download("Invalid ATLauncher destination".to_string()))?;
    let _transaction_guard = instances::ContentTransactionGuard::begin(parent);
    let stashed = match instances::stash_old_content_files(parent, filename) {
        Ok(stashed) => stashed,
        Err(error) => {
            let _ = std::fs::remove_file(staging);
            return Err(LauncherError::Download(format!(
                "Cannot park the previous ATLauncher file: {error}"
            )));
        }
    };
    if let Err(error) = std::fs::rename(staging, dest) {
        instances::restore_stashed_files(&stashed);
        let _ = std::fs::remove_file(staging);
        return Err(LauncherError::Download(format!(
            "Cannot publish ATLauncher file {}: {error}",
            name
        )));
    }
    instances::discard_stashed_files(&stashed);
    Ok(())
}

/// Install an ATLauncher pack by id + version into a new instance.
pub async fn install_atlauncher_pack(
    instances_dir: &Path,
    libraries_dir: &Path,
    versions_dir: &Path,
    pack_id: u64,
    version: &str,
    instance_name: &str,
    app: Option<&AppHandle>,
) -> Result<Instance> {
    emit_progress(app, "indexing", 0, 1, "Fetching pack index...");
    let packs = fetch_packs().await?;
    let pack = packs.iter().find(|p| p.id == pack_id).ok_or_else(|| {
        LauncherError::Instance(format!("Pack {} not found in ATLauncher index", pack_id))
    })?;
    let safe_name = pack.safe_name();

    emit_progress(
        app,
        "reading",
        0,
        1,
        &format!("Reading {} {}...", pack.name, version),
    );
    let detail = fetch_version_detail(&safe_name, version).await?;

    let loader_type = detail
        .loader
        .as_ref()
        .map(|l| l.type_.clone())
        .unwrap_or_default();
    let loader_enum = loader_enum(&loader_type);
    let loader_version = detail
        .loader
        .as_ref()
        .and_then(|l| l.metadata.as_ref())
        .and_then(|m| {
            m.version
                .as_deref()
                .or(m.loader.as_deref())
                .map(|s| s.to_string())
        });

    let target_dir = instances_dir.join(instance_name);
    let mc_dir = target_dir.join(".minecraft");
    // Version strings become paths during launch — reject unsafe pack metadata
    // before creating any files. The caller reserves the target directory
    // atomically (`import_with_cleanup`), so concurrent installs of the same
    // name cannot both proceed and the cleanup paths below only ever see this
    // operation's own files.
    crate::import::validate_import_versions(&detail.minecraft, loader_version.as_deref())?;
    std::fs::create_dir_all(&mc_dir)?;

    let mut instance = Instance {
        id: uuid::Uuid::new_v4().to_string(),
        display_name: None,
        name: instance_name.to_string(),
        mc_version: detail.minecraft.clone(),
        loader: loader_enum.clone().unwrap_or(LoaderType::Vanilla),
        loader_version: loader_version.clone(),
        loader_profile: None,
        memory_mb: Some(crate::config::recommended_memory_mb(
            crate::config::detect_total_ram_mb(),
        )),
        jvm_args: None,
        gc_preset: Some("standard".to_string()),
        java_path: None,
        resolution: None,
        icon: None,
        banner: None,
        created_at: chrono::Utc::now().to_rfc3339(),
        last_played: None,
        play_time_seconds: 0,
        notes: format!(
            "Installed from ATLauncher pack '{}' (v{})",
            pack.name, version
        ),
    };

    // Install the mod loader (if any) so the pack runs immediately.
    if let (Some(lt), Some(lv)) = (loader_enum, &loader_version) {
        if lt != LoaderType::Vanilla {
            emit_progress(
                app,
                "loader",
                0,
                1,
                &format!("Installing {} {}...", loader_display_name(&loader_type), lv),
            );
            match modloaders::install_loader(
                loader_display_name(&loader_type),
                &detail.minecraft,
                lv,
                libraries_dir,
                versions_dir,
                app,
            )
            .await
            {
                Ok(profile) => instance.loader_profile = Some(profile),
                Err(e) => {
                    // A broken loader install must fail the whole import — the
                    // instance would otherwise be saved and reported as
                    // "installed" while it cannot actually launch. Clean up the
                    // partially created instance directory first.
                    let _ = std::fs::remove_dir_all(&target_dir);
                    return Err(LauncherError::ModLoader(format!(
                        "Failed to install {} {} for pack '{}': {}",
                        loader_display_name(&loader_type),
                        lv,
                        pack.name,
                        e
                    )));
                }
            }
        }
    }

    // Configs.zip (pack configs/scripts) — verified by SHA1 from the manifest.
    if let Some(configs) = &detail.configs {
        if let Some(sha1) = &configs.sha1 {
            if !sha1.is_empty() {
                emit_progress(app, "configs", 0, 1, "Downloading pack configs...");
                let zip_path = target_dir.join(".tmp-configs.zip");
                let configs_url = format!(
                    "{}packs/{}/versions/{}/Configs.zip",
                    ATL_DOWNLOAD_BASE, safe_name, version
                );
                let dl = match configs.filesize {
                    Some(size) if size > 0 => {
                        crate::download::download_file_sized(&configs_url, &zip_path, sha1, size)
                            .await
                    }
                    _ => crate::download::download_file(&configs_url, &zip_path, sha1).await,
                };
                match dl {
                    Ok(()) => {
                        if let Err(e) = crate::import::extract_zip_to_dir(&zip_path, &mc_dir) {
                            // Pack configs are core content (configs/scripts/
                            // quests) — a failed extraction leaves a broken
                            // pack, so fail the install instead of shipping it.
                            let _ = std::fs::remove_file(&zip_path);
                            let _ = std::fs::remove_dir_all(&target_dir);
                            return Err(LauncherError::Instance(format!(
                                "Failed to extract pack configs for '{}': {}",
                                pack.name, e
                            )));
                        }
                        let _ = std::fs::remove_file(&zip_path);
                    }
                    Err(e) => {
                        // Same reasoning: silently skipping the configs made
                        // the instance launch-only and looked "installed".
                        let _ = std::fs::remove_file(&zip_path);
                        let _ = std::fs::remove_dir_all(&target_dir);
                        return Err(LauncherError::Download(format!(
                            "Failed to download pack configs for '{}': {}",
                            pack.name, e
                        )));
                    }
                }
            }
        }
    }

    // Download mods (client-side, non-hidden, with concurrency 4).
    let client_mods: Vec<&AtMod> = detail
        .mods
        .iter()
        .filter(|m| {
            // `hidden` only hides the mod in ATLauncher's chooser; the mod is
            // still selected and installed. Filtering it out leaves packs
            // without their hidden libraries/dependencies.
            m.client
                && m.download != "browser"
                && !matches!(
                    m.type_.to_lowercase().as_str(),
                    "forge" | "neoforge" | "fabric"
                )
        })
        .collect();
    let total = client_mods.len();
    emit_progress(
        app,
        "downloading-mods",
        0,
        total,
        &format!("Preparing {} mods...", total),
    );

    let semaphore = Arc::new(Semaphore::new(4));
    let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // All four parallel download/extract workers share one operation budget:
    // byte/file/path limits and destination claims cover the whole pack, not
    // four independent per-mod budgets.
    let operation_budget = Arc::new(crate::import::ExtractBudget::new());
    let mut tasks = Vec::with_capacity(total);
    for m in client_mods {
        let sem = semaphore.clone();
        let completed = completed.clone();
        let mc_dir = mc_dir.clone();
        let app_owned = app.cloned();
        let operation_budget = operation_budget.clone();
        let m = m.clone();
        tasks.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.map_err(|e| format!("Semaphore error: {}", e))?;
            let file_name = m
                .file
                .clone()
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| {
                    m.url
                        .as_ref()
                        .and_then(|u| u.rsplit('/').next())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| safe_filename(&m.name))
                });
            let file_name = safe_filename(&file_name);
            let extract_spec = crate::import::atl_extract_spec(
                &m.type_,
                m.extract_to.as_deref(),
                m.extract_folder.as_deref(),
            );
            let is_extract = extract_spec.is_some();
            // Extraction inputs are not content: unpack them from a temporary
            // directory so a failed extraction never leaves a stray .zip in
            // mods/ (where some loaders would try to read it).
            let dest_dir = if is_extract {
                mc_dir.join(".atl-tmp")
            } else {
                mod_dest_dir(&m.type_)
                    .map(|d| mc_dir.join(d))
                    .unwrap_or_else(|| mc_dir.join("mods"))
            };
            let dest = if is_extract {
                dest_dir.join(format!(
                    "{}-{}",
                    uuid::Uuid::new_v4().simple(),
                    file_name
                ))
            } else {
                dest_dir.join(&file_name)
            };
            if !is_extract && atl_existing_file_is_current(&dest, &m) {
                let done = completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if let Some(ref a) = app_owned {
                    let _ = a.emit(
                        "import-progress",
                        ModpackProgressPayload {
                            stage: "downloading-mods".into(),
                            current: done,
                            total,
                            message: format!("Skipped {}", m.name),
                        },
                    );
                }
                return Ok::<(), String>(());
            }
            if !is_extract {
                let relative = dest
                    .strip_prefix(&mc_dir)
                    .map_err(|_| "ATLauncher destination escaped the instance".to_string())?;
                let relative = relative
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                operation_budget
                    .claim_path(&relative)
                    .map_err(|e| format!("ATLauncher destination conflict for {}: {e}", m.name))?;
            }
            let client = crate::download::global_http_client()
                .map_err(|e| format!("HTTP client error: {}", e))?;
            let result = download_atl_mod(&m, &dest, &client).await;
            match result {
                Ok(()) => {
                    if let Some(spec) = extract_spec {
                        let staging = mc_dir.join(format!(
                            ".atl-tmp/staging-{}",
                            uuid::Uuid::new_v4().simple()
                        ));
                        let stage_result = (|| -> std::result::Result<(), String> {
                            std::fs::create_dir_all(&staging)
                                .map_err(|e| format!("Cannot create extraction staging: {e}"))?;
                            crate::import::atl_extract_mod_archive(
                                &dest,
                                &spec,
                                &staging,
                                &mc_dir,
                                &operation_budget,
                            )
                            .map_err(|e| e.to_string())
                        })();
                        let _ = std::fs::remove_file(&dest);
                        let _ = std::fs::remove_dir_all(&staging);
                        if let Err(e) = stage_result {
                            return Err(format!(
                                "Failed to extract ATLauncher mod {}: {}",
                                m.name, e
                            ));
                        }
                    } else {
                        write_atl_sidecar(&dest, &m.name, m.version.as_deref());
                    }
                    let done = completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if let Some(ref a) = app_owned {
                        let _ = a.emit(
                            "import-progress",
                            ModpackProgressPayload {
                                stage: "downloading-mods".into(),
                                current: done,
                                total,
                                message: format!("Downloaded {}", m.name),
                            },
                        );
                    }
                    Ok(())
                }
                Err(e) => {
                    tracing::warn!(target: "launcher", "ATL mod download failed for {}: {}", m.name, e);
                    let done = completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if let Some(ref a) = app_owned {
                        let _ = a.emit(
                            "import-progress",
                            ModpackProgressPayload {
                                stage: "downloading-mods".into(),
                                current: done,
                                total,
                                message: format!("Failed {}", m.name),
                            },
                        );
                    }
                    Err(format!("{}: {}", m.name, e))
                }
            }
        }));
    }

    // Collect failures instead of discarding them: an import that "succeeds"
    // with half the mods missing is worse than a clear error.
    let mut failed: Vec<String> = Vec::new();
    for t in tasks {
        match t.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => failed.push(e),
            Err(e) => failed.push(format!("task panicked: {}", e)),
        }
    }
    if !failed.is_empty() {
        let _ = std::fs::remove_dir_all(&target_dir);
        return Err(LauncherError::Download(format!(
            "Failed to download {} of {} mods for '{}': {}",
            failed.len(),
            total,
            pack.name,
            failed.join("; ")
        )));
    }
    let _ = std::fs::remove_dir_all(mc_dir.join(".atl-tmp"));

    instances::save_instance_reserved(instances_dir, &instance, None)?;
    // The terminal "done" event is emitted by the command layer after
    // `prepare_instance_files` — the progress UI stays live until game files
    // and assets are downloaded too.
    tracing::info!(target: "launcher", "Installed ATLauncher pack '{}' as '{}'", pack.name, instance_name);
    Ok(instance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_name_strips_non_alphanumeric() {
        let pack = AtPack {
            id: 1,
            name: "Ye Olde Times (Pack)".to_string(),
            description: None,
            icon: None,
            versions: vec![],
        };
        assert_eq!(pack.safe_name(), "YeOldeTimesPack");
    }

    #[test]
    fn loader_enum_maps_known_types() {
        assert_eq!(loader_enum("forge"), Some(LoaderType::Forge));
        assert_eq!(loader_enum("neoforge"), Some(LoaderType::NeoForge));
        assert_eq!(loader_enum("fabric"), Some(LoaderType::Fabric));
        assert_eq!(loader_enum("quilt"), None);
        assert_eq!(loader_enum(""), None);
    }

    #[test]
    fn mod_dest_dir_maps_types() {
        assert_eq!(mod_dest_dir("mods"), Some("mods"));
        assert_eq!(mod_dest_dir("dependency"), Some("mods"));
        assert_eq!(mod_dest_dir("ic2lib"), Some("mods"));
        assert_eq!(mod_dest_dir("denlib"), Some("mods"));
        assert_eq!(mod_dest_dir("coremods"), Some("coremods"));
        assert_eq!(mod_dest_dir("jar"), Some("mods"));
        assert_eq!(mod_dest_dir("resourcepack"), Some("resourcepacks"));
        assert_eq!(mod_dest_dir("texturepack"), Some("texturepacks"));
        assert_eq!(mod_dest_dir("shaderpack"), Some("shaderpacks"));
        assert_eq!(mod_dest_dir("datapack"), Some("datapacks"));
        assert_eq!(mod_dest_dir("forge"), None);
        assert_eq!(mod_dest_dir("extract"), None);
    }

    #[test]
    fn atl_extract_spec_uses_upstream_field_semantics() {
        let extract =
            crate::import::atl_extract_spec("extract", Some("mods"), Some("payload/inside"))
                .expect("extract type");
        assert_eq!(extract.kind, crate::import::AtlModKind::Extract);
        assert_eq!(extract.extract_to.as_deref(), Some("mods"));
        assert_eq!(extract.extract_folder.as_deref(), Some("payload/inside"));
        assert_eq!(
            crate::import::atl_extract_spec("texturepackextract", None, None)
                .expect("texture pack")
                .kind,
            crate::import::AtlModKind::TexturePackExtract
        );
        assert_eq!(
            crate::import::atl_extract_spec("resourcepackextract", None, None)
                .expect("resource pack")
                .kind,
            crate::import::AtlModKind::ResourcePackExtract
        );
        assert!(crate::import::atl_extract_spec("mods", Some("mods"), None).is_none());
    }

    #[tokio::test]
    async fn atl_download_without_md5_is_rejected_before_network() {
        let file = AtMod {
            name: "No Hash".into(),
            version: None,
            url: Some("https://example.invalid/mod.jar".into()),
            file: None,
            md5: None,
            filesize: None,
            type_: "mods".into(),
            download: "direct".into(),
            client: true,
            optional: false,
            recommended: false,
            hidden: false,
            library: false,
            extract_to: None,
            extract_folder: None,
        };
        let dest = std::env::temp_dir().join(format!(
            "vl_atl_no_hash_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let error = download_atl_mod(&file, &dest, &reqwest::Client::new())
            .await
            .expect_err("missing publisher MD5 must fail");
        assert!(error.to_string().contains("MD5"), "got: {error}");
        assert!(!dest.exists());
    }

    #[test]
    fn atl_md5_mismatch_keeps_old_file_and_removes_staging() {
        let dir = std::env::temp_dir().join(format!(
            "vl_atl_mismatch_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("mod.jar");
        std::fs::write(&dest, b"old-content").unwrap();
        let staging = dir.join(".voidlauncher-atl-staging");
        std::fs::write(&staging, b"new-content").unwrap();

        let error = publish_atl_staged_file(&dest, &staging, &"0".repeat(32), "Test Mod")
            .expect_err("a wrong MD5 must fail");
        assert!(error.to_string().contains("MD5 mismatch"), "got: {error}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"old-content");
        assert!(!staging.exists(), "staging must not survive the mismatch");
        assert!(
            !dir.join(format!("mod.jar{}", crate::instances::STASH_SUFFIX))
                .exists(),
            "the old file must never be parked on a mismatch"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atl_md5_match_replaces_old_file_and_discards_park() {
        let dir = std::env::temp_dir().join(format!(
            "vl_atl_replace_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("mod.jar");
        std::fs::write(&dest, b"old-content").unwrap();
        let staging = dir.join(".voidlauncher-atl-staging");
        std::fs::write(&staging, b"new-content").unwrap();
        use md5::Digest;
        let md5 = format!("{:x}", md5::Md5::digest(b"new-content"));

        publish_atl_staged_file(&dest, &staging, &md5, "Test Mod").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new-content");
        assert!(!staging.exists());
        assert!(
            !dir.join(format!("mod.jar{}", crate::instances::STASH_SUFFIX))
                .exists(),
            "a successful publish must discard the parked old file"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_atl_file_is_only_skipped_when_its_md5_matches() {
        let dir = std::env::temp_dir().join(format!(
            "vl_atl_existing_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("mod.jar");
        std::fs::write(&dest, b"").unwrap();
        let empty_md5 = "d41d8cd98f00b204e9800998ecf8427e";
        let mut file = AtMod {
            name: "Existing".into(),
            version: None,
            url: Some("https://example.invalid/mod.jar".into()),
            file: None,
            md5: Some(empty_md5.into()),
            filesize: None,
            type_: "mods".into(),
            download: "direct".into(),
            client: true,
            optional: false,
            recommended: false,
            hidden: false,
            library: false,
            extract_to: None,
            extract_folder: None,
        };

        assert!(atl_existing_file_is_current(&dest, &file));
        file.md5 = Some("0".repeat(32));
        assert!(!atl_existing_file_is_current(&dest, &file));
        file.md5 = None;
        assert!(!atl_existing_file_is_current(&dest, &file));
        file.md5 = Some(empty_md5.into());
        file.optional = true;
        assert!(!atl_existing_file_is_current(&dest, &file));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_configs_json_detail() {
        let json = r#"{
            "version": "5.0.1",
            "minecraft": "1.21.1",
            "loader": {
                "type": "neoforge",
                "choose": false,
                "metadata": {"minecraft": "1.21.1", "version": "21.1.83", "rawVersion": "21.1.83", "loader": ""},
                "className": "com.atlauncher.data.loaders.neoforge.NeoForgeLoader"
            },
            "configs": {"filesize": 1234, "sha1": "abc123"},
            "mods": [
                {"name": "Example Mod", "version": "1.0", "url": "mods/example.jar", "file": "example.jar",
                 "md5": "d41d8cd98f00b204e9800998ecf8427e", "filesize": 42, "type": "mods",
                 "download": "server", "client": true, "optional": false, "recommended": true, "hidden": false,
                 "library": false}
            ]
        }"#;
        let detail: AtPackVersionDetail = serde_json::from_str(json).unwrap();
        assert_eq!(detail.minecraft, "1.21.1");
        assert_eq!(detail.loader.as_ref().unwrap().type_, "neoforge");
        assert_eq!(
            detail
                .loader
                .as_ref()
                .unwrap()
                .metadata
                .as_ref()
                .unwrap()
                .version
                .as_deref(),
            Some("21.1.83")
        );
        assert_eq!(
            detail.configs.as_ref().unwrap().sha1.as_deref(),
            Some("abc123")
        );
        assert_eq!(detail.mods.len(), 1);
        let m = &detail.mods[0];
        assert_eq!(m.name, "Example Mod");
        assert_eq!(m.type_, "mods");
        assert_eq!(m.download, "server");
        assert!(m.client);
    }

    #[test]
    fn parses_modern_fabric_loader_metadata() {
        let json = r#"{
            "version": "1.21.11-1",
            "minecraft": "1.21.11",
            "loader": {
                "type": "fabric",
                "metadata": {"minecraft": "1.21.11", "loader": "0.18.4"}
            }
        }"#;
        let detail: AtPackVersionDetail = serde_json::from_str(json).unwrap();
        assert_eq!(detail.loader.as_ref().unwrap().type_, "fabric");
        assert_eq!(
            detail
                .loader
                .as_ref()
                .unwrap()
                .metadata
                .as_ref()
                .unwrap()
                .loader
                .as_deref(),
            Some("0.18.4")
        );
    }
}

use crate::error::{LauncherError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// Uncomment to always return hardcoded versions (skip API)
// const FORCE_STATIC_VERSIONS: bool = true;

#[derive(Debug, Clone, Serialize)]
pub struct JavaDownloadProgress {
    pub major_version: u32,
    pub percent: f64,
    pub stage: String,
    pub message: String,
}

/// Managed Java runtime info
///
/// `arch` defaults for records from older launcher builds that serialized
/// this struct before arch detection existed.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ManagedJavaRuntime {
    pub major_version: u32,
    pub path: PathBuf,
    pub version: String,
    pub vendor: String,
    pub is_64bit: bool,
    #[serde(default)]
    pub arch: crate::java::JavaArch,
}

/// Available Java version from Adoptium API
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AvailableJavaVersion {
    pub major_version: u32,
    pub label: String,
}

/// Security baseline state of one managed Java runtime.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JavaSecurityStatus {
    /// The installed version is the newest GA release of its branch.
    UpToDate,
    /// Adoptium publishes a newer GA release for this branch.
    UpdateAvailable,
    /// The installed version or the latest release could not be interpreted.
    Unknown,
    /// The update server could not be reached or returned a transient error.
    /// This is a network/provider problem, not evidence that the runtime is
    /// unsafe or that an update exists.
    Unavailable,
    /// The server returned unusable data (invalid/unexpected metadata).
    Error,
}

/// UI-facing security status for a managed runtime. "Up to date" means only
/// that Adoptium's current GA release is not newer; it is not a claim that the
/// JVM has no undisclosed vulnerabilities.
#[derive(Debug, Clone, Serialize)]
pub struct ManagedJavaSecurity {
    pub major_version: u32,
    pub installed_version: String,
    pub latest_version: Option<String>,
    pub status: JavaSecurityStatus,
    pub source: &'static str,
    pub error: Option<String>,
}

/// Adoptium API response used to resolve the binary package and checksum.
#[derive(Debug, Clone, Deserialize)]
struct AdoptiumVersionData {
    binaries: Vec<AdoptiumBinary>,
}

#[derive(Debug, Clone, Deserialize)]
struct AdoptiumBinary {
    architecture: String,
    #[serde(rename = "os")]
    os_name: String,
    #[serde(rename = "image_type")]
    image_type: String,
    package: Option<AdoptiumPackage>,
    installer: Option<AdoptiumPackage>,
}

#[derive(Debug, Clone, Deserialize)]
struct AdoptiumPackage {
    link: String,
    // Integrity metadata the Adoptium API publishes on the ZIP/MSI object
    // itself (SHA-256 hex of the exact file referenced by `link`).
    checksum: Option<String>,
    name: String,
}

const ADOPTIUM_API: &str = "https://api.adoptium.net/v3";
/// Adoptium release binaries are also published through the official
/// `adoptium/temurin<N>-binaries` GitHub repositories. Used only as a read-only
/// fallback when the Adoptium API is unavailable: release tags come from the
/// lightweight `/releases/latest` redirect (no large release JSON), and the
/// exact Windows x64 ZIP is verified against its official `.sha256.txt` asset.
const ADOPTIUM_GITHUB_REPOS: &str = "https://github.com/adoptium";
const MANAGED_JAVA_DIR: &str = "java";

/// The settings page checks all installed runtimes concurrently. Keep each
/// probe bounded so an unreachable provider cannot leave the UI waiting for
/// minutes: at most 8s on the primary lightweight endpoint and 6s on the
/// official fallback (the outer 15s deadline also covers parsing/overhead).
const JAVA_RELEASE_CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const ADOPTIUM_RELEASE_METADATA_TIMEOUT: Duration = Duration::from_secs(8);
const GITHUB_RELEASE_METADATA_TIMEOUT: Duration = Duration::from_secs(6);
/// Bound for fetching the tiny official `.sha256.txt` asset from GitHub.
const GITHUB_ASSET_METADATA_TIMEOUT: Duration = Duration::from_secs(15);

/// Test-only per-major source overrides used by the full download-path tests
/// below. Production builds always use `ADOPTIUM_API` and
/// `ADOPTIUM_GITHUB_REPOS`; the override map is compiled out in non-test
/// builds and is keyed by major so parallel tests never affect each other.
#[cfg(test)]
type TestSourceBaseMap = HashMap<u32, (String, String)>;

#[cfg(test)]
fn test_source_bases() -> &'static Mutex<TestSourceBaseMap> {
    static BASES: OnceLock<Mutex<TestSourceBaseMap>> = OnceLock::new();
    BASES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
fn test_clients() -> &'static Mutex<HashMap<u32, reqwest::Client>> {
    static CLIENTS: OnceLock<Mutex<HashMap<u32, reqwest::Client>>> = OnceLock::new();
    CLIENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
fn test_client_for_major(major_version: u32) -> Option<reqwest::Client> {
    test_clients()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&major_version)
        .cloned()
}

fn adoptium_api_base(major_version: u32) -> String {
    #[cfg(test)]
    {
        let overridden = test_source_bases()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&major_version)
            .map(|(adoptium, _)| adoptium.clone());
        if let Some(base) = overridden {
            return base;
        }
    }
    let _ = major_version;
    ADOPTIUM_API.to_string()
}

fn github_repos_base(major_version: u32) -> String {
    #[cfg(test)]
    {
        let overridden = test_source_bases()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&major_version)
            .map(|(_, github)| github.clone());
        if let Some(base) = overridden {
            return base;
        }
    }
    let _ = major_version;
    ADOPTIUM_GITHUB_REPOS.to_string()
}

type ClientSlot = OnceLock<Mutex<Option<(Option<String>, reqwest::Client)>>>;
type JavaListSlot = OnceLock<Mutex<Option<(Instant, Vec<AvailableJavaVersion>)>>>;

/// One async lock per Java major. Two instances needing Java 21 must never
/// share the archive/runtime paths concurrently; Java 17 and Java 21 remain
/// independent and can download in parallel.
static JAVA_DOWNLOAD_LOCKS: OnceLock<Mutex<HashMap<u32, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();

fn java_download_lock(major_version: u32) -> Arc<tokio::sync::Mutex<()>> {
    let locks = JAVA_DOWNLOAD_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = locks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .entry(major_version)
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}
/// HTTP client without auto-decompression вЂ” prevents "error decoding response body"
/// when the server sends brotli/deflate despite us not requesting it.
/// Rebuilt automatically when the proxy setting changes.
fn download_client() -> Result<reqwest::Client> {
    static CLIENT: ClientSlot = OnceLock::new();
    let proxy = crate::download::proxy_client_url()?;
    let mut slot = CLIENT
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.as_ref().map(|(p, _)| p != &proxy).unwrap_or(true) {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(1800))
            .connect_timeout(Duration::from_secs(30))
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .redirect(crate::download::redirect_policy())
            .user_agent(concat!("VoidLauncher/", env!("CARGO_PKG_VERSION")));
        match &proxy {
            Some(p) => {
                // A malformed proxy must fail loudly: silently dropping it
                // would turn a proxied request into a direct one.
                builder = builder.proxy(reqwest::Proxy::all(p.clone())?);
            }
            None => {
                // Truly direct: ignore HTTP_PROXY-style env variables so the
                // send_with_fallback retry cannot loop through the same proxy.
                builder = builder.no_proxy();
            }
        }
        let client = builder.build()?;
        *slot = Some((proxy, client));
    }
    Ok(slot.as_ref().unwrap().1.clone())
}

/// Client used by lightweight release metadata queries. Tests for a specific
/// major can override it to exercise the fallback against a loopback mock;
/// production always resolves the proxy and uses `download_client()`.
async fn metadata_download_client(major_version: u32) -> Result<reqwest::Client> {
    #[cfg(test)]
    if let Some(client) = test_client_for_major(major_version) {
        return Ok(client);
    }
    let _ = major_version;
    crate::download::ensure_proxy_resolved().await;
    download_client()
}

/// Adoptium /info/available_releases response (subset of fields)
#[derive(Debug, Deserialize)]
struct AdoptiumReleasesInfo {
    available_releases: Vec<u32>,
}

/// Adoptium /info/release_names response (lightweight version-only query)
#[derive(Debug, Deserialize)]
struct AdoptiumReleaseNames {
    #[serde(default)]
    releases: Vec<String>,
}

/// Which Temurin distribution the downloader is resolving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JavaImageType {
    Jdk,
    /// Supported by the shared fallback resolver and exercised by tests; the
    /// launcher's managed-runtime download currently requests JDK archives.
    #[allow(dead_code)]
    Jre,
}

impl JavaImageType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Jdk => "jdk",
            Self::Jre => "jre",
        }
    }
}

/// A verified download candidate resolved from Adoptium API or the official
/// Adoptium GitHub release assets. `checksum` is mandatory by the time the
/// archive is downloaded; the fallback source only returns packages whose
/// official `.sha256.txt` was parsed and validated first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedJavaPackage {
    name: String,
    link: String,
    checksum: Option<String>,
    source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum JavaReleaseCheckError {
    /// Transport, timeout or HTTP failure: the provider could not be queried.
    Unavailable(String),
    /// The provider answered, but its metadata could not be used.
    Invalid(String),
}

impl fmt::Display for JavaReleaseCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Invalid(message) => f.write_str(message),
        }
    }
}

fn java_security_status_for_error(error: &JavaReleaseCheckError) -> JavaSecurityStatus {
    match error {
        JavaReleaseCheckError::Unavailable(_) => JavaSecurityStatus::Unavailable,
        JavaReleaseCheckError::Invalid(_) => JavaSecurityStatus::Error,
    }
}

/// In-memory cache so reopening settings does not re-hit the API (like Prism Launcher)
const JAVA_LIST_CACHE_TTL: Duration = Duration::from_secs(600);

static JAVA_LIST_CACHE: JavaListSlot = OnceLock::new();

fn java_list_cache() -> &'static Mutex<Option<(Instant, Vec<AvailableJavaVersion>)>> {
    JAVA_LIST_CACHE.get_or_init(|| Mutex::new(None))
}

/// Latest GA release per Java major, used by the settings security check.
/// Cached briefly so reopening settings does not re-hit Adoptium.
type LatestJavaCacheSlot = OnceLock<Mutex<HashMap<u32, (Instant, AdoptiumReleaseInfo)>>>;

const LATEST_JAVA_CACHE_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
struct AdoptiumReleaseInfo {
    release_name: String,
    latest_version: Vec<u64>,
    /// Human-readable provider that supplied this baseline.
    source: &'static str,
}

static LATEST_JAVA_CACHE: LatestJavaCacheSlot = OnceLock::new();

fn latest_java_cache() -> &'static Mutex<HashMap<u32, (Instant, AdoptiumReleaseInfo)>> {
    LATEST_JAVA_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Launch-time checks must never block an offline game for the full 30-second
/// metadata timeout again and again. A failed check backs off for five minutes
/// while the installed runtime remains usable; a successful check is cached
/// for the normal ten-minute TTL.
const LAUNCH_JAVA_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const LAUNCH_JAVA_CHECK_BACKOFF: Duration = Duration::from_secs(300);

type LaunchJavaBackoffSlot = OnceLock<Mutex<HashMap<u32, Instant>>>;

static LAUNCH_JAVA_BACKOFF: LaunchJavaBackoffSlot = OnceLock::new();

fn launch_java_backoff() -> &'static Mutex<HashMap<u32, Instant>> {
    LAUNCH_JAVA_BACKOFF.get_or_init(|| Mutex::new(HashMap::new()))
}

fn launch_java_check_backed_off(major_version: u32) -> bool {
    let mut backoff = launch_java_backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match backoff.get(&major_version) {
        Some(at) if at.elapsed() < LAUNCH_JAVA_CHECK_BACKOFF => true,
        Some(_) => {
            backoff.remove(&major_version);
            false
        }
        None => false,
    }
}

fn mark_launch_java_check_failed(major_version: u32) {
    launch_java_backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(major_version, Instant::now());
}

fn clear_launch_java_check_failure(major_version: u32) {
    launch_java_backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&major_version);
}

/// The auto-update policy is deliberately small and pure: it only ever targets
/// the exact managed Java branch required by the instance. It never upgrades a
/// Java 21 requirement to Java 25, and never touches a user-supplied path.
pub(crate) fn auto_update_target_major(
    required_major: u32,
    enabled: bool,
    explicit_java_path: bool,
    selected_managed_major: Option<u32>,
) -> Option<u32> {
    if !enabled || explicit_java_path {
        return None;
    }
    selected_managed_major
        .filter(|major| *major == required_major)
        .map(|_| required_major)
}

/// Result of a launch-time update probe. A missing latest release is an error
/// (the caller logs it and launches with the old runtime), while a successful
/// probe that found no newer release is intentionally quiet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaunchJavaUpdateCheck {
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub error: Option<String>,
}

/// True while a managed Java runtime is being installed, updated or removed.
/// Launches check this before reserving an instance and again after reserving
/// it, so a game cannot start in the middle of a runtime mutation.
///
/// The two-phase protocol is intentional: the launch publishes `Starting`
/// before its second check, and the mutation publishes this flag before its
/// `Starting/Running` check. If a launch passes both checks, it holds a
/// reservation that the mutation must observe; if a mutation passes its check,
/// the later launch sees this flag and aborts. There is no window in which
/// both sides can proceed with their critical section.
static MANAGED_JAVA_OPERATION_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn managed_java_operation_in_progress() -> bool {
    MANAGED_JAVA_OPERATION_ACTIVE.load(Ordering::SeqCst)
}

/// RAII flag held for the whole install/update/remove operation. `None` means
/// another managed-Java operation already owns the global slot.
pub struct ManagedJavaOperationGuard;

impl ManagedJavaOperationGuard {
    pub fn try_acquire() -> Option<Self> {
        MANAGED_JAVA_OPERATION_ACTIVE
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for ManagedJavaOperationGuard {
    fn drop(&mut self) {
        MANAGED_JAVA_OPERATION_ACTIVE.store(false, Ordering::SeqCst);
    }
}

/// Java versions actually used by Minecraft Java Edition:
/// 8  - up to 1.16.5
/// 16 - 1.17 .. 1.17.1
/// 17 - 1.18 .. 1.20.4
/// 21 - 1.20.5 .. 26.1
/// 25 - 26.2 and newer (per minecraft.wiki system requirements)
const MC_SUPPORTED_JAVA: [u32; 5] = [8, 16, 17, 21, 25];

/// List Java versions available for download from Adoptium.
/// Uses ONLY the lightweight /info/available_releases endpoint. The
/// /v3/assets/... endpoint gets throttled ~30-40s on some networks (RKN/DPI),
/// so it is deliberately NOT used for listing; exact build labels are
/// resolved later by the download flow itself.
pub async fn list_available_java_versions() -> Result<Vec<AvailableJavaVersion>> {
    if let Some((fetched_at, versions)) = java_list_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        if fetched_at.elapsed() < JAVA_LIST_CACHE_TTL {
            tracing::debug!(target: "launcher", "Returning cached Java version list ({} entries)", versions.len());
            return Ok(versions.clone());
        }
    }

    // Resolve proxy scheme before the first Adoptium API call (see download_java_runtime).
    crate::download::ensure_proxy_resolved().await;

    let client = download_client()?;

    let supported: Vec<u32> = {
        let url = format!("{}/info/available_releases", ADOPTIUM_API);
        let result = tokio::time::timeout(
            Duration::from_secs(15),
            crate::download::send_with_fallback(client.get(&url)),
        )
        .await;
        let releases = match result {
            Ok(Ok(resp)) if resp.status().is_success() => {
                match tokio::time::timeout(
                    Duration::from_secs(15),
                    resp.json::<AdoptiumReleasesInfo>(),
                )
                .await
                {
                    Ok(Ok(info)) => Some(info.available_releases),
                    Ok(Err(e)) => {
                        tracing::warn!(target: "launcher", "Failed to parse Adoptium releases info: {}", e);
                        None
                    }
                    Err(_) => {
                        tracing::warn!(target: "launcher", "Timeout reading Adoptium releases info (15s)");
                        None
                    }
                }
            }
            Ok(Ok(resp)) => {
                tracing::warn!(target: "launcher", "Adoptium releases info returned HTTP {}", resp.status());
                None
            }
            Ok(Err(e)) => {
                tracing::warn!(target: "launcher", "Adoptium releases info error: {}", e);
                None
            }
            Err(_) => {
                tracing::warn!(target: "launcher", "Timeout fetching Adoptium releases info (15s)");
                None
            }
        };
        match releases {
            Some(list) => {
                let matching: Vec<u32> = MC_SUPPORTED_JAVA
                    .iter()
                    .copied()
                    .filter(|major| list.contains(major))
                    .collect();
                tracing::info!(target: "launcher", "Adoptium releases matching Minecraft's Java needs: {:?}", matching);
                if matching.is_empty() {
                    tracing::warn!(target: "launcher", "No matching releases from Adoptium, falling back to static list");
                    MC_SUPPORTED_JAVA.to_vec()
                } else {
                    matching
                }
            }
            None => MC_SUPPORTED_JAVA.to_vec(),
        }
    };

    let versions: Vec<AvailableJavaVersion> = supported
        .into_iter()
        .map(|major| AvailableJavaVersion {
            major_version: major,
            label: format!("Java {}", major),
        })
        .collect();

    *java_list_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
        Some((Instant::now(), versions.clone()));
    Ok(versions)
}

// ==================== Java security baseline ====================

fn leading_number(raw: &str) -> Option<u64> {
    let digits: String = raw
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Normalize the version formats Adoptium and `java -version` actually use:
///
/// * `21.0.13.1+2` (modern Temurin release name / `java.version`)
/// * `jdk-17.0.21.1+2`
/// * `8u514-b01` and `1.8.0_514` (Java 8)
/// * `25-ea+12` (early access)
///
/// The result is `[major, minor, security, patch, build]`. Only the first four
/// components are used for the security comparison: a different build number
/// of the same security release is not a security update.
fn parse_java_version_parts(raw: &str) -> Option<Vec<u64>> {
    let mut text = raw.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix("jdk-") {
        text = rest;
    } else if let Some(rest) = text.strip_prefix("jdk") {
        text = rest;
    }
    text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Java 8 release names: 8u514-b01.
    if let Some((major_text, after_u)) = text.split_once('u') {
        let major = leading_number(major_text)?;
        let (update_text, build_text) = after_u
            .split_once('-')
            .map(|(update, build)| (update, Some(build)))
            .unwrap_or((after_u, None));
        let update = leading_number(update_text)?;
        let build = build_text
            .and_then(|text| leading_number(text.trim_start_matches('b')))
            .unwrap_or(0);
        return Some(vec![major, 0, update, 0, build]);
    }

    // Legacy 1.8.0_442 form.
    if let Some(rest) = text.strip_prefix("1.") {
        let mut parts = rest.split(['.', '_', '-']);
        let major = leading_number(parts.next()?)?;
        let _minor = parts.next().and_then(leading_number).unwrap_or(0);
        let update = parts.next().and_then(leading_number).unwrap_or(0);
        return Some(vec![major, 0, update, 0, 0]);
    }

    // Modern form, optionally with an early-access suffix and a build.
    let (base, build_text) = text
        .split_once('+')
        .map(|(base, build)| (base, Some(build)))
        .unwrap_or((text, None));
    let base = base.split('-').next().unwrap_or(base);
    let mut numbers = base.split('.');
    let major = leading_number(numbers.next()?)?;
    let minor = numbers.next().and_then(leading_number).unwrap_or(0);
    let security = numbers.next().and_then(leading_number).unwrap_or(0);
    let patch = numbers.next().and_then(leading_number).unwrap_or(0);
    let build = build_text.and_then(leading_number).unwrap_or(0);
    Some(vec![major, minor, security, patch, build])
}

fn compare_java_security_versions(installed: &[u64], latest: &[u64]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    for index in 0..4 {
        let left = installed.get(index).copied().unwrap_or(0);
        let right = latest.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

/// Pure classification used by the command and its tests.
#[cfg(test)]
fn classify_java_security(installed: &str, latest: &str) -> (JavaSecurityStatus, Option<String>) {
    let Some(latest_parts) = parse_java_version_parts(latest) else {
        return (
            JavaSecurityStatus::Error,
            Some(format!("Unrecognized Adoptium release version: {latest}")),
        );
    };
    classify_java_security_parsed(installed, latest, &latest_parts)
}

fn classify_java_security_parsed(
    installed: &str,
    latest_display: &str,
    latest_parts: &[u64],
) -> (JavaSecurityStatus, Option<String>) {
    let Some(installed_parts) = parse_java_version_parts(installed) else {
        return (
            JavaSecurityStatus::Unknown,
            Some(format!("Unrecognized installed Java version: {installed}")),
        );
    };
    if installed_parts.first() != latest_parts.first() {
        return (
            JavaSecurityStatus::Unknown,
            Some(format!(
                "Installed Java {} does not match the queried branch (latest {latest_display})",
                installed
            )),
        );
    }
    if compare_java_security_versions(&installed_parts, latest_parts) == std::cmp::Ordering::Less {
        (JavaSecurityStatus::UpdateAvailable, None)
    } else {
        (JavaSecurityStatus::UpToDate, None)
    }
}

fn adoptium_release_names_url(major_version: u32) -> String {
    let next_major = major_version.saturating_add(1);
    let base = adoptium_api_base(major_version);
    format!(
        "{base}/info/release_names?architecture=x64&heap_size=normal&image_type=jdk&jvm_impl=hotspot&os=windows&page=0&page_size=1&project=jdk&release_type=ga&semver=false&sort_method=DATE&sort_order=DESC&vendor=eclipse&version=%5B{major_version}%2C{next_major}%29"
    )
}

fn parse_adoptium_release_names(
    major_version: u32,
    releases: &[String],
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    let release_name = releases
        .iter()
        .map(|name| name.trim())
        .find(|name| !name.is_empty())
        .ok_or_else(|| {
            JavaReleaseCheckError::Invalid(format!(
                "Adoptium returned no Java {major_version} GA release"
            ))
        })?;
    let latest_version = parse_java_version_parts(release_name).ok_or_else(|| {
        JavaReleaseCheckError::Invalid(format!(
            "Adoptium returned an unrecognized Java {major_version} version: {release_name}"
        ))
    })?;
    if latest_version.first().copied() != Some(u64::from(major_version)) {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "Adoptium returned a release for another Java major while checking Java {major_version}: {release_name}"
        )));
    }
    Ok(AdoptiumReleaseInfo {
        release_name: release_name.to_string(),
        latest_version,
        source: "Adoptium API",
    })
}

fn github_latest_release_url(major_version: u32) -> String {
    let base = github_repos_base(major_version);
    format!("{base}/temurin{major_version}-binaries/releases/latest")
}

/// Turn the official Temurin GA release tag into the token embedded in the
/// GitHub release asset filenames:
/// * `jdk8u514-b01` -> `8u514b01`
/// * `jdk-21.0.13.1+2` -> `21.0.13.1_2`
fn github_release_version_token(major_version: u32, release_name: &str) -> Option<String> {
    let name = release_name.trim();
    if major_version == 8 {
        let rest = name.strip_prefix("jdk8u")?;
        let (update, build) = rest.split_once("-b")?;
        if update.is_empty()
            || build.is_empty()
            || !update.bytes().all(|b| b.is_ascii_digit())
            || !build.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        return Some(format!("8u{update}b{build}"));
    }
    let prefix = format!("jdk-{major_version}.");
    let rest = name.strip_prefix(&prefix)?;
    let (version, build) = rest.split_once('+')?;
    if version.is_empty()
        || build.is_empty()
        || !build.bytes().all(|b| b.is_ascii_digit())
        || version
            .split('.')
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(format!("{major_version}.{version}_{build}"))
}

/// Exact official GitHub Release ZIP asset name for a Temurin major/image
/// type. Returns `None` for tags that are not a recognized stable GA tag.
fn github_release_asset_name(
    major_version: u32,
    release_name: &str,
    image_type: JavaImageType,
) -> Option<String> {
    let token = github_release_version_token(major_version, release_name)?;
    Some(format!(
        "OpenJDK{major_version}U-{}_x64_windows_hotspot_{token}.zip",
        image_type.as_str()
    ))
}

fn github_release_asset_url(major_version: u32, release_name: &str, asset_name: &str) -> String {
    let base = github_repos_base(major_version);
    format!(
        "{base}/temurin{major_version}-binaries/releases/download/{}/{}",
        urlencoding::encode(release_name.trim()),
        asset_name
    )
}

fn github_tag_from_redirect_url(
    major_version: u32,
    url: &reqwest::Url,
) -> std::result::Result<String, JavaReleaseCheckError> {
    let base_text = github_repos_base(major_version);
    let base = reqwest::Url::parse(&base_text).map_err(|_| {
        JavaReleaseCheckError::Invalid(format!(
            "Configured Adoptium GitHub base is not a valid URL: {base_text}"
        ))
    })?;
    let same_origin = url.scheme() == base.scheme()
        && url.host_str() == base.host_str()
        && url.port() == base.port()
        && url.username().is_empty()
        && url.password().is_none();
    if !same_origin || url.query().is_some() {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "GitHub release redirect landed on an unexpected URL: {url}"
        )));
    }
    let base_path = base.path().trim_end_matches('/');
    let prefix = format!("{base_path}/temurin{major_version}-binaries/releases/tag/");
    let rest = url.path().strip_prefix(&prefix).ok_or_else(|| {
        JavaReleaseCheckError::Invalid(format!(
            "GitHub release redirect did not resolve a tag for Java {major_version}: {url}"
        ))
    })?;
    if rest.is_empty() || rest.contains('/') {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "GitHub release redirect has an invalid tag segment for Java {major_version}: {url}"
        )));
    }
    let decoded = urlencoding::decode(rest).map_err(|_| {
        JavaReleaseCheckError::Invalid(format!(
            "GitHub release tag is not valid UTF-8 for Java {major_version}"
        ))
    })?;
    let tag = decoded.trim().to_string();
    if tag.is_empty() || tag.chars().any(|c| c.is_control()) {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "GitHub release redirect returned an empty or invalid tag for Java {major_version}"
        )));
    }
    Ok(tag)
}

fn parse_github_release_tag(
    major_version: u32,
    tag: &str,
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    let release_name = tag.trim();
    if release_name.is_empty() {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "GitHub release metadata returned no tag for Java {major_version}"
        )));
    }
    let latest_version = parse_java_version_parts(release_name).ok_or_else(|| {
        JavaReleaseCheckError::Invalid(format!(
            "GitHub returned an unrecognized Java {major_version} version: {release_name}"
        ))
    })?;
    if latest_version.first().copied() != Some(u64::from(major_version)) {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "GitHub returned a release for another Java major while checking Java {major_version}: {release_name}"
        )));
    }
    if github_release_version_token(major_version, release_name).is_none() {
        return Err(JavaReleaseCheckError::Invalid(format!(
            "GitHub release tag is not a supported Temurin GA tag for Java {major_version}: {release_name}"
        )));
    }
    Ok(AdoptiumReleaseInfo {
        release_name: release_name.to_string(),
        latest_version,
        source: "Adoptium GitHub releases",
    })
}

/// Parse the official Temurin `.sha256.txt` asset. Format verified against
/// GitHub releases for Java 8/16/17/21/25:
/// `<64 hex chars>  <exact asset filename>\n`
fn parse_sha256_text(text: &str, expected_name: &str) -> std::result::Result<String, String> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let line = lines
        .next()
        .ok_or_else(|| "Official SHA-256 checksum file is empty".to_string())?;
    if lines.next().is_some() {
        return Err("Official SHA-256 checksum file contains unexpected extra lines".to_string());
    }
    let mut parts = line.split_whitespace();
    let hash = parts
        .next()
        .ok_or_else(|| "Official SHA-256 checksum file has no digest".to_string())?;
    let name = parts
        .next()
        .ok_or_else(|| "Official SHA-256 checksum file has no filename".to_string())?;
    if parts.next().is_some() {
        return Err("Official SHA-256 checksum file has unexpected fields".to_string());
    }
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "Official SHA-256 checksum for {expected_name} is not a valid 64-character hex digest"
        ));
    }
    if name != expected_name {
        return Err(format!(
            "Official SHA-256 checksum names {name}, expected {expected_name}"
        ));
    }
    Ok(hash.to_ascii_lowercase())
}

async fn fetch_adoptium_latest_release(
    client: &reqwest::Client,
    major_version: u32,
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    let url = adoptium_release_names_url(major_version);
    let request = async {
        let response = crate::download::send_with_fallback(client.get(&url))
            .await
            .map_err(|e| {
                JavaReleaseCheckError::Unavailable(format!("Adoptium API request failed: {e}"))
            })?;
        if !response.status().is_success() {
            return Err(JavaReleaseCheckError::Unavailable(format!(
                "Adoptium returned HTTP {} for Java {major_version}",
                response.status()
            )));
        }
        let data: AdoptiumReleaseNames = response.json().await.map_err(|e| {
            JavaReleaseCheckError::Invalid(format!(
                "Failed to parse Adoptium release metadata for Java {major_version}: {e}"
            ))
        })?;
        parse_adoptium_release_names(major_version, &data.releases)
    };
    match tokio::time::timeout(ADOPTIUM_RELEASE_METADATA_TIMEOUT, request).await {
        Ok(result) => result,
        Err(_) => Err(JavaReleaseCheckError::Unavailable(format!(
            "Timed out waiting for the Adoptium API (Java {major_version}, {}s)",
            ADOPTIUM_RELEASE_METADATA_TIMEOUT.as_secs()
        ))),
    }
}

async fn fetch_github_latest_release(
    client: &reqwest::Client,
    major_version: u32,
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    // Use HEAD through the `/releases/latest` redirect. It returns no body
    // (the GitHub release JSON is 250 KB-1 MB for recent Temurin releases),
    // while the final URL still tells us the authoritative GA tag.
    let url = github_latest_release_url(major_version);
    let request = async {
        let response = crate::download::send_with_fallback(client.head(&url))
            .await
            .map_err(|e| {
                JavaReleaseCheckError::Unavailable(format!(
                    "GitHub release metadata request failed: {e}"
                ))
            })?;
        if !response.status().is_success() {
            return Err(JavaReleaseCheckError::Unavailable(format!(
                "GitHub release metadata returned HTTP {} for Java {major_version}",
                response.status()
            )));
        }
        let tag = github_tag_from_redirect_url(major_version, response.url())?;
        parse_github_release_tag(major_version, &tag)
    };
    match tokio::time::timeout(GITHUB_RELEASE_METADATA_TIMEOUT, request).await {
        Ok(result) => result,
        Err(_) => Err(JavaReleaseCheckError::Unavailable(format!(
            "Timed out waiting for GitHub release metadata (Java {major_version}, {}s)",
            GITHUB_RELEASE_METADATA_TIMEOUT.as_secs()
        ))),
    }
}

async fn fetch_latest_java_release(
    major_version: u32,
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    // Bound the whole probe (proxy resolution, primary + fallback attempts and
    // parsing) so an offline or throttled provider always turns into a visible
    // per-runtime status instead of leaving the settings page spinning.
    tokio::time::timeout(
        JAVA_RELEASE_CHECK_TIMEOUT,
        fetch_latest_java_release_inner(major_version),
    )
    .await
    .map_err(|_| {
        JavaReleaseCheckError::Unavailable(format!(
            "Timed out while checking the latest Java {major_version} release"
        ))
    })?
}

async fn fetch_latest_java_release_inner(
    major_version: u32,
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    let client = metadata_download_client(major_version).await.map_err(|e| {
        JavaReleaseCheckError::Invalid(format!(
            "Could not prepare the HTTP client for Java {major_version}: {e}"
        ))
    })?;

    match fetch_adoptium_latest_release(&client, major_version).await {
        Ok(release) => Ok(release),
        Err(primary_error) => {
            tracing::warn!(
                target: "launcher",
                "Adoptium release metadata failed for Java {}: {}; trying official GitHub release metadata",
                major_version,
                primary_error
            );
            match fetch_github_latest_release(&client, major_version).await {
                Ok(release) => {
                    tracing::info!(
                        target: "launcher",
                        "Resolved latest Java {} release {} via official Adoptium GitHub releases",
                        major_version,
                        release.release_name
                    );
                    Ok(release)
                }
                Err(fallback_error) => {
                    let unavailable =
                        matches!(&primary_error, JavaReleaseCheckError::Unavailable(_))
                            || matches!(&fallback_error, JavaReleaseCheckError::Unavailable(_));
                    let message = format!(
                        "Could not check the latest Java {major_version} release (Adoptium API: {primary_error}; GitHub releases: {fallback_error})"
                    );
                    if unavailable {
                        Err(JavaReleaseCheckError::Unavailable(message))
                    } else {
                        Err(JavaReleaseCheckError::Invalid(message))
                    }
                }
            }
        }
    }
}

async fn latest_java_release_cached(
    major_version: u32,
) -> std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError> {
    let cached = {
        let cache = latest_java_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache
            .get(&major_version)
            .filter(|(at, _)| at.elapsed() < LATEST_JAVA_CACHE_TTL)
            .map(|(_, release)| release.clone())
    };
    if let Some(release) = cached {
        return Ok(release);
    }
    let release = fetch_latest_java_release(major_version).await?;
    latest_java_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(major_version, (Instant::now(), release.clone()));
    Ok(release)
}

fn select_adoptium_package(
    data: Vec<AdoptiumVersionData>,
    major_version: u32,
    image_type: JavaImageType,
) -> std::result::Result<ResolvedJavaPackage, String> {
    let version_entry = data
        .into_iter()
        .next()
        .ok_or_else(|| format!("No Java {major_version} GA release found"))?;
    let binary = version_entry
        .binaries
        .iter()
        .find(|b| {
            b.os_name == "windows" && b.architecture == "x64" && b.image_type == image_type.as_str()
        })
        .ok_or_else(|| {
            format!(
                "No Windows x64 {} package for Java {major_version}",
                image_type.as_str()
            )
        })?;
    let pkg = binary
        .package
        .as_ref()
        .or(binary.installer.as_ref())
        .ok_or_else(|| {
            format!(
                "No Windows x64 {} package for Java {major_version}",
                image_type.as_str()
            )
        })?;
    Ok(ResolvedJavaPackage {
        name: pkg.name.clone(),
        link: pkg.link.clone(),
        checksum: pkg.checksum.clone(),
        source: "Adoptium API",
    })
}

async fn fetch_adoptium_java_package(
    client: &reqwest::Client,
    major_version: u32,
    image_type: JavaImageType,
) -> std::result::Result<ResolvedJavaPackage, String> {
    let base = adoptium_api_base(major_version);
    let url = format!(
        "{base}/assets/feature_releases/{}/ga?architecture=x64&image_type={}&os=windows&vendor=eclipse&page_size=1",
        major_version,
        image_type.as_str()
    );
    let mut last_error = format!("Adoptium API error for Java {major_version}");
    for attempt in 1..=3 {
        match tokio::time::timeout(
            Duration::from_secs(90),
            crate::download::send_with_fallback(client.get(&url)),
        )
        .await
        {
            Ok(Ok(resp)) if resp.status().is_success() => {
                let data: Vec<AdoptiumVersionData> = resp
                    .json()
                    .await
                    .map_err(|e| format!("Adoptium parse error for Java {major_version}: {e}"))?;
                return select_adoptium_package(data, major_version, image_type);
            }
            Ok(Ok(resp)) => {
                let code = resp.status();
                last_error = format!("Adoptium returned HTTP {code} for Java {major_version}");
                tracing::warn!(
                    target: "launcher",
                    "Adoptium metadata request for Java {} returned HTTP {}",
                    major_version,
                    code
                );
                // Only throttling and server errors are worth retrying; a
                // definitive 4xx (for example no JRE 16 build) falls through
                // to the fallback immediately.
                if attempt >= 3
                    || !(code == reqwest::StatusCode::TOO_MANY_REQUESTS || code.is_server_error())
                {
                    break;
                }
                // Honor Retry-After when Adoptium throttles us (HTTP 429).
                let mut delay = Duration::from_secs(3);
                if let Some(ra) = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(Duration::from_secs)
                {
                    delay = ra.min(Duration::from_secs(60));
                }
                tokio::time::sleep(delay).await;
            }
            Ok(Err(e)) => {
                // Transport failures switch immediately to the official
                // GitHub fallback instead of burning three full timeouts.
                last_error = format!("Adoptium API request failed for Java {major_version}: {e}");
                tracing::warn!(
                    target: "launcher",
                    "Adoptium package metadata request failed for Java {}: {}",
                    major_version,
                    e
                );
                break;
            }
            Err(_) => {
                last_error = format!(
                    "Timed out waiting for the Adoptium API for Java {major_version} metadata"
                );
                tracing::warn!(
                    target: "launcher",
                    "Adoptium package metadata request timed out for Java {}",
                    major_version
                );
                break;
            }
        }
    }
    Err(last_error)
}

async fn fetch_github_sha256(
    client: &reqwest::Client,
    url: &str,
    expected_name: &str,
) -> std::result::Result<String, String> {
    let request = async {
        let mut response = crate::download::send_with_fallback(client.get(url))
            .await
            .map_err(|e| format!("GitHub release checksum request failed: {e}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(format!(
                "Official GitHub release does not contain the expected asset {expected_name} (SHA-256 file returned HTTP 404)"
            ));
        }
        if !status.is_success() {
            return Err(format!(
                "GitHub release checksum metadata returned HTTP {status} for {expected_name}"
            ));
        }
        let mut bytes = Vec::new();
        loop {
            let chunk = response
                .chunk()
                .await
                .map_err(|e| format!("Failed to read GitHub release checksum file: {e}"))?;
            let Some(chunk) = chunk else {
                break;
            };
            if bytes.len() + chunk.len() > 4096 {
                return Err(format!(
                    "Official SHA-256 file for {expected_name} is unexpectedly large"
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| format!("Official SHA-256 file for {expected_name} is not valid UTF-8"))?;
        parse_sha256_text(text, expected_name)
    };
    match tokio::time::timeout(GITHUB_ASSET_METADATA_TIMEOUT, request).await {
        Ok(result) => result,
        Err(_) => Err(format!(
            "Timed out fetching the official GitHub checksum for {expected_name}"
        )),
    }
}

async fn resolve_github_java_package(
    client: &reqwest::Client,
    major_version: u32,
    image_type: JavaImageType,
    release_hint: Option<&AdoptiumReleaseInfo>,
) -> std::result::Result<ResolvedJavaPackage, String> {
    let release = match release_hint {
        Some(release) => release.clone(),
        None => fetch_github_latest_release(client, major_version)
            .await
            .map_err(|e| e.to_string())?,
    };
    let tag = release.release_name.trim();
    let asset_name = github_release_asset_name(major_version, tag, image_type).ok_or_else(|| {
        format!(
            "Official GitHub release tag {tag:?} is not a recognized Temurin {} GA tag for Java {major_version}",
            image_type.as_str()
        )
    })?;
    crate::import::check_safe_file_name(&asset_name).map_err(|e| e.to_string())?;
    let asset_url = github_release_asset_url(major_version, tag, &asset_name);
    let sha_url = format!("{asset_url}.sha256.txt");
    let checksum = fetch_github_sha256(client, &sha_url, &asset_name).await?;
    Ok(ResolvedJavaPackage {
        name: asset_name,
        link: asset_url,
        checksum: Some(checksum),
        source: "Adoptium GitHub releases",
    })
}

/// Resolve download metadata from the primary source, falling back to the
/// official GitHub release assets only when the first source fails. The
/// fallback is retried on the next call too: failures are never cached as a
/// permanent result.
async fn resolve_java_package_with_fallback<P, PF, F, FF>(
    primary_label: &str,
    primary: P,
    fallback_label: &str,
    fallback: F,
) -> std::result::Result<ResolvedJavaPackage, String>
where
    P: FnOnce() -> PF,
    PF: Future<Output = std::result::Result<ResolvedJavaPackage, String>>,
    F: FnOnce() -> FF,
    FF: Future<Output = std::result::Result<ResolvedJavaPackage, String>>,
{
    match primary().await {
        Ok(package) => Ok(package),
        Err(primary_error) => {
            tracing::warn!(
                target: "launcher",
                "Java download metadata via {} failed: {}; trying {}",
                primary_label,
                primary_error,
                fallback_label
            );
            match fallback().await {
                Ok(package) => {
                    tracing::info!(
                        target: "launcher",
                        "Resolved Java download metadata via {}: {}",
                        package.source,
                        package.name
                    );
                    Ok(package)
                }
                Err(fallback_error) => Err(format!(
                    "Could not resolve Java download metadata ({primary_label}: {primary_error}; {fallback_label}: {fallback_error})"
                )),
            }
        }
    }
}

/// Compare every managed runtime with the current Adoptium GA release of its
/// branch. Network/provider failures are reported as `Unavailable`, malformed
/// metadata as `Error`, and unknown installed versions as `Unknown`; none of
/// them is ever turned into "up to date" or a claim that the runtime is unsafe.
/// Distinct majors are fetched concurrently so an offline network costs one
/// bounded timeout, not one per installed runtime.
pub async fn check_managed_java_security(data_dir: &Path) -> Vec<ManagedJavaSecurity> {
    let runtimes = list_managed_java(data_dir);
    if runtimes.is_empty() {
        return Vec::new();
    }

    let mut majors: Vec<u32> = runtimes
        .iter()
        .map(|runtime| runtime.major_version)
        .collect();
    majors.sort_unstable();
    majors.dedup();

    let fetched: HashMap<u32, std::result::Result<AdoptiumReleaseInfo, JavaReleaseCheckError>> =
        futures::future::join_all(majors.into_iter().map(|major| async move {
            let result = latest_java_release_cached(major).await;
            (major, result)
        }))
        .await
        .into_iter()
        .collect();

    let mut results = Vec::with_capacity(runtimes.len());
    for runtime in runtimes {
        match fetched.get(&runtime.major_version) {
            Some(Ok(release)) => {
                let (status, error) = classify_java_security_parsed(
                    &runtime.version,
                    &release.release_name,
                    &release.latest_version,
                );
                results.push(ManagedJavaSecurity {
                    major_version: runtime.major_version,
                    installed_version: runtime.version,
                    latest_version: Some(release.release_name.clone()),
                    status,
                    source: release.source,
                    error,
                });
            }
            Some(Err(error)) => {
                results.push(ManagedJavaSecurity {
                    major_version: runtime.major_version,
                    installed_version: runtime.version,
                    latest_version: None,
                    status: java_security_status_for_error(error),
                    source: "Adoptium API",
                    error: Some(error.to_string()),
                });
            }
            None => {
                results.push(ManagedJavaSecurity {
                    major_version: runtime.major_version,
                    installed_version: runtime.version,
                    latest_version: None,
                    status: JavaSecurityStatus::Error,
                    source: "Adoptium API",
                    error: Some(format!(
                        "No Java {} release metadata was fetched",
                        runtime.major_version
                    )),
                });
            }
        }
    }
    results.sort_by_key(|entry| entry.major_version);
    results
}

/// Launch-time probe for one managed branch. It uses the shared ten-minute
/// cache, a five-second cap for a stale entry, and a five-minute negative
/// backoff so an offline launch does not retry the API on every Play click.
pub(crate) async fn check_managed_java_update_for_launch(
    major_version: u32,
    installed_version: &str,
) -> LaunchJavaUpdateCheck {
    let cached = {
        let cache = latest_java_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache
            .get(&major_version)
            .filter(|(at, _)| at.elapsed() < LATEST_JAVA_CACHE_TTL)
            .map(|(_, release)| release.clone())
    };

    let release = if let Some(release) = cached {
        release
    } else {
        if launch_java_check_backed_off(major_version) {
            return LaunchJavaUpdateCheck {
                update_available: false,
                latest_version: None,
                error: Some(
                    "The Java update server was unavailable recently; using the installed runtime."
                        .to_string(),
                ),
            };
        }
        match tokio::time::timeout(
            LAUNCH_JAVA_CHECK_TIMEOUT,
            fetch_latest_java_release(major_version),
        )
        .await
        {
            Ok(Ok(release)) => {
                latest_java_cache()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(major_version, (Instant::now(), release.clone()));
                clear_launch_java_check_failure(major_version);
                release
            }
            Ok(Err(error)) => {
                mark_launch_java_check_failed(major_version);
                return LaunchJavaUpdateCheck {
                    update_available: false,
                    latest_version: None,
                    error: Some(error.to_string()),
                };
            }
            Err(_) => {
                mark_launch_java_check_failed(major_version);
                return LaunchJavaUpdateCheck {
                    update_available: false,
                    latest_version: None,
                    error: Some(format!(
                        "Timeout while checking the latest Java {} release; using the installed runtime.",
                        major_version
                    )),
                };
            }
        }
    };

    let (status, error) = classify_java_security_parsed(
        installed_version,
        &release.release_name,
        &release.latest_version,
    );
    LaunchJavaUpdateCheck {
        update_available: status == JavaSecurityStatus::UpdateAvailable,
        latest_version: Some(release.release_name),
        error,
    }
}

/// Download and install a Java runtime by major version.
///
/// Emits a terminal `"error"` progress event when it fails вЂ” the UI listens
/// for the event (launch-time setup modal, Settings spinner) and without it a
/// failed download left the modal/spinner claiming progress forever.
pub async fn download_java_runtime(
    major_version: u32,
    data_dir: &Path,
    app: &AppHandle,
) -> Result<ManagedJavaRuntime> {
    download_java_runtime_with_policy(major_version, data_dir, app, false, None).await
}

/// Replace an installed managed runtime with the current Adoptium GA release.
///
/// The caller must hold `ManagedJavaOperationGuard` and pass a `before_publish` check
/// that re-validates that no Minecraft process started during the download.
/// The old runtime is renamed aside before the new one is published and put
/// back if publication fails, so a failed update never leaves the user without
/// a working Java.
pub async fn update_java_runtime(
    major_version: u32,
    data_dir: &Path,
    app: &AppHandle,
    before_publish: Arc<dyn Fn() -> bool + Send + Sync>,
) -> Result<ManagedJavaRuntime> {
    download_java_runtime_with_policy(major_version, data_dir, app, true, Some(before_publish))
        .await
}

/// Pre-launch auto-update for a managed runtime selected by the normal Java
/// resolver. It never installs a new major: the caller passes the exact branch
/// required by the instance. A network/check failure returns `Ok(None)` so the
/// existing runtime can still be used offline; a real update failure returns an
/// error after the existing safe publish/rollback path has kept the old runtime.
pub(crate) async fn auto_update_managed_java_for_launch(
    major_version: u32,
    data_dir: &Path,
    app: &AppHandle,
    can_update: Arc<dyn Fn() -> bool + Send + Sync>,
) -> Result<Option<ManagedJavaRuntime>> {
    let Some(runtime) = list_managed_java(data_dir)
        .into_iter()
        .find(|runtime| runtime.major_version == major_version)
    else {
        return Ok(None);
    };
    if !can_update() {
        tracing::debug!(
            target: "launcher",
            "Java {} auto-update skipped: another Minecraft launch/process is active",
            major_version
        );
        return Ok(None);
    }

    let check = check_managed_java_update_for_launch(major_version, &runtime.version).await;
    if let Some(error) = check.error {
        tracing::warn!(
            target: "launcher",
            "Java {} update check unavailable, keeping the installed runtime: {}",
            major_version,
            error
        );
        return Ok(None);
    }
    if !check.update_available {
        tracing::debug!(
            target: "launcher",
            "Java {} is already up to date ({})",
            major_version,
            runtime.version
        );
        return Ok(None);
    }

    let _guard = ManagedJavaOperationGuard::try_acquire().ok_or_else(|| {
        LauncherError::Download(
            "Another managed Java operation is already running; try launching again.".to_string(),
        )
    })?;
    if !can_update() {
        return Ok(None);
    }

    let _ = app.emit(
        "java_download_progress",
        JavaDownloadProgress {
            major_version,
            percent: 0.0,
            stage: "updating".to_string(),
            message: format!(
                "Installing the latest Java {} maintenance release",
                major_version
            ),
        },
    );
    tracing::info!(
        target: "launcher",
        "Updating managed Java {} from {} to {} before launch",
        major_version,
        runtime.version,
        check.latest_version.as_deref().unwrap_or("the latest GA release")
    );
    match update_java_runtime(major_version, data_dir, app, can_update).await {
        Ok(updated) => Ok(Some(updated)),
        Err(error) => {
            tracing::warn!(
                target: "launcher",
                "Java {} auto-update failed; keeping the installed runtime: {}",
                major_version,
                error
            );
            let _ = app.emit(
                "java_download_progress",
                JavaDownloadProgress {
                    major_version,
                    percent: 0.0,
                    stage: "auto_update_error".to_string(),
                    message: format!(
                        "The installed Java {} is still usable. {}",
                        major_version, error
                    ),
                },
            );
            Ok(None)
        }
    }
}

async fn download_java_runtime_with_policy(
    major_version: u32,
    data_dir: &Path,
    app: &AppHandle,
    replace_existing: bool,
    before_publish: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
) -> Result<ManagedJavaRuntime> {
    // Serialize only the same major. The guard is held across the whole
    // resolve/download/extract/publish sequence, so the second caller waits
    // and then reuses the published runtime instead of corrupting it.
    let lock = java_download_lock(major_version);
    let _guard = lock.lock().await;
    let result = download_java_runtime_inner(
        major_version,
        data_dir,
        app,
        replace_existing,
        before_publish.as_deref(),
    )
    .await;
    if let Err(e) = &result {
        let _ = app.emit(
            "java_download_progress",
            JavaDownloadProgress {
                major_version,
                percent: 0.0,
                stage: "error".to_string(),
                message: e.to_string(),
            },
        );
    }
    result
}

/// Remove a temporary archive on every return path (success included).
struct RemoveFileOnDrop(PathBuf);

impl Drop for RemoveFileOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Remove an unpublished extraction directory unless ownership was handed to
/// the final runtime path.
struct RemoveDirOnDrop {
    path: PathBuf,
    keep: bool,
}

impl Drop for RemoveDirOnDrop {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Remove leftovers from a crashed run of this same Java major. Must be called
/// with the per-major lock held, so any matching path is guaranteed dead.
fn cleanup_stale_staging(java_dir: &Path, major_version: u32, runtime_present: bool) {
    let Ok(entries) = std::fs::read_dir(java_dir) else {
        return;
    };
    let dir_prefix = format!(".jdk-{}-", major_version);
    let old_prefix = format!(".jdk-{}-old-", major_version);
    let file_prefix = format!(".java-{}-", major_version);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let is_staging_dir =
            name.starts_with(&dir_prefix) && name.ends_with(".tmp") && path.is_dir();
        let is_old_dir = name.starts_with(&old_prefix) && path.is_dir();
        let is_archive = name.starts_with(&file_prefix) && name.ends_with(".zip") && path.is_file();
        if is_staging_dir {
            let _ = std::fs::remove_dir_all(&path);
        } else if is_old_dir {
            // If no published runtime exists, an old directory may be the only
            // working installation after an interrupted publish. Keep it for
            // `restore_orphaned_old_runtime`; never delete it in that state.
            if runtime_present {
                let _ = std::fs::remove_dir_all(&path);
            }
        } else if is_archive {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Atomically publish a fully verified staging directory. The previous runtime
/// is moved aside first and restored if the final rename fails.
fn publish_staged_runtime(
    staging_dir: &Path,
    runtime_dir: &Path,
    java_dir: &Path,
    major_version: u32,
) -> Result<()> {
    let old_runtime = if runtime_dir.exists() {
        let old = java_dir.join(format!(
            ".jdk-{}-old-{}",
            major_version,
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::rename(runtime_dir, &old).map_err(|e| {
            LauncherError::Download(format!(
                "Could not move the existing Java {} runtime aside (is a game using it?): {}",
                major_version, e
            ))
        })?;
        Some(old)
    } else {
        None
    };

    if let Err(error) = std::fs::rename(staging_dir, runtime_dir) {
        if let Some(old) = &old_runtime {
            let _ = std::fs::rename(old, runtime_dir);
        }
        return Err(LauncherError::Download(format!(
            "Could not publish the Java {} runtime: {}",
            major_version, error
        )));
    }

    if let Some(old) = old_runtime {
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(())
}

/// Recover the previous runtime if an earlier update crashed after moving it
/// aside but before publishing the replacement. Without this, the retry's
/// stale-directory cleanup would delete the only working installation.
fn restore_orphaned_old_runtime(java_dir: &Path, major_version: u32, runtime_dir: &Path) {
    if runtime_dir.exists() {
        return;
    }
    let prefix = format!(".jdk-{}-old-", major_version);
    let Ok(entries) = std::fs::read_dir(java_dir) else {
        return;
    };
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if !name.starts_with(&prefix) || !path.is_dir() {
                return None;
            }
            let modified = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    candidates.sort_by_key(|(modified, _)| *modified);
    if let Some((_, newest)) = candidates.pop() {
        let _ = std::fs::rename(newest, runtime_dir);
    }
}

/// Injectable side effects for the managed Java install pipeline. Production
/// uses the Tauri event emitter and the real JVM probe; the acceptance tests
/// run this same pipeline with a recording emitter and a deterministic probe.
struct JavaDownloadHooks<'a> {
    emit_progress: &'a (dyn Fn(f64, &str, &str) + Send + Sync),
    probe_java: &'a (dyn Fn(&Path) -> Option<crate::java::JavaInstallation> + Send + Sync),
    #[cfg(test)]
    client: Option<reqwest::Client>,
}

async fn download_java_runtime_inner(
    major_version: u32,
    data_dir: &Path,
    app: &AppHandle,
    replace_existing: bool,
    before_publish: Option<&(dyn Fn() -> bool + Send + Sync)>,
) -> Result<ManagedJavaRuntime> {
    let emit_progress = |percent: f64, stage: &str, message: &str| {
        let _ = app.emit(
            "java_download_progress",
            JavaDownloadProgress {
                major_version,
                percent,
                stage: stage.to_string(),
                message: message.to_string(),
            },
        );
    };
    let probe_java = |path: &Path| crate::java::probe_java_by_path(path);
    let hooks = JavaDownloadHooks {
        emit_progress: &emit_progress,
        probe_java: &probe_java,
        #[cfg(test)]
        client: None,
    };
    download_java_runtime_inner_with(
        major_version,
        data_dir,
        replace_existing,
        before_publish,
        &hooks,
    )
    .await
}

async fn download_java_runtime_inner_with(
    major_version: u32,
    data_dir: &Path,
    replace_existing: bool,
    before_publish: Option<&(dyn Fn() -> bool + Send + Sync)>,
    hooks: &JavaDownloadHooks<'_>,
) -> Result<ManagedJavaRuntime> {
    let java_dir = data_dir.join(MANAGED_JAVA_DIR);
    let runtime_dir = java_dir.join(format!("jdk-{}", major_version));
    let extract_marker = runtime_dir.join(".extracted");

    tracing::info!(target: "launcher", "Starting download of Java {} runtime", major_version);

    // Recover a runtime moved aside by an interrupted publish *before* the
    // early-return check: if the old install is still valid, a failed retry
    // download must not take the user's working Java away.
    restore_orphaned_old_runtime(&java_dir, major_version, &runtime_dir);
    if java_dir.exists() {
        // Clean staging/archives even when the published runtime is reused.
        // Old runtime directories are kept while no published runtime exists:
        // they may be the only recoverable installation.
        cleanup_stale_staging(&java_dir, major_version, runtime_dir.exists());
    }

    // If a usable runtime is already on disk, return it. Probe even when the
    // marker is missing: a crash between publish and marker write must not
    // force a full re-download. An explicit update deliberately skips this
    // path so the current GA release is downloaded and verified.
    if runtime_dir.exists() && !replace_existing {
        if let Some(java_exe) = find_java_in_dir(&runtime_dir) {
            if let Some(install) = (hooks.probe_java)(&java_exe) {
                if !extract_marker.exists() {
                    let _ = std::fs::write(&extract_marker, b"1");
                }
                (hooks.emit_progress)(100.0, "done", "Java is ready");
                return Ok(ManagedJavaRuntime {
                    major_version,
                    path: java_exe,
                    version: install.version,
                    vendor: install.vendor,
                    is_64bit: install.is_64bit,
                    arch: install.arch,
                });
            }
        }
        // The marker/runtime is invalid. Do not delete it yet: the new
        // extraction is staged and verified first.
    }

    std::fs::create_dir_all(&java_dir)?;
    let staging_dir = java_dir.join(format!(
        ".jdk-{}-{}.tmp",
        major_version,
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&staging_dir)?;
    let mut staging_guard = RemoveDirOnDrop {
        path: staging_dir.clone(),
        keep: false,
    };

    // Ensure the proxy scheme (HTTP vs SOCKS5) is resolved before the first
    // Adoptium request. Without this, a system-detected SOCKS proxy would be
    // tried as HTTP вЂ” the connection opens (port is listening) but the proxy
    // never responds, causing a multi-minute hang before the timeout fires.
    #[cfg(test)]
    let client = match hooks.client.clone() {
        Some(client) => client,
        None => {
            crate::download::ensure_proxy_resolved().await;
            download_client()?
        }
    };
    #[cfg(not(test))]
    let client = {
        crate::download::ensure_proxy_resolved().await;
        download_client()?
    };

    // Phase 1: Resolve download URL and SHA-256. Prefer the Adoptium API;
    // when it is unreachable, use the official Adoptium GitHub release
    // assets (deterministic asset URL + tiny official .sha256.txt, without
    // downloading the huge GitHub release JSON).
    (hooks.emit_progress)(5.0, "resolving", "Resolving Java download...");
    let image_type = JavaImageType::Jdk;
    let latest_hint = latest_java_release_cached(major_version).await;
    if let Err(error) = &latest_hint {
        tracing::warn!(
            target: "launcher",
            "Could not determine the latest Java {} release before downloading: {}",
            major_version,
            error
        );
    }
    let release_hint = latest_hint.as_ref().ok();
    let prefer_github =
        release_hint.is_some_and(|release| release.source == "Adoptium GitHub releases");
    let adoptium_label = "Adoptium API";
    let github_label = "official GitHub releases";
    let pkg = if prefer_github {
        resolve_java_package_with_fallback(
            github_label,
            || resolve_github_java_package(&client, major_version, image_type, release_hint),
            adoptium_label,
            || fetch_adoptium_java_package(&client, major_version, image_type),
        )
        .await
    } else {
        resolve_java_package_with_fallback(
            adoptium_label,
            || fetch_adoptium_java_package(&client, major_version, image_type),
            github_label,
            || resolve_github_java_package(&client, major_version, image_type, release_hint),
        )
        .await
    }
    .map_err(LauncherError::Download)?;

    tracing::info!(
        target: "launcher",
        "Using Java {} download package {} from {}",
        major_version,
        pkg.name,
        pkg.source
    );

    // Integrity metadata: the SHA-256 published for the exact archive
    // referenced by `pkg.link`. Verified against the downloaded bytes before
    // extraction.
    let expected_checksum = pkg.checksum.clone();

    // The archive name becomes a local file name, and the link is fetched вЂ”
    // both come from remote metadata, so neither is trusted blindly.
    crate::import::check_safe_file_name(&pkg.name).map_err(|_| {
        LauncherError::Download("Java metadata returned an invalid package name".into())
    })?;
    if !crate::is_allowed_download_host(&pkg.link) {
        return Err(LauncherError::Download(
            "Java package link is not in the download allowlist".into(),
        ));
    }

    let archive_path = java_dir.join(format!(
        ".java-{}-{}.zip",
        major_version,
        uuid::Uuid::new_v4().simple()
    ));
    let _archive_guard = RemoveFileOnDrop(archive_path.clone());
    let pkg_name = pkg.name.clone();
    let pkg_link = pkg.link.clone();

    // Phase 2: Download
    (hooks.emit_progress)(10.0, "downloading", &format!("Downloading {}...", pkg_name));

    let response = crate::download::send_with_fallback(client.get(&pkg_link))
        .await
        .map_err(|e| {
            tracing::error!(target: "launcher", "Failed to download Java {}: {}", major_version, e);
            LauncherError::Download(format!("Failed to download Java: {}", e))
        })?;

    let status = response.status();
    let total_size = response.content_length().unwrap_or(0);

    tracing::info!(target: "launcher", "Java {} download response: status={}, total_size={}", major_version, status, total_size);

    if !status.is_success() {
        let msg = format!(
            "Java {} download failed with HTTP {}",
            major_version, status
        );
        tracing::error!(target: "launcher", "{}", msg);
        return Err(LauncherError::Download(msg));
    }

    // Stream download to disk
    {
        use futures::StreamExt;
        let mut file = std::fs::File::create(&archive_path).map_err(|e| {
            LauncherError::Download(format!("Failed to create archive file: {}", e))
        })?;
        let mut stream = response.bytes_stream();
        let mut downloaded: u64 = 0;
        // No-data timeout: if the server goes silent for 30s (no chunk at
        // all), abort instead of stalling the Java install indefinitely.
        loop {
            match tokio::time::timeout(std::time::Duration::from_secs(30), stream.next()).await {
                Ok(Some(chunk)) => {
                    let chunk = chunk.map_err(|e| {
                        tracing::error!(target: "launcher", "Java download stream error: {}", e);
                        LauncherError::Download(format!("Download stream error: {}", e))
                    })?;
                    std::io::Write::write_all(&mut file, &chunk)?;
                    downloaded += chunk.len() as u64;
                    if total_size > 0 {
                        let pct = 10.0 + (downloaded as f64 / total_size as f64) * 70.0;
                        let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                        let mb_total = total_size as f64 / (1024.0 * 1024.0);
                        (hooks.emit_progress)(
                            pct,
                            "downloading",
                            &format!("{:.1}/{:.1} MB", mb_done, mb_total),
                        );
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    tracing::error!(target: "launcher", "Java download stalled (no data for 30s)");
                    return Err(LauncherError::Download(
                        "Download stalled: no data received for 30 seconds. Check the network and retry.".into(),
                    ));
                }
            }
        }
    }

    // Phase 3: Validate the file is actually a ZIP archive, then verify its
    // integrity BEFORE extraction. A mismatched checksum means the bytes do
    // not match what Adoptium published вЂ” do not unpack untrusted content.
    {
        let mut header = [0u8; 4];
        use std::io::Read;
        let mut f = std::fs::File::open(&archive_path)
            .map_err(|e| LauncherError::Download(format!("Cannot open downloaded file: {}", e)))?;
        f.read_exact(&mut header).ok();
        if header != [0x50, 0x4b, 0x03, 0x04] {
            // Not a ZIP file вЂ” likely an MSI installer
            let _ = std::fs::remove_file(&archive_path);
            return Err(LauncherError::Download(format!(
                "Downloaded file is not a ZIP archive. Java {} may only have an MSI installer available from Adoptium.",
                major_version
            )));
        }
    }

    verify_archive_checksum(&archive_path, expected_checksum.as_deref()).inspect_err(|_| {
        let _ = std::fs::remove_file(&archive_path);
    })?;

    (hooks.emit_progress)(85.0, "extracting", "Extracting archive...");

    let archive_clone = archive_path.clone();
    let staging_clone = staging_dir.clone();
    tokio::task::spawn_blocking(move || extract_archive(&archive_clone, &staging_clone))
        .await
        .map_err(|e| LauncherError::Download(format!("Extraction task failed: {}", e)))??;

    // Phase 4: verify the staged runtime before publishing it.
    (hooks.emit_progress)(95.0, "verifying", "Verifying Java installation...");
    let staged_java = find_java_in_dir(&staging_dir).ok_or_else(|| {
        tracing::error!(target: "launcher", "java.exe not found after extraction of Java {}", major_version);
        LauncherError::Download("Failed to find java.exe after extraction".to_string())
    })?;
    let install = (hooks.probe_java)(&staged_java).ok_or_else(|| {
        tracing::error!(target: "launcher", "Failed to verify extracted Java {} runtime", major_version);
        LauncherError::Download("Failed to verify extracted Java runtime".to_string())
    })?;

    // Re-validate the environment immediately before the swap. The update
    // command blocks launches with `ManagedJavaOperationGuard`, but an externally
    // started Minecraft could still have appeared while the archive was
    // downloading; in that case keep the old runtime untouched.
    if let Some(check) = before_publish {
        if !check() {
            return Err(LauncherError::Download(
                "A Minecraft process started while Java was downloading; the existing Java runtime was kept."
                    .into(),
            ));
        }
    }

    // Publish: the new runtime is fully extracted and probed. Rename the old
    // one aside, publish the new one, and restore the old one if the second
    // rename fails. The old directory is deleted only after the new runtime is
    // live, so a failure at any point leaves a usable installation.
    publish_staged_runtime(&staging_dir, &runtime_dir, &java_dir, major_version)?;
    staging_guard.keep = true;
    // The marker is an optimization, not the source of truth (Java is probed
    // on every reuse). A failure here must not roll back a working install.
    let _ = std::fs::write(&extract_marker, b"1");

    let java_exe = find_java_in_dir(&runtime_dir).ok_or_else(|| {
        LauncherError::Download(
            "Java runtime was published but java.exe is no longer visible".to_string(),
        )
    })?;
    (hooks.emit_progress)(100.0, "done", "Java installed successfully");
    tracing::info!(target: "launcher", "Successfully installed Java {} ({})", major_version, install.version);
    Ok(ManagedJavaRuntime {
        major_version,
        path: java_exe,
        version: install.version,
        vendor: install.vendor,
        is_64bit: install.is_64bit,
        arch: install.arch,
    })
}

/// Whether a resolved executable belongs to the published managed runtime of
/// exactly this major. Used by the launch-time updater to avoid a second JVM
/// probe just to classify the already-selected installation.
pub(crate) fn is_managed_runtime_path(data_dir: &Path, path: &Path, major_version: u32) -> bool {
    path.starts_with(
        data_dir
            .join(MANAGED_JAVA_DIR)
            .join(format!("jdk-{major_version}")),
    )
}

/// List already-downloaded Java runtimes
pub fn list_managed_java(data_dir: &Path) -> Vec<ManagedJavaRuntime> {
    let java_dir = data_dir.join(MANAGED_JAVA_DIR);
    if !java_dir.exists() {
        return Vec::new();
    }

    let mut runtimes = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&java_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            // Only the published `jdk-<major>` directory. Hidden staging
            // directories, update backups (`.jdk-21-old-*`) and unrelated
            // folders must never be reported as a second runtime.
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(major) = name
                .strip_prefix("jdk-")
                .and_then(|suffix| suffix.parse::<u32>().ok())
            else {
                continue;
            };
            if name != format!("jdk-{major}") {
                continue;
            }
            let marker = path.join(".extracted");
            if !marker.exists() {
                continue;
            }
            if let Some(java_exe) = find_java_in_dir(&path) {
                if let Some(install) = crate::java::probe_java_by_path(&java_exe) {
                    // A directory named jdk-21 that actually contains another
                    // branch is a broken install, not a Java 21 runtime.
                    if install.major_version != major {
                        tracing::warn!(
                            target: "launcher",
                            "Managed Java directory {} contains Java {}, expected {}",
                            path.display(),
                            install.major_version,
                            major
                        );
                        continue;
                    }
                    runtimes.push(ManagedJavaRuntime {
                        major_version: major,
                        path: java_exe,
                        version: install.version,
                        vendor: install.vendor,
                        is_64bit: install.is_64bit,
                        arch: install.arch,
                    });
                }
            }
        }
    }
    runtimes
}

/// Delete one managed runtime under the same per-major lock used by install and
/// update. This prevents a removal from racing a publish of the same branch.
pub async fn remove_managed_java(major_version: u32, data_dir: &Path) -> Result<()> {
    let lock = java_download_lock(major_version);
    let _guard = lock.lock().await;
    // No await between acquiring the lock and finishing the deletion: a
    // cancelled command must not detach a deletion that is still running.
    remove_managed_java_files(major_version, data_dir)
}

fn remove_managed_java_files(major_version: u32, data_dir: &Path) -> Result<()> {
    let java_dir = data_dir.join(MANAGED_JAVA_DIR);
    let dir = java_dir.join(format!("jdk-{}", major_version));
    if dir.exists() {
        tracing::info!(target: "launcher", "Removing managed Java {} runtime", major_version);
        std::fs::remove_dir_all(&dir)?;
    }

    // Remove launcher-owned leftovers for this branch too: a hidden old
    // runtime would otherwise be restored by `restore_orphaned_old_runtime`
    // on the next launch, resurrecting a runtime the user explicitly removed.
    let staging_prefix = format!(".jdk-{}-", major_version);
    let old_prefix = format!(".jdk-{}-old-", major_version);
    let archive_prefix = format!(".java-{}-", major_version);
    let mut cleanup_error = None;
    if let Ok(entries) = std::fs::read_dir(&java_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let is_staging =
                name.starts_with(&staging_prefix) && name.ends_with(".tmp") && path.is_dir();
            let is_old = name.starts_with(&old_prefix) && path.is_dir();
            let is_archive =
                name.starts_with(&archive_prefix) && name.ends_with(".zip") && path.is_file();
            let result = if is_staging || is_old {
                std::fs::remove_dir_all(&path)
            } else if is_archive {
                std::fs::remove_file(&path)
            } else {
                continue;
            };
            if let Err(error) = result {
                cleanup_error.get_or_insert(error);
            }
        }
    }
    match cleanup_error {
        Some(error) => Err(error.into()),
        None => Ok(()),
    }
}

fn find_java_in_dir(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("bin").join("java.exe");
    if direct.exists() {
        return Some(direct);
    }
    // Check first subdirectory (e.g. jdk-21.0.1+12/bin/java.exe)
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let sub = entry.path();
            if sub.is_dir() {
                let java = sub.join("bin").join("java.exe");
                if java.exists() {
                    return Some(java);
                }
            }
        }
    }
    None
}

fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| LauncherError::Download(format!("Invalid archive: {}", e)))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| LauncherError::Download(format!("Archive entry error: {}", e)))?;

        let full_name = entry.name()?.to_string();

        // Strip top-level directory from the path
        let relative = match full_name.split_once('/') {
            Some((_, rest)) if !rest.is_empty() => rest.to_string(),
            _ => continue,
        };

        // Use the same strict path policy as imports, pack locks, restores and
        // native extraction. It rejects traversal including Windows trailing
        // dot/space aliases (`.. `), rooted/drive/NTFS-stream paths, control
        // and invalid filename characters and reserved device names. Real
        // JDK archives only contain ordinary relative paths below the single
        // top-level directory stripped above.
        crate::import::check_safe_relative(&relative).map_err(|_| {
            LauncherError::Download(format!("Archive entry has an unsafe path: {}", full_name))
        })?;

        let out_path = dest_dir.join(&relative);
        if !out_path.starts_with(dest_dir) {
            return Err(LauncherError::Download(format!(
                "Archive entry escapes destination directory: {}",
                full_name
            )));
        }

        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut outfile = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut outfile)?;
        }
    }

    Ok(())
}

/// SHA-256 hex digest of a file (streamed, constant memory).
fn sha256_hex(path: &std::path::Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path)
        .map_err(|e| LauncherError::Download(format!("Cannot open archive for checksum: {}", e)))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| {
            LauncherError::Download(format!("Error reading archive for checksum: {}", e))
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verify a downloaded archive against the SHA-256 checksum the Adoptium API
/// returned for the exact package.
///
/// Every install, including a first-time fresh install, requires a valid
/// 64-character hexadecimal SHA-256 digest from Adoptium. Missing, empty,
/// malformed or mismatching metadata fails closed before extraction or
/// publication; no weaker transport-only fallback is allowed. The existing
/// published runtime is only replaced after this and extraction/probe succeed.
fn verify_archive_checksum(path: &std::path::Path, expected: Option<&str>) -> Result<()> {
    let Some(expected) = expected.map(str::trim).filter(|s| !s.is_empty()) else {
        tracing::error!(
            target: "launcher",
            "Adoptium returned no SHA-256 checksum for the Java archive; refusing to install it"
        );
        return Err(LauncherError::Download(
            "Adoptium returned no SHA-256 checksum for the Java archive; refusing to install it"
                .into(),
        ));
    };
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        tracing::error!(
            target: "launcher",
            "Adoptium returned an invalid SHA-256 checksum for the Java archive; refusing to install it"
        );
        return Err(LauncherError::Download(
            "Adoptium returned an invalid SHA-256 checksum for the Java archive; refusing to install it"
                .into(),
        ));
    }

    let actual = sha256_hex(path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        tracing::error!(
            target: "launcher",
            "Checksum mismatch for Java archive: expected {}, got {}",
            expected,
            actual
        );
        return Err(LauncherError::Download(format!(
            "Java archive checksum mismatch (expected {}, got {})",
            expected, actual
        )));
    }

    tracing::info!(target: "launcher", "Java archive checksum verified (SHA-256)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(path: &str) -> std::path::PathBuf {
        let name = format!(
            "vl_java_checksum_{}_{}_{}",
            std::process::id(),
            path,
            uuid::Uuid::new_v4().simple()
        );
        std::env::temp_dir().join(name)
    }

    #[test]
    fn checksum_accepts_matching_sha256() {
        let file = unique("match");
        std::fs::write(&file, b"java archive payload 12345").unwrap();
        let expected = sha256_hex(&file).unwrap();
        let result = verify_archive_checksum(&file, Some(&expected));
        assert!(result.is_ok(), "expected Ok, got {:?}", result);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn checksum_rejects_mismatch() {
        let file = unique("mismatch");
        std::fs::write(&file, b"tampered bytes").unwrap();
        let expected = sha256_hex(&file).unwrap();
        // Corrupt the file: digest no longer matches the previously computed one.
        std::fs::write(&file, b"tampered bytes!").unwrap();
        let result = verify_archive_checksum(&file, Some(&expected));
        assert!(result.is_err(), "expected Err, got {:?}", result);
        let msg = format!("{}", result.unwrap_err());
        assert!(msg.to_lowercase().contains("checksum mismatch"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn checksum_rejects_missing_or_malformed_digest() {
        let file = unique("missing_or_bad");
        std::fs::write(&file, [0u8; 4096]).unwrap();

        for bad in [
            None,
            Some(""),
            Some("   "),
            Some("deadbeef"),
            Some("0123456789abcdef".repeat(8).as_str()),
            Some("g".repeat(64).as_str()),
        ] {
            let result = verify_archive_checksum(&file, bad);
            assert!(
                result.is_err(),
                "missing/malformed digest must fail closed: {bad:?}"
            );
        }
        let truncated = "a".repeat(63);
        assert!(
            verify_archive_checksum(&file, Some(&truncated)).is_err(),
            "a truncated digest must fail closed"
        );
        let overlong = "a".repeat(65);
        assert!(
            verify_archive_checksum(&file, Some(&overlong)).is_err(),
            "an overlong digest must fail closed"
        );

        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn checksum_accepts_uppercase_sha256() {
        let file = unique("upper");
        std::fs::write(&file, b"archive bytes").unwrap();
        let expected = sha256_hex(&file).unwrap().to_ascii_uppercase();
        assert!(verify_archive_checksum(&file, Some(&expected)).is_ok());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn corrupt_zip_and_missing_java_exe_are_reported() {
        let dir = unique("corrupt-zip");
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("bad.zip");
        std::fs::write(&archive, b"not a zip archive").unwrap();
        let dest = dir.join("staging");
        assert!(extract_archive(&archive, &dest).is_err());

        // A structurally valid ZIP without bin/java.exe is extracted but not
        // accepted as a runtime.
        let valid = dir.join("empty.zip");
        {
            use std::io::Write;
            let file = std::fs::File::create(&valid).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("readme.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"no runtime here").unwrap();
            writer.finish().unwrap();
        }
        let valid_dest = dir.join("valid-staging");
        extract_archive(&valid, &valid_dest).unwrap();
        assert!(find_java_in_dir(&valid_dest).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_test_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn extract_archive_extracts_a_normal_jdk_layout() {
        let dir = unique("jdk-layout");
        let archive = dir.join("jdk.zip");
        let dest = dir.join("staging");
        std::fs::create_dir_all(&dir).unwrap();
        write_test_zip(
            &archive,
            &[
                ("jdk-21.0.13.1+12/", b""),
                ("jdk-21.0.13.1+12/bin/", b""),
                ("jdk-21.0.13.1+12/bin/java.exe", b"fake-java"),
                ("jdk-21.0.13.1+12/release", b"JAVA_VERSION=\"21\""),
                ("jdk-21.0.13.1+12/lib/security/default.policy", b"policy"),
                ("jdk-21.0.13.1+12/conf/security/java.security", b"security"),
            ],
        );

        extract_archive(&archive, &dest).unwrap();
        let java = find_java_in_dir(&dest).expect("bin/java.exe must be found");
        assert_eq!(std::fs::read(&java).unwrap(), b"fake-java");
        assert!(dest.join("release").is_file());
        assert!(dest.join("lib/security/default.policy").is_file());
        assert!(dest.join("conf/security/java.security").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_archive_rejects_unsafe_windows_paths() {
        let root = unique("unsafe-paths");
        std::fs::create_dir_all(&root).unwrap();
        let safe_dest = root.join("dest");
        std::fs::create_dir_all(&safe_dest).unwrap();

        for (index, entry) in [
            "jdk-21/../escape.txt",
            "jdk-21/.. /escape.txt",
            "jdk-21/sub/... /escape.txt",
            "jdk-21/sub/file.txt:stream",
            "jdk-21/C:/escape.txt",
            "jdk-21//abs.txt",
            "jdk-21/\\server\\share\\escape.txt",
            "jdk-21/CON",
            "jdk-21/sub/NUL.txt",
            "jdk-21/sub/bad?.txt",
        ]
        .into_iter()
        .enumerate()
        {
            let archive = root.join(format!("bad-{index}.zip"));
            write_test_zip(&archive, &[(entry, b"payload")]);
            let dest = root.join(format!("dest-{index}"));
            let result = extract_archive(&archive, &dest);
            assert!(
                result.is_err(),
                "unsafe archive entry {entry:?} must be rejected"
            );
            assert!(
                !root.join("escape.txt").exists()
                    && !root.join("abs.txt").exists()
                    && !root.join("stream").exists(),
                "rejected entry must not create files outside the staging directory"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_checksum_or_extraction_preserves_the_previous_runtime() {
        let root = unique("preserve-old");
        let java_dir = root.join("java");
        let runtime = java_dir.join("jdk-21");
        std::fs::create_dir_all(runtime.join("bin")).unwrap();
        std::fs::write(runtime.join("bin/java.exe"), b"old-java").unwrap();
        std::fs::write(runtime.join("old-marker.txt"), b"old").unwrap();

        let archive = root.join("new.zip");
        write_test_zip(
            &archive,
            &[
                ("jdk-21/bin/java.exe", b"new-java"),
                ("jdk-21/release", b"new-release"),
            ],
        );
        let good = sha256_hex(&archive).unwrap();

        // Missing, malformed and mismatching checksums all abort before
        // extraction or publication; the working runtime stays intact.
        let mismatching = "0".repeat(64);
        let mismatching = if mismatching == good {
            "1".repeat(64)
        } else {
            mismatching
        };
        for bad in [None, Some(""), Some("deadbeef"), Some(mismatching.as_str())] {
            assert!(verify_archive_checksum(&archive, bad).is_err());
            assert_eq!(
                std::fs::read(runtime.join("bin/java.exe")).unwrap(),
                b"old-java",
                "failed checksum must not touch the published runtime"
            );
            assert!(runtime.join("old-marker.txt").is_file());
        }

        // A malicious archive with a matching checksum is rejected at
        // extraction and still does not publish or replace the old runtime.
        let malicious = root.join("malicious.zip");
        write_test_zip(&malicious, &[("jdk-21/.. /escape.txt", b"payload")]);
        let malicious_sha = sha256_hex(&malicious).unwrap();
        verify_archive_checksum(&malicious, Some(&malicious_sha)).unwrap();
        let bad_staging = java_dir.join(".jdk-21-bad.tmp");
        assert!(extract_archive(&malicious, &bad_staging).is_err());
        assert_eq!(
            std::fs::read(runtime.join("bin/java.exe")).unwrap(),
            b"old-java"
        );
        assert!(runtime.join("old-marker.txt").is_file());

        // A valid checksum and a normal JDK layout stage and publish the new
        // runtime through the existing transactional publish helper.
        verify_archive_checksum(&archive, Some(&good)).unwrap();
        let staging = java_dir.join(".jdk-21-new.tmp");
        std::fs::create_dir_all(&staging).unwrap();
        extract_archive(&archive, &staging).unwrap();
        assert!(find_java_in_dir(&staging).is_some());
        publish_staged_runtime(&staging, &runtime, &java_dir, 21).unwrap();
        assert_eq!(
            std::fs::read(runtime.join("bin/java.exe")).unwrap(),
            b"new-java"
        );
        assert!(!runtime.join("old-marker.txt").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_real_adoptium_schema_with_checksum() {
        // Shape taken from a live /v3/assets/feature_releases/*/ga response:
        // the digest lives on the package (and installer) object, and the OS
        // field is serialized as "os". Locking the real schema into a test so
        // a future API change cannot silently disable the integrity check.
        let json = r#"[
          {
            "binaries": [
              {
                "architecture": "x64",
                "image_type": "jdk",
                "os": "windows",
                "package": {
                  "link": "https://github.com/adoptium/.../jdk.zip",
                  "name": "OpenJDK21U-jdk_x64_windows_hotspot.zip",
                  "checksum": "f9d6e191ab098c0d416e7d588a24420a8621cd2f4720dab2459b8b7b2d2d8b4e"
                },
                "installer": {
                  "link": "https://github.com/adoptium/.../jdk.msi",
                  "name": "OpenJDK21U-jdk_x64_windows_hotspot.msi",
                  "checksum": "454cfd334b9ca91c96dd8c2de97fcef6b9f1f98be9172ff076711f1c6b44e4e0"
                }
              }
            ]
          }
        ]"#;
        let entries: Vec<AdoptiumVersionData> = serde_json::from_str(json).unwrap();
        let bin = &entries[0].binaries[0];
        assert_eq!(bin.os_name, "windows");
        let pkg = bin.package.as_ref().unwrap();
        assert_eq!(
            pkg.checksum.as_deref(),
            Some("f9d6e191ab098c0d416e7d588a24420a8621cd2f4720dab2459b8b7b2d2d8b4e")
        );
        let msi = bin.installer.as_ref().unwrap();
        assert_eq!(
            msi.checksum.as_deref(),
            Some("454cfd334b9ca91c96dd8c2de97fcef6b9f1f98be9172ff076711f1c6b44e4e0")
        );
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        let file = unique("vector");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(
            sha256_hex(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_file(&file);
    }

    #[tokio::test]
    async fn same_java_major_is_serialized_but_other_majors_are_not_blocked() {
        let lock21 = java_download_lock(21);
        let guard21 = lock21.lock().await;

        let same_major = tokio::spawn(async move {
            let lock = java_download_lock(21);
            let _guard = lock.lock().await;
            21u32
        });
        tokio::task::yield_now().await;
        assert!(
            !same_major.is_finished(),
            "a second Java 21 download must wait for the first"
        );

        let other_major = tokio::time::timeout(Duration::from_secs(1), async {
            let lock = java_download_lock(17);
            let _guard = lock.lock().await;
            17u32
        })
        .await
        .expect("a different Java major must not be serialized behind 21");
        assert_eq!(other_major, 17);

        drop(guard21);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), same_major)
                .await
                .expect("the same-major waiter must resume after release")
                .unwrap(),
            21
        );
    }

    #[test]
    fn stale_same_major_staging_is_removed_without_touching_other_majors() {
        let dir = unique("stale_staging");
        std::fs::create_dir_all(&dir).unwrap();
        let stale_dir = dir.join(".jdk-21-deadbeef.tmp");
        std::fs::create_dir_all(&stale_dir).unwrap();
        let stale_zip = dir.join(".java-21-deadbeef.zip");
        std::fs::write(&stale_zip, b"partial").unwrap();
        let other_dir = dir.join(".jdk-17-live.tmp");
        std::fs::create_dir_all(&other_dir).unwrap();
        let final_dir = dir.join("jdk-21");
        std::fs::create_dir_all(&final_dir).unwrap();

        cleanup_stale_staging(&dir, 21, true);
        assert!(!stale_dir.exists(), "same-major staging must be removed");
        assert!(!stale_zip.exists(), "same-major archive must be removed");
        assert!(other_dir.exists(), "another major's download must survive");
        assert!(final_dir.exists(), "the published runtime is never touched");
        let orphan = dir.join(".jdk-21-old-keepme");
        std::fs::create_dir_all(&orphan).unwrap();
        cleanup_stale_staging(&dir, 21, false);
        assert!(
            orphan.exists(),
            "an orphaned old runtime is kept while no published runtime exists"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temporary_archive_and_staging_directory_are_removed_on_drop() {
        let dir = unique("guards");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join(".download.tmp");
        std::fs::write(&archive, b"partial").unwrap();
        {
            let _guard = RemoveFileOnDrop(archive.clone());
        }
        assert!(!archive.exists());

        let staging = dir.join(".jdk.tmp");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("file"), b"partial").unwrap();
        {
            let _guard = RemoveDirOnDrop {
                path: staging.clone(),
                keep: false,
            };
        }
        assert!(!staging.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn java_version_parser_handles_adoptium_and_jvm_formats() {
        assert_eq!(
            parse_java_version_parts("jdk-21.0.13.1+2"),
            Some(vec![21, 0, 13, 1, 2])
        );
        assert_eq!(
            parse_java_version_parts("21.0.13.1"),
            Some(vec![21, 0, 13, 1, 0])
        );
        assert_eq!(
            parse_java_version_parts("jdk-17.0.21.1+2"),
            Some(vec![17, 0, 21, 1, 2])
        );
        assert_eq!(
            parse_java_version_parts("jdk8u514-b01"),
            Some(vec![8, 0, 514, 0, 1])
        );
        assert_eq!(
            parse_java_version_parts("1.8.0_514"),
            Some(vec![8, 0, 514, 0, 0])
        );
        assert_eq!(
            parse_java_version_parts("8.0.514+1"),
            Some(vec![8, 0, 514, 0, 1])
        );
        assert_eq!(
            parse_java_version_parts("25-ea+12"),
            Some(vec![25, 0, 0, 0, 12])
        );
        assert_eq!(parse_java_version_parts(""), None);
        assert_eq!(parse_java_version_parts("not-a-version"), None);
    }

    #[test]
    fn java_security_comparison_is_numeric_not_lexicographic() {
        use std::cmp::Ordering;
        assert_eq!(
            compare_java_security_versions(
                &parse_java_version_parts("1.8.0_442").unwrap(),
                &parse_java_version_parts("jdk8u514-b01").unwrap(),
            ),
            Ordering::Less
        );
        assert_eq!(
            compare_java_security_versions(
                &parse_java_version_parts("21.0.9").unwrap(),
                &parse_java_version_parts("21.0.13.1+2").unwrap(),
            ),
            Ordering::Less
        );
        assert_eq!(
            compare_java_security_versions(
                &parse_java_version_parts("21.0.13.1").unwrap(),
                &parse_java_version_parts("jdk-21.0.13.1+2").unwrap(),
            ),
            Ordering::Equal,
            "a different build of the same security release is not a security update"
        );
    }

    #[test]
    fn managed_java_guard_is_exclusive_and_launch_states_block_operations() {
        assert!(!managed_java_operation_in_progress());
        let first = ManagedJavaOperationGuard::try_acquire().expect("first operation acquires");
        assert!(managed_java_operation_in_progress());
        assert!(
            ManagedJavaOperationGuard::try_acquire().is_none(),
            "a second managed-Java operation must be refused"
        );
        drop(first);
        assert!(
            !managed_java_operation_in_progress(),
            "the guard must clear on drop"
        );

        let registry = crate::launch_state::LaunchRegistry::new();
        assert!(!registry.any_running_or_starting());

        let token = registry.begin_launch("Pack").expect("reserve launch");
        assert!(
            registry.any_running_or_starting(),
            "Starting must block an update"
        );
        assert!(
            !registry.any_other_running_or_starting(token),
            "the current launch must not block its own Java update"
        );
        let other = registry
            .begin_launch("Other")
            .expect("reserve other launch");
        assert!(
            registry.any_other_running_or_starting(token),
            "another Starting launch must block the update"
        );
        assert!(registry.release("Other", other));
        assert!(registry.release("Pack", token));
        assert!(!registry.any_running_or_starting());

        let token = registry.begin_launch("Pack").expect("reserve launch");
        registry.mark_running("Pack", token, None);
        assert!(
            registry.any_running_or_starting(),
            "Running must block an update"
        );
        registry.clear_running("Pack");
        assert!(!registry.any_running_or_starting());

        let second = ManagedJavaOperationGuard::try_acquire().expect("guard can be reacquired");
        assert!(
            managed_java_operation_in_progress(),
            "launch-side check sees the guard"
        );
        drop(second);
    }

    #[test]
    fn removal_only_touches_the_requested_managed_major() {
        let data = unique("remove-files");
        let java = data.join("java");
        std::fs::create_dir_all(java.join("jdk-21")).unwrap();
        std::fs::create_dir_all(java.join("jdk-17")).unwrap();
        std::fs::create_dir_all(java.join("custom-user-runtime")).unwrap();
        std::fs::create_dir_all(java.join(".jdk-21-old-keep")).unwrap();
        std::fs::create_dir_all(java.join(".jdk-21-staging.tmp")).unwrap();
        std::fs::write(java.join(".java-21-archive.zip"), b"partial").unwrap();

        remove_managed_java_files(21, &data).unwrap();
        assert!(!java.join("jdk-21").exists());
        assert!(!java.join(".jdk-21-old-keep").exists());
        assert!(!java.join(".jdk-21-staging.tmp").exists());
        assert!(!java.join(".java-21-archive.zip").exists());
        assert!(java.join("jdk-17").exists());
        assert!(java.join("custom-user-runtime").exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[tokio::test]
    async fn removal_waits_for_the_same_major_lock() {
        let data = unique("remove-lock");
        std::fs::create_dir_all(data.join("java").join("jdk-21")).unwrap();
        let lock = java_download_lock(21);
        let guard = lock.lock().await;
        let task = tokio::spawn({
            let data = data.clone();
            async move { remove_managed_java(21, &data).await }
        });
        tokio::task::yield_now().await;
        assert!(
            !task.is_finished(),
            "removal must wait for an in-flight same-major operation"
        );
        drop(guard);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("removal resumes after the lock is released")
            .unwrap()
            .unwrap();
        assert!(!data.join("java").join("jdk-21").exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn java_security_classification_never_turns_unknown_into_safe() {
        assert_eq!(
            classify_java_security("21.0.9", "jdk-21.0.13.1+2").0,
            JavaSecurityStatus::UpdateAvailable
        );
        assert_eq!(
            classify_java_security("21.0.13.1", "jdk-21.0.13.1+2").0,
            JavaSecurityStatus::UpToDate
        );
        assert_eq!(
            classify_java_security("garbage", "jdk-21.0.13.1+2").0,
            JavaSecurityStatus::Unknown
        );
        assert_eq!(
            classify_java_security("21.0.13.1", "garbage").0,
            JavaSecurityStatus::Error
        );
    }

    #[test]
    fn auto_update_targets_only_the_required_managed_branch() {
        assert_eq!(
            auto_update_target_major(25, true, false, Some(25)),
            Some(25),
            "Java 25 must stay on Java 25"
        );
        assert_eq!(
            auto_update_target_major(21, true, false, Some(21)),
            Some(21),
            "Java 21 must stay on Java 21"
        );
        assert_eq!(
            auto_update_target_major(21, true, false, Some(25)),
            None,
            "an existing Java 25 runtime must never be updated for a Java 21 instance"
        );
        assert_eq!(
            auto_update_target_major(25, true, false, Some(26)),
            None,
            "Java 25 must not silently move to Java 26"
        );
        assert_eq!(
            auto_update_target_major(21, false, false, Some(21)),
            None,
            "the user switch disables the check"
        );
        assert_eq!(
            auto_update_target_major(21, true, false, None),
            None,
            "no managed runtime means no update"
        );
        assert_eq!(
            auto_update_target_major(21, true, true, Some(21)),
            None,
            "an explicit user Java path is never modified"
        );
    }

    #[tokio::test]
    async fn launch_update_check_is_targeted_and_uses_the_shared_cache() {
        let major = 321;
        latest_java_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                major,
                (
                    Instant::now(),
                    AdoptiumReleaseInfo {
                        release_name: "jdk-21.0.13.1+2".to_string(),
                        latest_version: parse_java_version_parts("21.0.13.1").unwrap(),
                        source: "Adoptium API",
                    },
                ),
            );
        let older = check_managed_java_update_for_launch(major, "21.0.9").await;
        assert!(older.update_available);
        assert_eq!(older.latest_version.as_deref(), Some("jdk-21.0.13.1+2"));
        assert!(older.error.is_none());

        let current = check_managed_java_update_for_launch(major, "21.0.13.1").await;
        assert!(!current.update_available);
        assert_eq!(current.latest_version.as_deref(), Some("jdk-21.0.13.1+2"));
        assert!(current.error.is_none());
    }

    #[test]
    fn managed_runtime_path_is_scoped_to_the_exact_major() {
        let data = Path::new(r"C:\VoidLauncherData");
        assert!(is_managed_runtime_path(
            data,
            Path::new(r"C:\VoidLauncherData\java\jdk-21\bin\java.exe"),
            21
        ));
        assert!(!is_managed_runtime_path(
            data,
            Path::new(r"C:\VoidLauncherData\java\jdk-25\bin\java.exe"),
            21
        ));
        assert!(!is_managed_runtime_path(
            data,
            Path::new(r"C:\Program Files\Java\jdk-21\bin\java.exe"),
            21
        ));
    }

    #[test]
    fn failed_launch_checks_back_off_and_success_clears_the_backoff() {
        let major = 250;
        clear_launch_java_check_failure(major);
        assert!(!launch_java_check_backed_off(major));
        mark_launch_java_check_failed(major);
        assert!(
            launch_java_check_backed_off(major),
            "an offline/failed probe must not hit the API on every Play"
        );
        clear_launch_java_check_failure(major);
        assert!(
            !launch_java_check_backed_off(major),
            "a later successful check must restore normal probing"
        );
    }

    #[test]
    fn publishing_a_runtime_keeps_the_old_one_until_the_new_one_is_live() {
        let dir = unique("publish-ok");
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = dir.join("jdk-21");
        let staging = dir.join(".jdk-21-test.tmp");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(runtime.join("old.txt"), b"old").unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("new.txt"), b"new").unwrap();

        publish_staged_runtime(&staging, &runtime, &dir, 21).unwrap();
        assert!(runtime.join("new.txt").exists());
        assert!(!runtime.join("old.txt").exists());
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains("-old-"))
            .count();
        assert_eq!(leftovers, 0, "the replaced runtime is cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_publish_restores_the_previous_runtime() {
        let dir = unique("publish-fail");
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = dir.join("jdk-21");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(runtime.join("old.txt"), b"old").unwrap();
        let missing_staging = dir.join(".jdk-21-missing.tmp");

        assert!(publish_staged_runtime(&missing_staging, &runtime, &dir, 21).is_err());
        assert!(runtime.join("old.txt").exists(), "old runtime is restored");
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains("-old-"))
            .count();
        assert_eq!(leftovers, 0, "no old backup is left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_interrupted_update_restores_the_orphaned_previous_runtime() {
        let dir = unique("publish-recover");
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = dir.join("jdk-21");
        let orphan = dir.join(".jdk-21-old-deadbeef");
        std::fs::create_dir_all(&orphan).unwrap();
        std::fs::write(orphan.join("java.exe"), b"old").unwrap();

        restore_orphaned_old_runtime(&dir, 21, &runtime);
        assert!(runtime.join("java.exe").exists());
        assert!(!orphan.exists(), "the orphan is moved, not copied");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lightweight_adoptium_release_names_are_validated_for_the_requested_major() {
        let url = adoptium_release_names_url(21);
        assert!(url.contains("/info/release_names?"));
        assert!(url.contains("version=%5B21%2C22%29"));
        assert!(url.contains("page_size=1"));

        let payload: AdoptiumReleaseNames =
            serde_json::from_str(r#"{"releases":["jdk-21.0.13.1+2"]}"#).unwrap();
        let info = parse_adoptium_release_names(21, &payload.releases).unwrap();
        assert_eq!(info.release_name, "jdk-21.0.13.1+2");
        assert_eq!(info.latest_version, vec![21, 0, 13, 1, 2]);
        assert_eq!(info.source, "Adoptium API");

        // A response for another major (e.g. an ignored filter) must never be
        // accepted as the requested branch's security baseline.
        assert!(parse_adoptium_release_names(21, &["jdk-11.0.33.1+1".to_string()]).is_err());
        assert!(parse_adoptium_release_names(21, &[]).is_err());
    }

    #[test]
    fn github_release_assets_cover_all_supported_majors_and_image_types() {
        let cases = [
            (
                8,
                "jdk8u514-b01",
                "OpenJDK8U-jdk_x64_windows_hotspot_8u514b01.zip",
                "OpenJDK8U-jre_x64_windows_hotspot_8u514b01.zip",
            ),
            (
                16,
                "jdk-16.0.2+7",
                "OpenJDK16U-jdk_x64_windows_hotspot_16.0.2_7.zip",
                "OpenJDK16U-jre_x64_windows_hotspot_16.0.2_7.zip",
            ),
            (
                17,
                "jdk-17.0.21.1+2",
                "OpenJDK17U-jdk_x64_windows_hotspot_17.0.21.1_2.zip",
                "OpenJDK17U-jre_x64_windows_hotspot_17.0.21.1_2.zip",
            ),
            (
                21,
                "jdk-21.0.13.1+2",
                "OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip",
                "OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip",
            ),
            (
                25,
                "jdk-25.0.5.1+2",
                "OpenJDK25U-jdk_x64_windows_hotspot_25.0.5.1_2.zip",
                "OpenJDK25U-jre_x64_windows_hotspot_25.0.5.1_2.zip",
            ),
        ];
        for (major, tag, jdk, jre) in cases {
            assert_eq!(
                github_release_asset_name(major, tag, JavaImageType::Jdk).as_deref(),
                Some(jdk),
                "JDK asset name for Java {major}"
            );
            assert_eq!(
                github_release_asset_name(major, tag, JavaImageType::Jre).as_deref(),
                Some(jre),
                "JRE asset name for Java {major}"
            );
            let jdk_url = github_release_asset_url(major, tag, jdk);
            assert!(jdk_url.starts_with(&format!(
                "https://github.com/adoptium/temurin{major}-binaries/releases/download/"
            )));
            assert!(jdk_url.ends_with(jdk));
            assert!(!jdk_url.contains(' '));
            if major == 16 {
                assert!(jdk_url.contains("jdk-16.0.2%2B7"));
            }
        }
        // Non-GA/pre-release or malformed tags are not accepted as stable
        // download sources.
        assert!(github_release_asset_name(21, "jdk-21.0.13.1-ea+2", JavaImageType::Jdk).is_none());
        assert!(github_release_asset_name(8, "jdk8u514", JavaImageType::Jdk).is_none());
        assert!(github_release_asset_name(17, "jdk-21.0.13.1+2", JavaImageType::Jdk).is_none());
    }

    #[test]
    fn github_latest_redirect_and_tag_validation_are_strict() {
        let url = reqwest::Url::parse(
            "https://github.com/adoptium/temurin21-binaries/releases/tag/jdk-21.0.13.1%2B2",
        )
        .unwrap();
        let tag = github_tag_from_redirect_url(21, &url).unwrap();
        assert_eq!(tag, "jdk-21.0.13.1+2");
        let info = parse_github_release_tag(21, &tag).unwrap();
        assert_eq!(info.release_name, "jdk-21.0.13.1+2");
        assert_eq!(info.latest_version, vec![21, 0, 13, 1, 2]);
        assert_eq!(info.source, "Adoptium GitHub releases");

        // GitHub's live redirect keeps the literal `+` in the tag for older
        // releases (e.g. jdk-16.0.2+7), so both forms must decode identically.
        let literal_plus = reqwest::Url::parse(
            "https://github.com/adoptium/temurin16-binaries/releases/tag/jdk-16.0.2+7",
        )
        .unwrap();
        let tag = github_tag_from_redirect_url(16, &literal_plus).unwrap();
        assert_eq!(tag, "jdk-16.0.2+7");
        let info = parse_github_release_tag(16, &tag).unwrap();
        assert_eq!(info.release_name, "jdk-16.0.2+7");
        assert_eq!(info.latest_version, vec![16, 0, 2, 0, 7]);

        // The same tag URL cannot be reused for another major or host.
        assert!(github_tag_from_redirect_url(17, &url).is_err());
        let other_host = reqwest::Url::parse(
            "https://example.com/adoptium/temurin21-binaries/releases/tag/jdk-21.0.13.1%2B2",
        )
        .unwrap();
        assert!(github_tag_from_redirect_url(21, &other_host).is_err());
        assert!(parse_github_release_tag(21, "jdk-17.0.21.1+2").is_err());
        assert!(parse_github_release_tag(21, "jdk-21.0.13.1-ea+2").is_err());
        assert!(parse_github_release_tag(21, "  ").is_err());
    }

    #[tokio::test]
    async fn github_package_resolution_rejects_unrecognized_release_tags_without_network() {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        for tag in ["jdk-21.0.13.1-ea+2", "jdk-17.0.21.1+2", "garbage"] {
            let hint = AdoptiumReleaseInfo {
                release_name: tag.to_string(),
                latest_version: vec![21],
                source: "Adoptium API",
            };
            let error = resolve_github_java_package(&client, 21, JavaImageType::Jdk, Some(&hint))
                .await
                .unwrap_err();
            assert!(
                error.contains("not a recognized Temurin jdk GA tag"),
                "unexpected error for {tag}: {error}"
            );
        }
    }

    #[test]
    fn official_sha256_asset_parser_requires_exact_filename_and_digest() {
        let name = "OpenJDK8U-jdk_x64_windows_hotspot_8u514b01.zip";
        let digest = "c26f8d03fdebd096851fd1affedf1bffea065073931caa898ea4af64d06e8a47";
        assert_eq!(
            parse_sha256_text(&format!("{digest}  {name}\n"), name).unwrap(),
            digest
        );
        assert_eq!(
            parse_sha256_text(&format!("{}  {name}\n", digest.to_ascii_uppercase()), name).unwrap(),
            digest
        );
        assert!(parse_sha256_text(&format!("{digest}  other.zip\n"), name).is_err());
        assert!(parse_sha256_text(&format!("deadbeef  {name}\n"), name).is_err());
        assert!(parse_sha256_text("", name).is_err());
        assert!(parse_sha256_text(&format!("{digest}  {name}\nextra"), name).is_err());
    }

    #[test]
    fn adoptium_package_selection_respects_image_type_and_missing_binaries() {
        let json = r#"[{
          "binaries": [
            {
              "os": "windows",
              "architecture": "x64",
              "image_type": "jdk",
              "package": {
                "name": "OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip",
                "link": "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip",
                "checksum": "bbebea1469996b276683c9299c227b294f85c847039c82633218186a4ad4fbf2"
              },
              "installer": null
            },
            {
              "os": "windows",
              "architecture": "x64",
              "image_type": "jre",
              "package": {
                "name": "OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip",
                "link": "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip",
                "checksum": "e15ee1e54a5a3b38027a09cedfa87bc3348d7dd3ce50866dd3d9671d7fffc6c1"
              },
              "installer": null
            }
          ]
        }]"#;
        let data: Vec<AdoptiumVersionData> = serde_json::from_str(json).unwrap();
        let jdk = select_adoptium_package(data.clone(), 21, JavaImageType::Jdk).unwrap();
        assert_eq!(
            jdk.name,
            "OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip"
        );
        assert_eq!(jdk.source, "Adoptium API");
        let jre = select_adoptium_package(data, 21, JavaImageType::Jre).unwrap();
        assert_eq!(
            jre.name,
            "OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip"
        );

        let only_jdk: Vec<AdoptiumVersionData> = serde_json::from_str(
            r#"[{"binaries":[{"os":"windows","architecture":"x64","image_type":"jdk","package":{"name":"a.zip","link":"https://github.com/a.zip","checksum":"x"},"installer":null}]}]"#,
        )
        .unwrap();
        assert!(select_adoptium_package(only_jdk, 16, JavaImageType::Jre)
            .unwrap_err()
            .contains("No Windows x64 jre package"));
        assert!(select_adoptium_package(Vec::new(), 25, JavaImageType::Jdk)
            .unwrap_err()
            .contains("No Java 25 GA release"));
    }

    #[tokio::test]
    async fn download_metadata_falls_back_to_github_and_retries_after_network_error() {
        fn package(source: &'static str, name: &str) -> ResolvedJavaPackage {
            ResolvedJavaPackage {
                name: name.to_string(),
                link: format!("https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/{name}"),
                checksum: Some("a".repeat(64)),
                source,
            }
        }

        let fallback_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fallback_calls_clone = fallback_calls.clone();
        let github_package = package(
            "Adoptium GitHub releases",
            "OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip",
        );
        let resolved = resolve_java_package_with_fallback(
            "Adoptium API",
            || async { Err::<ResolvedJavaPackage, String>("Adoptium timeout".into()) },
            "official GitHub releases",
            || {
                let calls = fallback_calls_clone.clone();
                let pkg = github_package.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(pkg)
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(resolved.source, "Adoptium GitHub releases");
        assert_eq!(fallback_calls.load(Ordering::SeqCst), 1);

        // Primary success must not touch GitHub.
        let unused_fallback_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let unused_clone = unused_fallback_calls.clone();
        let primary_package = package("Adoptium API", "primary.zip");
        let resolved = resolve_java_package_with_fallback(
            "Adoptium API",
            || {
                let pkg = primary_package.clone();
                async move { Ok(pkg) }
            },
            "official GitHub releases",
            || {
                let calls = unused_clone.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(package("Adoptium GitHub releases", "unused.zip"))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(resolved.source, "Adoptium API");
        assert_eq!(unused_fallback_calls.load(Ordering::SeqCst), 0);

        // Both unavailable: the error names both sources and a later retry can
        // still succeed (no negative cache / sticky failure).
        let failed = resolve_java_package_with_fallback(
            "Adoptium API",
            || async { Err::<ResolvedJavaPackage, String>("primary down".into()) },
            "official GitHub releases",
            || async { Err::<ResolvedJavaPackage, String>("github down".into()) },
        )
        .await
        .unwrap_err();
        assert!(failed.contains("Adoptium API"));
        assert!(failed.contains("primary down"));
        assert!(failed.contains("official GitHub releases"));
        assert!(failed.contains("github down"));

        let retry_package = package("Adoptium API", "retry.zip");
        let resolved = resolve_java_package_with_fallback(
            "Adoptium API",
            || {
                let pkg = retry_package.clone();
                async move { Ok(pkg) }
            },
            "official GitHub releases",
            || async { Err::<ResolvedJavaPackage, String>("unused".into()) },
        )
        .await
        .unwrap();
        assert_eq!(resolved.name, "retry.zip");
    }

    #[tokio::test]
    async fn github_checksum_fetch_handles_missing_asset_and_valid_response() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn serve_once(response: String) -> (String, tokio::task::JoinHandle<()>) {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 2048];
                let _ = socket.read(&mut request).await;
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
            (format!("http://{addr}/asset.zip.sha256.txt"), handle)
        }

        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();

        // Missing JRE 16 (or any absent asset) must fail before download.
        let (url, handle) = serve_once(
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        let error = fetch_github_sha256(
            &client,
            &url,
            "OpenJDK16U-jre_x64_windows_hotspot_16.0.2_7.zip",
        )
        .await
        .unwrap_err();
        handle.await.unwrap();
        assert!(error.contains("does not contain the expected asset"));
        assert!(error.contains("404"));

        // Valid official checksum response.
        let hash = "c26f8d03fdebd096851fd1affedf1bffea065073931caa898ea4af64d06e8a47";
        let name = "OpenJDK8U-jdk_x64_windows_hotspot_8u514b01.zip";
        let body = format!("{hash}  {name}\n");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (url, handle) = serve_once(response).await;
        let parsed = fetch_github_sha256(&client, &url, name).await.unwrap();
        handle.await.unwrap();
        assert_eq!(parsed, hash);
    }

    #[test]
    fn extract_archive_rejects_corrupted_zip() {
        let dir = unique("corrupt-zip");
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("corrupt.zip");
        std::fs::write(&archive, b"this is not a zip archive").unwrap();
        let dest = dir.join("staging");
        assert!(extract_archive(&archive, &dest).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn network_failures_are_unavailable_not_a_security_verdict() {
        assert_eq!(
            java_security_status_for_error(&JavaReleaseCheckError::Unavailable("timeout".into())),
            JavaSecurityStatus::Unavailable
        );
        assert_eq!(
            java_security_status_for_error(&JavaReleaseCheckError::Invalid("bad data".into())),
            JavaSecurityStatus::Error
        );
        assert_eq!(
            serde_json::to_string(&JavaSecurityStatus::Unavailable).unwrap(),
            "\"unavailable\""
        );
        // The existing classifier still maps a real newer GA to an update
        // request, and an unparseable response never becomes "up to date".
        assert_eq!(
            classify_java_security("21.0.9", "jdk-21.0.13.1+2").0,
            JavaSecurityStatus::UpdateAvailable
        );
        assert_eq!(
            classify_java_security("21.0.13.1", "garbage").0,
            JavaSecurityStatus::Error
        );
    }

    // ---- Full GitHub-fallback download-path acceptance tests ----------------

    #[derive(Clone, Debug)]
    struct MockRequest {
        method: String,
        target: String,
    }

    #[derive(Clone)]
    struct MockResponse {
        status: u16,
        reason: &'static str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl MockResponse {
        fn ok(body: impl Into<Vec<u8>>) -> Self {
            Self {
                status: 200,
                reason: "OK",
                headers: Vec::new(),
                body: body.into(),
            }
        }

        fn status(status: u16, reason: &'static str) -> Self {
            Self {
                status,
                reason,
                headers: Vec::new(),
                body: Vec::new(),
            }
        }

        fn header(mut self, name: &str, value: impl Into<String>) -> Self {
            self.headers.push((name.to_string(), value.into()));
            self
        }

        fn redirect(location: impl Into<String>) -> Self {
            Self::status(302, "Found").header("Location", location)
        }

        fn json(body: impl Into<String>) -> Self {
            Self::ok(body.into().into_bytes()).header("Content-Type", "application/json")
        }
    }

    struct MockHttpServer {
        addr: std::net::SocketAddr,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for MockHttpServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn start_mock_http_server<F>(handler: F) -> MockHttpServer
    where
        F: Fn(&MockRequest, std::net::SocketAddr) -> MockResponse + Send + Sync + 'static,
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    loop {
                        match socket.read(&mut chunk).await {
                            Ok(0) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 65_536 {
                                    break;
                                }
                            }
                            Err(_) => return,
                        }
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let mut request_line = text.lines().next().unwrap_or("").split_whitespace();
                    let request = MockRequest {
                        method: request_line.next().unwrap_or("").to_string(),
                        target: request_line.next().unwrap_or("").to_string(),
                    };
                    let response = handler(&request, addr);
                    let mut head = format!(
                        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        response.status,
                        response.reason,
                        response.body.len()
                    );
                    for (name, value) in &response.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    let mut bytes = head.into_bytes();
                    bytes.extend_from_slice(&response.body);
                    let _ = socket.write_all(&bytes).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        MockHttpServer { addr, task }
    }

    struct TestSourceOverride {
        major: u32,
    }

    impl TestSourceOverride {
        fn install(
            major: u32,
            adoptium_api: String,
            github_repos: String,
            client: reqwest::Client,
        ) -> Self {
            test_source_bases()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(major, (adoptium_api, github_repos));
            test_clients()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(major, client);
            latest_java_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&major);
            Self { major }
        }
    }

    impl Drop for TestSourceOverride {
        fn drop(&mut self) {
            test_source_bases()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&self.major);
            test_clients()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&self.major);
            latest_java_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&self.major);
        }
    }

    fn loopback_download_client() -> reqwest::Client {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(5))
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let url = attempt.url();
                let allowed = attempt.previous().len() < 10
                    && url.scheme() == "http"
                    && url.host_str() == Some("127.0.0.1")
                    && url.port().is_some();
                if allowed {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()
            .unwrap()
    }

    fn production_policy_download_client() -> reqwest::Client {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(5))
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_proxy()
            .redirect(crate::download::redirect_policy())
            .build()
            .unwrap()
    }

    #[derive(Clone)]
    struct DownloadFixtureConfig {
        major: u32,
        asset_name: String,
        archive_bytes: Vec<u8>,
        checksum_body: String,
        fail_final_times: usize,
        adoptium_info_ok: bool,
        /// `None` redirects to the local mock CDN, `Some(None)` serves the
        /// checksum directly without a redirect, `Some(Some(url))` redirects
        /// to an arbitrary URL (used to test redirect rejection).
        sha_redirect_to: Option<Option<String>>,
        archive_redirect_to: Option<String>,
    }

    struct DownloadFixture {
        #[allow(dead_code)]
        server: MockHttpServer,
        #[allow(dead_code)]
        sources: TestSourceOverride,
        client: reqwest::Client,
        requests: Arc<Mutex<Vec<MockRequest>>>,
        final_attempts: Arc<std::sync::atomic::AtomicUsize>,
    }

    async fn spawn_download_fixture(
        config: DownloadFixtureConfig,
        production_redirect_policy: bool,
    ) -> DownloadFixture {
        let major = config.major;
        let asset_name = config.asset_name.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_for_handler = requests.clone();
        let final_attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let final_attempts_for_handler = final_attempts.clone();

        let checksum_body = config.checksum_body.clone();
        let archive_bytes = config.archive_bytes.clone();
        let fail_final_times = config.fail_final_times;
        let adoptium_info_ok = config.adoptium_info_ok;
        let sha_redirect_to = config.sha_redirect_to.clone();
        let archive_redirect_to = config.archive_redirect_to.clone();
        let asset_name_for_handler = asset_name.clone();

        let server = start_mock_http_server(move |req, addr| {
            requests_for_handler
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(req.clone());
            let path = req.target.split('?').next().unwrap_or(&req.target);
            let release = format!("jdk-{major}.0.1+1");
            if path == "/v3/info/release_names" {
                return if adoptium_info_ok {
                    MockResponse::json(format!(r#"{{"releases":["{release}"]}}"#))
                } else {
                    MockResponse::status(503, "Service Unavailable")
                };
            }
            if path.starts_with(&format!("/v3/assets/feature_releases/{major}/")) {
                return MockResponse::status(503, "Service Unavailable").header("Retry-After", "0");
            }
            if path == format!("/adoptium/temurin{major}-binaries/releases/latest") {
                return MockResponse::redirect(format!(
                    "http://{addr}/adoptium/temurin{major}-binaries/releases/tag/{}",
                    urlencoding::encode(&release)
                ));
            }
            let tag_path = format!(
                "/adoptium/temurin{major}-binaries/releases/tag/{}",
                urlencoding::encode(&release)
            );
            if path == tag_path {
                return MockResponse::ok(Vec::new());
            }
            if path.ends_with(&format!("{asset_name_for_handler}.sha256.txt"))
                && path.contains("/releases/download/")
            {
                let location = match &sha_redirect_to {
                    Some(None) => {
                        return MockResponse::ok(checksum_body.clone().into_bytes())
                            .header("Content-Type", "text/plain");
                    }
                    Some(Some(location)) => location.clone(),
                    None => format!("http://{addr}/cdn/{asset_name_for_handler}.sha256.txt"),
                };
                return MockResponse::redirect(location);
            }
            if path.ends_with(&asset_name_for_handler) && path.contains("/releases/download/") {
                let location = archive_redirect_to
                    .clone()
                    .unwrap_or_else(|| format!("http://{addr}/cdn/{asset_name_for_handler}"));
                return MockResponse::redirect(location);
            }
            if path == format!("/cdn/{asset_name_for_handler}.sha256.txt") {
                return MockResponse::ok(checksum_body.clone().into_bytes())
                    .header("Content-Type", "text/plain");
            }
            if path == format!("/cdn/{asset_name_for_handler}") {
                return MockResponse::redirect(format!(
                    "http://{addr}/final/{asset_name_for_handler}"
                ));
            }
            if path == format!("/final/{asset_name_for_handler}") {
                let attempt = final_attempts_for_handler
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    + 1;
                if attempt <= fail_final_times {
                    return MockResponse::status(500, "Internal Server Error");
                }
                return MockResponse::ok(archive_bytes.clone())
                    .header("Content-Type", "application/zip");
            }
            MockResponse::status(404, "Not Found")
        })
        .await;

        let client = if production_redirect_policy {
            production_policy_download_client()
        } else {
            loopback_download_client()
        };
        let sources = TestSourceOverride::install(
            major,
            format!("http://{}/v3", server.addr),
            format!("http://{}/adoptium", server.addr),
            client.clone(),
        );

        DownloadFixture {
            server,
            sources,
            client,
            requests,
            final_attempts,
        }
    }

    fn test_jdk_zip_bytes(major: u32) -> Vec<u8> {
        use std::io::Write;
        let root = format!("jdk-{major}.0.1+1");
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            for (name, bytes) in [
                (
                    format!("{root}/bin/java.exe"),
                    b"new-java-payload".as_slice(),
                ),
                (
                    format!("{root}/release"),
                    b"JAVA_VERSION=\"test\"".as_slice(),
                ),
            ] {
                writer
                    .start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn sha256_of(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(bytes))
    }

    fn fixture_asset_name(major: u32) -> String {
        format!("OpenJDK{major}U-jdk_x64_windows_hotspot_{major}.0.1_1.zip")
    }

    fn make_old_runtime(data_dir: &Path, major: u32) -> PathBuf {
        let runtime = data_dir.join("java").join(format!("jdk-{major}"));
        std::fs::create_dir_all(runtime.join("bin")).unwrap();
        std::fs::write(runtime.join("bin/java.exe"), b"old-java").unwrap();
        std::fs::write(runtime.join("old-marker.txt"), b"old").unwrap();
        std::fs::write(runtime.join(".extracted"), b"1").unwrap();
        runtime
    }

    fn assert_runtime_untouched(runtime: &Path) {
        assert_eq!(
            std::fs::read(runtime.join("bin/java.exe")).unwrap(),
            b"old-java"
        );
        assert_eq!(
            std::fs::read(runtime.join("old-marker.txt")).unwrap(),
            b"old"
        );
    }

    fn assert_no_download_leftovers(data_dir: &Path, major: u32) {
        let java_dir = data_dir.join("java");
        let dir_prefix = format!(".jdk-{major}-");
        let file_prefix = format!(".java-{major}-");
        let leftovers: Vec<String> = std::fs::read_dir(&java_dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with(&dir_prefix) || name.starts_with(&file_prefix))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary download/staging state leaked: {leftovers:?}"
        );
    }

    async fn run_download_inner(
        major: u32,
        data_dir: &Path,
        client: &reqwest::Client,
        probe_ok: bool,
        before_publish_ok: bool,
    ) -> (Result<ManagedJavaRuntime>, Vec<String>, usize) {
        let stages = Arc::new(Mutex::new(Vec::new()));
        let stages_for_emit = stages.clone();
        let emit = move |_percent: f64, stage: &str, _message: &str| {
            stages_for_emit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(stage.to_string());
        };
        let probe_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let probe_calls_for_probe = probe_calls.clone();
        let probe = move |path: &Path| {
            probe_calls_for_probe.fetch_add(1, Ordering::SeqCst);
            if probe_ok {
                Some(crate::java::JavaInstallation {
                    path: path.to_path_buf(),
                    version: format!("{major}.0.1"),
                    major_version: major,
                    is_64bit: true,
                    vendor: "Eclipse Adoptium".to_string(),
                    arch: crate::java::JavaArch::X86_64,
                })
            } else {
                None
            }
        };
        let before_publish = move || before_publish_ok;
        let hooks = JavaDownloadHooks {
            emit_progress: &emit,
            probe_java: &probe,
            client: Some(client.clone()),
        };
        let result =
            download_java_runtime_inner_with(major, data_dir, true, Some(&before_publish), &hooks)
                .await;
        let stages = stages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        (result, stages, probe_calls.load(Ordering::SeqCst))
    }

    #[test]
    fn github_release_asset_redirect_hosts_are_allowlisted() {
        let release_asset = "https://release-assets.githubusercontent.com/github-production-release-asset/602574963/abc?sp=r&sv=2018-11-09&se=2026-12-21T11%3A25%3A00Z&sig=xyz";
        assert!(crate::is_allowed_download_host(release_asset));
        assert!(crate::download::validate_download_url(release_asset).is_ok());
        assert!(crate::is_allowed_download_host(
            "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip"
        ));
        assert!(crate::is_allowed_download_host(
            "https://objects.githubusercontent.com/github-production-release-asset/abc"
        ));
        for rejected in [
            "http://release-assets.githubusercontent.com/github-production-release-asset/abc",
            "https://release-assets.githubusercontent.com.evil.example/payload",
            "https://release-assets.githubusercontent.com@evil.example/payload",
            "https://release-assets.githubusercontent.com:8443/payload",
            "https://evil.example/payload",
        ] {
            assert!(
                !crate::is_allowed_download_host(rejected),
                "must reject {rejected}"
            );
            assert!(
                crate::download::validate_download_url(rejected).is_err(),
                "must reject {rejected}"
            );
        }
    }

    #[tokio::test]
    async fn github_fallback_full_download_succeeds_when_adoptium_assets_fail() {
        let major = 681u32;
        let dir = unique("full-fallback-assets-down");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let sha = sha256_of(&archive);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive,
                checksum_body: format!("{sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: true,
                sha_redirect_to: None,
                archive_redirect_to: None,
            },
            false,
        )
        .await;

        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let installed = result.expect("GitHub fallback must install the verified runtime");
        assert_eq!(installed.major_version, major);
        assert_eq!(installed.version, format!("{major}.0.1"));
        assert_eq!(probe_calls, 1);
        assert_eq!(
            std::fs::read(runtime.join("bin/java.exe")).unwrap(),
            b"new-java-payload"
        );
        assert!(!runtime.join("old-marker.txt").exists());
        assert_eq!(
            fixture.final_attempts.load(Ordering::SeqCst),
            1,
            "the archive must be downloaded exactly once after the checksum matched"
        );
        let expected_stages = [
            "resolving",
            "downloading",
            "extracting",
            "verifying",
            "done",
        ];
        assert_eq!(stages.first().map(String::as_str), Some("resolving"));
        assert_eq!(stages.last().map(String::as_str), Some("done"));
        for expected in expected_stages {
            assert!(
                stages.iter().any(|stage| stage == expected),
                "missing stage {expected}: {stages:?}"
            );
        }
        let stage_pos = |name: &str| stages.iter().position(|stage| stage == name).unwrap();
        assert!(stage_pos("resolving") < stage_pos("downloading"));
        assert!(stage_pos("downloading") < stage_pos("extracting"));
        assert!(stage_pos("extracting") < stage_pos("verifying"));
        assert!(stage_pos("verifying") < stage_pos("done"));

        let requests = fixture
            .requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let targets: Vec<&str> = requests.iter().map(|req| req.target.as_str()).collect();
        let assets_attempts = targets
            .iter()
            .filter(|target| target.contains("/v3/assets/feature_releases/"))
            .count();
        assert!(
            assets_attempts >= 3,
            "the Adoptium Assets API must have been tried and failed: {targets:?}"
        );
        assert!(targets.iter().any(|target| {
            target.contains("/releases/download/")
                && target.ends_with(&format!("{asset_name}.sha256.txt"))
        }));
        assert!(targets
            .iter()
            .any(|target| *target == format!("/cdn/{asset_name}.sha256.txt")));
        assert!(targets.iter().any(|target| {
            target.contains("/releases/download/")
                && target.ends_with(&asset_name)
                && !target.ends_with(".sha256.txt")
        }));
        assert!(targets
            .iter()
            .any(|target| *target == format!("/cdn/{asset_name}")));
        assert!(targets
            .iter()
            .any(|target| *target == format!("/final/{asset_name}")));
        assert_no_download_leftovers(&dir, major);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn github_fallback_full_download_succeeds_when_adoptium_is_unavailable() {
        let major = 682u32;
        let dir = unique("full-fallback-all-adoptium-down");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let sha = sha256_of(&archive);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive,
                checksum_body: format!("{sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: false,
                sha_redirect_to: None,
                archive_redirect_to: None,
            },
            false,
        )
        .await;

        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let installed = result.expect("GitHub fallback must resolve the tag and install");
        assert_eq!(installed.version, format!("{major}.0.1"));
        assert_eq!(probe_calls, 1);
        assert_eq!(
            std::fs::read(runtime.join("bin/java.exe")).unwrap(),
            b"new-java-payload"
        );
        assert!(!runtime.join("old-marker.txt").exists());
        for expected in [
            "resolving",
            "downloading",
            "extracting",
            "verifying",
            "done",
        ] {
            assert!(stages.iter().any(|stage| stage == expected));
        }
        let requests = fixture
            .requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        assert!(requests.iter().any(|req| {
            req.method == "HEAD"
                && req.target.contains(&format!(
                    "/adoptium/temurin{major}-binaries/releases/latest"
                ))
        }));
        assert!(requests.iter().any(|req| {
            req.target
                .contains(&format!("/adoptium/temurin{major}-binaries/releases/tag/"))
        }));
        assert_no_download_leftovers(&dir, major);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn github_fallback_checksum_mismatch_blocks_extraction_and_preserves_old_runtime() {
        let major = 683u32;
        let dir = unique("full-fallback-bad-sha");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let asset_name = fixture_asset_name(major);
        let wrong_sha = if sha256_of(&archive) == "0".repeat(64) {
            "1".repeat(64)
        } else {
            "0".repeat(64)
        };
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive,
                checksum_body: format!("{wrong_sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: true,
                sha_redirect_to: None,
                archive_redirect_to: None,
            },
            false,
        )
        .await;

        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let error = result.expect_err("a mismatching SHA-256 must fail closed");
        assert!(
            error.to_string().contains("checksum mismatch"),
            "unexpected error: {error}"
        );
        assert_eq!(probe_calls, 0, "checksum failure must happen before probe");
        assert!(
            !stages.iter().any(|stage| stage == "extracting"),
            "checksum failure must happen before extraction: {stages:?}"
        );
        assert!(
            !stages
                .iter()
                .any(|stage| stage == "verifying" || stage == "done"),
            "nothing may be verified or published: {stages:?}"
        );
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn github_fallback_failed_download_preserves_old_runtime_and_retry_succeeds() {
        let major = 684u32;
        let dir = unique("full-fallback-retry");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let sha = sha256_of(&archive);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive,
                checksum_body: format!("{sha}  {asset_name}\n"),
                fail_final_times: 1,
                adoptium_info_ok: true,
                sha_redirect_to: None,
                archive_redirect_to: None,
            },
            false,
        )
        .await;

        let (first, first_stages, first_probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let error = first.expect_err("the simulated HTTP 500 must fail the download");
        assert!(
            error.to_string().contains("HTTP 500"),
            "unexpected error: {error}"
        );
        assert_eq!(first_probe_calls, 0);
        assert!(!first_stages.iter().any(|stage| stage == "extracting"));
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);
        assert_eq!(fixture.final_attempts.load(Ordering::SeqCst), 1);

        let (retry, retry_stages, retry_probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let installed = retry.expect("the retry must succeed through the GitHub fallback");
        assert_eq!(installed.version, format!("{major}.0.1"));
        assert_eq!(retry_probe_calls, 1);
        assert_eq!(
            std::fs::read(runtime.join("bin/java.exe")).unwrap(),
            b"new-java-payload"
        );
        assert!(!runtime.join("old-marker.txt").exists());
        assert_eq!(fixture.final_attempts.load(Ordering::SeqCst), 2);
        assert!(retry_stages.iter().any(|stage| stage == "done"));
        assert_no_download_leftovers(&dir, major);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn github_fallback_extraction_and_probe_failures_preserve_old_runtime() {
        // Corrupted ZIP with a matching official checksum: extraction fails
        // after the checksum passed, but the published runtime is untouched.
        let major = 685u32;
        let dir = unique("full-fallback-bad-zip");
        let runtime = make_old_runtime(&dir, major);
        let corrupted_zip = b"PK\x03\x04this is not a complete zip archive".to_vec();
        let corrupted_sha = sha256_of(&corrupted_zip);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: corrupted_zip,
                checksum_body: format!("{corrupted_sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: true,
                sha_redirect_to: None,
                archive_redirect_to: None,
            },
            false,
        )
        .await;
        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let error = result.expect_err("a corrupted ZIP must fail extraction");
        assert!(
            error.to_string().contains("Invalid archive") || error.to_string().contains("Archive"),
            "unexpected error: {error}"
        );
        assert_eq!(probe_calls, 0);
        assert!(stages.iter().any(|stage| stage == "extracting"));
        assert!(!stages
            .iter()
            .any(|stage| stage == "verifying" || stage == "done"));
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);
        let _ = std::fs::remove_dir_all(&dir);

        // Valid ZIP + matching checksum, but the JVM probe fails: nothing is
        // published and the previous runtime stays intact.
        let major = 686u32;
        let dir = unique("full-fallback-probe-fail");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let sha = sha256_of(&archive);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive,
                checksum_body: format!("{sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: true,
                sha_redirect_to: None,
                archive_redirect_to: None,
            },
            false,
        )
        .await;
        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, false, true).await;
        let error = result.expect_err("a failed probe must not publish the runtime");
        assert!(
            error
                .to_string()
                .contains("Failed to verify extracted Java runtime"),
            "unexpected error: {error}"
        );
        assert_eq!(probe_calls, 1);
        assert!(stages.iter().any(|stage| stage == "verifying"));
        assert!(!stages.iter().any(|stage| stage == "done"));
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);

        // Fully verified archive, but the environment guard rejects publish:
        // the previous runtime is kept.
        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, false).await;
        let error = result.expect_err("the before_publish guard must block publication");
        assert!(
            error.to_string().contains("existing Java runtime was kept"),
            "unexpected error: {error}"
        );
        assert_eq!(probe_calls, 1);
        assert!(stages.iter().any(|stage| stage == "verifying"));
        assert!(!stages.iter().any(|stage| stage == "done"));
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn both_release_sources_unavailable_report_error_and_do_not_become_up_to_date() {
        let major = 689u32;
        clear_launch_java_check_failure(major);
        latest_java_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&major);
        let server =
            start_mock_http_server(|_req, _addr| MockResponse::status(503, "Service Unavailable"))
                .await;
        let _sources = TestSourceOverride::install(
            major,
            format!("http://{}/v3", server.addr),
            format!("http://{}/adoptium", server.addr),
            loopback_download_client(),
        );

        let check = check_managed_java_update_for_launch(major, "25.0.5").await;
        assert!(!check.update_available);
        assert_eq!(check.latest_version, None);
        let error = check
            .error
            .expect("both sources unavailable must be reported, never treated as up to date");
        assert!(error.contains("Adoptium API"), "unexpected error: {error}");
        assert!(
            error.contains("GitHub releases"),
            "unexpected error: {error}"
        );
        clear_launch_java_check_failure(major);
    }

    #[tokio::test]
    async fn github_fallback_blocks_redirect_to_arbitrary_host_for_checksum_and_archive() {
        // Checksum URL redirected to an arbitrary host: the production
        // redirect policy stops at the 302 and resolution fails before any
        // archive is downloaded or extracted.
        let major = 687u32;
        let dir = unique("full-fallback-evil-sha-redirect");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let sha = sha256_of(&archive);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive.clone(),
                checksum_body: format!("{sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: true,
                sha_redirect_to: Some(Some("https://evil.example/payload.sha256.txt".to_string())),
                archive_redirect_to: None,
            },
            true,
        )
        .await;
        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let error = result.expect_err("a redirect to an arbitrary host must not be followed");
        let text = error.to_string();
        assert!(
            text.contains("official GitHub releases") && text.contains("HTTP 302"),
            "unexpected error: {text}"
        );
        assert_eq!(probe_calls, 0);
        assert!(!stages
            .iter()
            .any(|stage| stage == "extracting" || stage == "done"));
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);
        assert_eq!(
            fixture.final_attempts.load(Ordering::SeqCst),
            0,
            "no archive request may happen after the checksum redirect was rejected"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Checksum resolves legitimately, but the archive URL redirects to an
        // arbitrary host: the download fails before extraction/publication.
        let major = 688u32;
        let dir = unique("full-fallback-evil-archive-redirect");
        let runtime = make_old_runtime(&dir, major);
        let archive = test_jdk_zip_bytes(major);
        let sha = sha256_of(&archive);
        let asset_name = fixture_asset_name(major);
        let fixture = spawn_download_fixture(
            DownloadFixtureConfig {
                major,
                asset_name: asset_name.clone(),
                archive_bytes: archive,
                checksum_body: format!("{sha}  {asset_name}\n"),
                fail_final_times: 0,
                adoptium_info_ok: true,
                sha_redirect_to: Some(None),
                archive_redirect_to: Some("https://evil.example/payload.zip".to_string()),
            },
            true,
        )
        .await;
        let (result, stages, probe_calls) =
            run_download_inner(major, &dir, &fixture.client, true, true).await;
        let error =
            result.expect_err("an archive redirect to an arbitrary host must not be followed");
        let text = error.to_string();
        assert!(
            text.contains("download failed with HTTP 302"),
            "unexpected error: {text}"
        );
        assert_eq!(probe_calls, 0);
        assert!(!stages
            .iter()
            .any(|stage| stage == "extracting" || stage == "done"));
        assert_runtime_untouched(&runtime);
        assert_no_download_leftovers(&dir, major);
        assert_eq!(fixture.final_attempts.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

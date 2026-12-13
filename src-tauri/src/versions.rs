use crate::error::{LauncherError, Result};
use crate::import::check_safe_remote_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Version manifest from Mojang
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VersionManifest {
    pub latest: LatestVersions,
    pub versions: Vec<VersionEntry>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct LatestVersions {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    pub time: String,
    #[serde(rename = "releaseTime")]
    pub release_time: String,
    pub sha1: String,
    #[serde(rename = "complianceLevel")]
    pub compliance_level: u32,
}

/// Detailed version info (from individual version JSON)
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VersionInfo {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    #[serde(rename = "mainClass")]
    pub main_class: String,
    #[serde(rename = "minecraftArguments", default)]
    pub minecraft_arguments: Option<String>,
    pub arguments: Option<Arguments>,
    pub libraries: Vec<Library>,
    pub downloads: Downloads,
    #[serde(rename = "assetIndex")]
    pub asset_index: AssetIndex,
    pub assets: String,
    #[serde(rename = "javaVersion", default)]
    pub java_version: Option<JavaVersionReq>,
    #[serde(rename = "complianceLevel", default)]
    pub compliance_level: u32,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct JavaVersionReq {
    pub component: String,
    #[serde(rename = "majorVersion")]
    pub major_version: u32,
}

impl VersionInfo {
    /// Java major version required by the manifest. Versions without a
    /// `javaVersion` field (1.6.4 and older) are Java 8-era — default to 8.
    pub fn required_java_major(&self) -> u32 {
        self.java_version
            .as_ref()
            .map(|v| v.major_version)
            .unwrap_or(8)
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<serde_json::Value>,
    #[serde(default)]
    pub jvm: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Downloads {
    pub client: DownloadInfo,
    #[serde(default)]
    pub server: Option<DownloadInfo>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DownloadInfo {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AssetIndex {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    #[serde(rename = "totalSize")]
    pub total_size: u64,
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    pub url: Option<String>,
    pub rules: Option<Vec<Rule>>,
    pub natives: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct LibraryDownloads {
    pub artifact: Option<LibraryArtifact>,
    pub classifiers: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct LibraryArtifact {
    pub path: String,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
}

/// Asset index mapping
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AssetIndexData {
    pub objects: std::collections::HashMap<String, AssetObject>,
    /// Legacy flag: launcher should mirror the whole index into
    /// `assets/virtual/legacy` (used by 1.7.x/1.8.x for old resource packs).
    #[serde(default)]
    pub map_to_resources: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
    /// When true (1.9+ indexes), the object is part of the virtual/legacy tree.
    #[serde(default, rename = "virtual")]
    pub is_virtual: bool,
}

impl AssetIndexData {
    /// Structural checks shared by every consumer of an asset index.
    ///
    /// This deliberately validates the publisher's parsed document, not the
    /// raw bytes. The raw SHA-1/size checks remain a separate, earlier step.
    /// Unknown JSON fields are tolerated: real Mojang indexes have grown new
    /// fields over time, and rejecting them would break historical versions.
    pub(crate) fn validate_structure(&self) -> Result<()> {
        if self.objects.is_empty() {
            return Err(LauncherError::Version(
                "Asset index contains no objects".to_string(),
            ));
        }
        for (name, object) in &self.objects {
            if name.is_empty() || name.contains('\0') {
                return Err(LauncherError::Version(
                    "Asset index contains an invalid asset name".to_string(),
                ));
            }
            if crate::download::is_unsafe_archive_path(name) {
                return Err(LauncherError::Version(format!(
                    "Asset index contains an unsafe asset name: {name}"
                )));
            }
            if !crate::download::is_valid_asset_hash(&object.hash) {
                return Err(LauncherError::Version(format!(
                    "Asset index contains an invalid hash for '{name}'"
                )));
            }
            if object.size == 0 {
                return Err(LauncherError::Version(format!(
                    "Asset index contains an invalid size for '{name}'"
                )));
            }
        }
        Ok(())
    }
}

/// Fetch version manifest from Mojang (with retries honoring Retry-After,
/// since Mojang periodically throttles this endpoint with HTTP 429).
pub async fn fetch_version_manifest() -> Result<VersionManifest> {
    tracing::info!(target: "launcher", "Fetching version manifest from Mojang");
    let client = crate::download::global_http_client()?;
    let manifest = crate::download::get_with_retry(
        client
            .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
            .timeout(std::time::Duration::from_secs(20)),
        "Mojang",
        4,
        &[1000, 2000, 4000],
    )
    .await
    .map_err(|e| {
        tracing::error!(target: "launcher", "Failed to fetch version manifest: {}", e);
        e
    })?
    .json::<VersionManifest>()
    .await
    .map_err(|e| {
        tracing::error!(target: "launcher", "Failed to parse version manifest: {}", e);
        e
    })?;
    Ok(manifest)
}

/// Fetch detailed version info
pub async fn fetch_version_info(url: &str) -> Result<VersionInfo> {
    tracing::info!(target: "launcher", "Fetching version info from {}", url);
    let client = crate::download::global_http_client()?;
    let info = crate::download::get_with_retry(
        client.get(url).timeout(std::time::Duration::from_secs(20)),
        "Mojang",
        4,
        &[1000, 2000, 4000],
    )
    .await
    .map_err(|e| {
        tracing::error!(target: "launcher", "Failed to fetch version info: {}", e);
        e
    })?
    .json::<VersionInfo>()
    .await
    .map_err(|e| {
        tracing::error!(target: "launcher", "Failed to parse version info: {}", e);
        e
    })?;
    Ok(info)
}

/// Upper bound for a publisher asset-index document. Real indexes are well
/// below 1 MiB; this prevents a mislabelled response from being buffered
/// without limit before the checksum is checked.
const MAX_ASSET_INDEX_BYTES: usize = 32 * 1024 * 1024;

/// Prepare the shared `assets/indexes` destination for publication without
/// following a junction/symlink out of the assets directory. All Asset Index
/// publication paths use this helper so Install, Launch, Import and Repair
/// enforce the same path boundary.
pub(crate) fn prepare_asset_index_path(assets_dir: &Path, index_path: &Path) -> Result<()> {
    let indexes_dir = assets_dir.join("indexes");
    crate::import::ensure_no_reparse_points(assets_dir, &indexes_dir)?;
    std::fs::create_dir_all(&indexes_dir)?;
    crate::import::ensure_no_reparse_points(assets_dir, &indexes_dir)?;
    crate::import::ensure_no_reparse_points(assets_dir, index_path)?;
    Ok(())
}

/// Validate the exact publisher bytes of an asset index before they are
/// published. The SHA-1 is the value from the official version metadata; an
/// empty value is the historical "metadata did not provide a checksum" case.
pub(crate) fn validate_asset_index_bytes(
    bytes: &[u8],
    expected_sha1: &str,
    expected_size: u64,
) -> Result<()> {
    if expected_size > 0 && bytes.len() as u64 != expected_size {
        return Err(LauncherError::Version(format!(
            "Asset index size mismatch: expected {expected_size} bytes, got {}",
            bytes.len()
        )));
    }
    if let Some(hash) = crate::integrity::HashSpec::from_sha1(expected_sha1)? {
        if !hash.verify_bytes(bytes) {
            return Err(LauncherError::Version(
                "Asset index SHA-1 does not match the publisher metadata".to_string(),
            ));
        }
    }
    Ok(())
}

/// Parse publisher bytes without rewriting them. Launcher defaults
/// (`virtual: false`, `map_to_resources: false`) exist only in this in-memory
/// representation; the original bytes remain the file on disk.
pub(crate) fn parse_asset_index_bytes(bytes: &[u8]) -> Result<AssetIndexData> {
    serde_json::from_slice(bytes).map_err(|e| {
        tracing::error!(target: "launcher", "Failed to parse asset index: {}", e);
        LauncherError::Version(format!("Failed to parse asset index: {e}"))
    })
}

#[cfg(test)]
type AssetIndexTestHook = std::sync::Arc<dyn Fn(&AssetIndexPublishState) + Send + Sync>;

#[cfg(test)]
struct AssetIndexTestHooks {
    before_lock: AssetIndexTestHook,
    after_lock: AssetIndexTestHook,
}

struct AssetIndexPublishState {
    /// Process-wide expected publisher checksum for this target. It prevents
    /// two callers from silently publishing different publisher documents for
    /// the same index id.
    expected_sha1: Mutex<Option<String>>,
    /// Deterministic test instrumentation; absent in production builds.
    #[cfg(test)]
    test_hooks: Mutex<Option<AssetIndexTestHooks>>,
}

static ASSET_INDEX_PUBLISH_STATES: OnceLock<Mutex<HashMap<String, Arc<AssetIndexPublishState>>>> =
    OnceLock::new();

fn asset_index_publish_key(path: &Path) -> String {
    let key = path.to_string_lossy().to_string();
    if cfg!(windows) {
        key.to_ascii_lowercase()
    } else {
        key
    }
}

fn asset_index_publish_state(path: &Path) -> Arc<AssetIndexPublishState> {
    let mut states = ASSET_INDEX_PUBLISH_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    states
        .entry(asset_index_publish_key(path))
        .or_insert_with(|| {
            Arc::new(AssetIndexPublishState {
                expected_sha1: Mutex::new(None),
                #[cfg(test)]
                test_hooks: Mutex::new(None),
            })
        })
        .clone()
}

#[cfg(test)]
impl AssetIndexPublishState {
    fn test_hook_before_lock(&self) {
        let hook = {
            let hooks = self
                .test_hooks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            hooks.as_ref().map(|hooks| hooks.before_lock.clone())
        };
        if let Some(hook) = hook {
            hook(self);
        }
    }

    fn test_hook_after_lock(&self) {
        let hook = {
            let hooks = self
                .test_hooks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            hooks.as_ref().map(|hooks| hooks.after_lock.clone())
        };
        if let Some(hook) = hook {
            hook(self);
        }
    }

    fn clear_test_hooks(&self) {
        *self
            .test_hooks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

#[cfg(test)]
fn install_asset_index_test_hooks<Before, After>(
    path: &Path,
    before_lock: Before,
    after_lock: After,
) -> Arc<AssetIndexPublishState>
where
    Before: Fn(&AssetIndexPublishState) + Send + Sync + 'static,
    After: Fn(&AssetIndexPublishState) + Send + Sync + 'static,
{
    let state = asset_index_publish_state(path);
    *state
        .test_hooks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(AssetIndexTestHooks {
        before_lock: Arc::new(before_lock),
        after_lock: Arc::new(after_lock),
    });
    state
}

/// Publish exactly the verified publisher bytes with an atomic replace.
/// Validation and pre-replacement write failures leave the old working index
/// in place. A post-replacement re-read/verification failure is reported
/// without restoring the previous file.
///
/// Publication is serialized per target path. A unique temporary filename is
/// used so two different instances repairing the same global index cannot
/// collide on `.name.tmp`. If a second caller presents a different non-empty
/// publisher checksum for the same index id, it is rejected instead of being
/// silently accepted as a last-writer-wins publication.
pub(crate) fn store_asset_index_bytes(
    path: &Path,
    bytes: &[u8],
    expected_sha1: &str,
    expected_size: u64,
) -> Result<AssetIndexData> {
    validate_asset_index_bytes(bytes, expected_sha1, expected_size)?;
    let index = parse_asset_index_bytes(bytes)?;
    index.validate_structure()?;

    let state = asset_index_publish_state(path);
    #[cfg(test)]
    state.test_hook_before_lock();
    let mut published = state
        .expected_sha1
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    #[cfg(test)]
    state.test_hook_after_lock();
    let expected = expected_sha1.trim().to_ascii_lowercase();
    if let Some(existing) = published.as_deref() {
        if expected.is_empty() {
            return Err(LauncherError::Version(format!(
                "Refusing to replace verified asset index {} with bytes that have no publisher checksum",
                path.display()
            )));
        }
        if existing != expected {
            return Err(LauncherError::Version(format!(
                "Conflicting publisher checksum for asset index {}: already published {}, requested {}",
                path.display(),
                existing,
                expected
            )));
        }
    }

    crate::instances::write_file_atomic_unique(path, bytes)?;
    // Re-read the published file: the write pipeline is shared with other
    // launcher files, and this catches an external replacement before we
    // return success to the caller.
    let stored = std::fs::read(path)?;
    validate_asset_index_bytes(&stored, expected_sha1, expected_size)?;
    if stored != bytes {
        return Err(LauncherError::Version(format!(
            "Asset index publication was replaced before verification: {}",
            path.display()
        )));
    }
    if !expected.is_empty() {
        *published = Some(expected);
    }
    Ok(index)
}

/// Fetch the raw publisher asset-index document and verify its exact bytes
/// before returning them. Callers must store these bytes unchanged (for
/// example via [`store_asset_index_bytes`]); they must not re-serialize the
/// parsed [`AssetIndexData`].
pub(crate) async fn fetch_asset_index_bytes(
    url: &str,
    expected_sha1: &str,
    expected_size: u64,
) -> Result<Vec<u8>> {
    fetch_asset_index_bytes_with_limit(url, expected_sha1, expected_size, MAX_ASSET_INDEX_BYTES)
        .await
}

/// Streaming implementation with an explicit testable limit. The production
/// caller always passes `MAX_ASSET_INDEX_BYTES`; tests use a small limit to
/// prove that a chunked response cannot bypass the cap.
async fn fetch_asset_index_bytes_with_limit(
    url: &str,
    expected_sha1: &str,
    expected_size: u64,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    // Fail on a malformed publisher checksum before making a network request.
    let expected = crate::integrity::HashSpec::from_sha1(expected_sha1)?;
    if expected_size > max_bytes as u64 {
        return Err(LauncherError::Version(format!(
            "Asset index is unreasonably large: metadata declares {expected_size} bytes"
        )));
    }
    tracing::info!(target: "launcher", "Fetching asset index from {}", url);
    let client = crate::download::global_http_client()?;
    let mut response = crate::download::get_with_retry(
        client.get(url).timeout(std::time::Duration::from_secs(20)),
        "Mojang",
        4,
        &[1000, 2000, 4000],
    )
    .await
    .map_err(|e| {
        tracing::error!(target: "launcher", "Failed to fetch asset index: {}", e);
        e
    })?;

    if let Some(length) = response.content_length() {
        if length > max_bytes as u64 {
            return Err(LauncherError::Version(format!(
                "Asset index is unreasonably large: {length} bytes"
            )));
        }
    }

    // Stream instead of `response.bytes()`: a chunked response has no
    // trustworthy Content-Length and must never be buffered past the cap.
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        tracing::error!(target: "launcher", "Failed to read asset index body: {}", e);
        LauncherError::Network(e)
    })? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(LauncherError::Version(format!(
                "Asset index is unreasonably large: more than {max_bytes} bytes"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    validate_asset_index_bytes(&bytes, expected_sha1, expected_size)?;
    if let Some(hash) = expected {
        tracing::info!(
            target: "launcher",
            "Asset index verified ({} bytes, {})",
            bytes.len(),
            hash.algorithm()
        );
    }
    Ok(bytes)
}

/// Architecture that native archives and Mojang `arch` rules are selected for.
///
/// This is the architecture of the **target JVM/environment**, not the Windows
/// kernel. It is a parameter rather than a hidden global so the selection can
/// be tested for every supported architecture.
///
/// [`TargetArch::current`] is the provisional source of truth available today:
/// it reflects the launcher binary's compile-time target. That matches the
/// managed x64 JVM on Windows x64 and in x64 emulation on Windows ARM64. A
/// native Windows ARM64 build with an x64 managed JVM would not match; M3 must
/// replace `current()` at the call site with the selected JVM's `os.arch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetArch {
    X86,
    X86_64,
    Arm64,
    /// A target architecture this launcher has no mapping for. No native
    /// archive is selected for it instead of guessing.
    Unknown,
}

impl TargetArch {
    /// Provisional target architecture (see the type documentation).
    pub fn current() -> Self {
        match std::env::consts::ARCH {
            "x86" => Self::X86,
            "x86_64" => Self::X86_64,
            "aarch64" => Self::Arm64,
            _ => Self::Unknown,
        }
    }

    /// Token used by Mojang's `os.arch` rules and by modern native artifact
    /// classifiers (`x86`, `x86_64`, `arm64`).
    fn mojang_name(self) -> Option<&'static str> {
        match self {
            Self::X86 => Some("x86"),
            Self::X86_64 => Some("x86_64"),
            Self::Arm64 => Some("arm64"),
            Self::Unknown => None,
        }
    }

    /// Token used by the legacy `natives-windows-${arch}` classifier form.
    /// Mojang only ever published `32` and `64` variants; `arm64` is kept for
    /// metadata that uses the same placeholder with an ARM64 classifier.
    fn legacy_token(self) -> Option<&'static str> {
        match self {
            Self::X86 => Some("32"),
            Self::X86_64 => Some("64"),
            Self::Arm64 => Some("arm64"),
            Self::Unknown => None,
        }
    }

    /// The architecture of a **specific JVM** (probed by M3.1) as the native
    /// selection target. This is the launch-path source of truth; the
    /// launcher process's own architecture (`current`) must never dominate
    /// it — an ARM64 JVM on an x64 launcher build still gets ARM64 natives.
    pub(crate) fn from_java_arch(arch: crate::java::JavaArch) -> Self {
        match arch {
            crate::java::JavaArch::X86 => Self::X86,
            crate::java::JavaArch::X86_64 => Self::X86_64,
            crate::java::JavaArch::Arm64 => Self::Arm64,
            crate::java::JavaArch::Unknown => Self::Unknown,
        }
    }

    fn matches_mojang(self, arch: &str) -> bool {
        self.mojang_name() == Some(arch)
    }
}

/// Maven classifier of a coordinate (`group:artifact:version[:classifier]`).
fn maven_classifier(name: &str) -> Option<&str> {
    let mut parts = name.split(':');
    parts.next()?;
    parts.next()?;
    parts.next()?;
    parts.next()
}

/// Architecture encoded in a modern Windows native artifact classifier.
///
/// Modern manifests list LWJGL natives as separate libraries, for example
/// `org.lwjgl:lwjgl:3.3.1:natives-windows`,
/// `...:natives-windows-x86` and `...:natives-windows-arm64`, with only an OS
/// rule. Returns `Some(Some(arch))` for a recognized Windows native bundle,
/// `Some(None)` for a Windows native bundle whose arch token is unsupported,
/// and `None` when the library is not a Windows native bundle.
fn windows_native_arch_from_name(name: &str) -> Option<Option<TargetArch>> {
    let suffix = maven_classifier(name)?.strip_prefix("natives-windows")?;
    match suffix {
        "" => Some(Some(TargetArch::X86_64)),
        "-x86" => Some(Some(TargetArch::X86)),
        "-arm64" => Some(Some(TargetArch::Arm64)),
        _ => Some(None),
    }
}

/// Whether this library requires knowing the native architecture: either a
/// modern architecture-specific bundle in its artifact name, or a legacy
/// `natives` map entry using the `${arch}` placeholder. An arch-neutral
/// legacy classifier (e.g. plain `natives-windows`) does NOT count.
fn lib_requires_windows_arch(lib: &Library) -> bool {
    if windows_native_arch_from_name(&lib.name).is_some() {
        return true;
    }
    lib.natives
        .as_ref()
        .and_then(|n| n.as_object())
        .and_then(|map| map.get("windows"))
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.contains("${arch}"))
}

/// Fail a native-selection pass when the target architecture is Unknown and
/// the metadata hard-requires a concrete architecture. Never guesses x64 for
/// an unknown JVM and never reaches for another architecture's natives; the
/// error explains what the user can do about it.
fn check_natives_resolvable_for(version_info: &VersionInfo, target: TargetArch) -> Result<()> {
    if target != TargetArch::Unknown {
        return Ok(());
    }
    let Some(first) = version_info
        .libraries
        .iter()
        .find(|lib| lib_requires_windows_arch(lib))
    else {
        return Ok(());
    };
    Err(LauncherError::Version(format!(
        "The architecture of the selected Java installation could not be determined, and this Minecraft version ships architecture-specific native libraries ({}). Pick a Java executable in the instance or launcher settings whose architecture can be probed, or reinstall that Java.",
        first.name
    )))
}

/// Check if a library should be included for a specific target architecture.
pub(crate) fn should_include_library_for(lib: &Library, target: TargetArch) -> bool {
    // Modern native artifacts encode their architecture in the Maven
    // classifier instead of an `os.arch` rule. Do not download or put another
    // architecture's natives on the classpath.
    match windows_native_arch_from_name(&lib.name) {
        Some(Some(arch)) if arch != target => return false,
        Some(None) => return false,
        _ => {}
    }

    let rules = match &lib.rules {
        Some(rules) => rules,
        None => return true,
    };

    let current_os = std::env::consts::OS;

    // Per the version.json spec: libraries with rules are included only if
    // the last matching rule allows them. If no rule matches (e.g. a
    // macOS-only library on Windows), the library must be excluded.
    let mut dominated_action = "disallow";

    for rule in rules {
        let matches = match &rule.os {
            None => true,
            Some(os_rule) => {
                let os_matches = match &os_rule.name {
                    Some(name) => name == current_os,
                    None => true,
                };
                let arch_matches = match &os_rule.arch {
                    Some(arch) => target.matches_mojang(arch),
                    None => true,
                };
                os_matches && arch_matches
            }
        };

        if matches {
            dominated_action = &rule.action;
        }
    }

    dominated_action == "allow"
}

/// Check if a library should be included for the launcher binary's own
/// architecture. This is the provisional install-path helper: no Java has
/// been selected yet when a version is installed. The launch path uses
/// [`should_include_library_for`] with the chosen JVM's architecture.
pub fn should_include_library(lib: &Library) -> bool {
    should_include_library_for(lib, TargetArch::current())
}

/// Convert Maven-style library name to path
/// e.g., "net.fabricmc:fabric-loader:0.15.0" → "net/fabricmc/fabric-loader/0.15.0/fabric-loader-0.15.0.jar"
pub fn maven_to_path(name: &str) -> String {
    let parts: Vec<&str> = name.split(':').collect();
    if parts.len() < 3 {
        return name.replace(':', "/");
    }
    let group = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];

    if parts.len() > 3 {
        let classifier = parts[3];
        format!(
            "{}/{}/{}/{}-{}-{}.jar",
            group, artifact, version, artifact, version, classifier
        )
    } else {
        format!(
            "{}/{}/{}/{}-{}.jar",
            group, artifact, version, artifact, version
        )
    }
}

/// Join a remote-supplied relative path onto a launcher-managed base after
/// validating it. Metadata that tries to escape the base must fail the
/// install/launch instead of being silently skipped, otherwise a required
/// library can disappear while the operation still reports success.
fn checked_remote_join(base: &Path, relative: &str) -> Result<PathBuf> {
    check_safe_remote_path(relative)?;
    let joined = base.join(relative);
    // Defense in depth: `check_safe_remote_path` already rejects absolute,
    // rooted and drive-prefixed paths; keep the containment check close to
    // the filesystem access as a second line of defense.
    if !joined.starts_with(base) {
        return Err(LauncherError::Version(format!(
            "Unsafe path in remote metadata: {}",
            relative
        )));
    }
    Ok(joined)
}

/// Return the native classifier for a specific target architecture (e.g.
/// "natives-windows") by reading the library's `natives` map, or None if not
/// applicable. A plain classifier is architecture-agnostic legacy metadata; an
/// `${arch}` placeholder is never resolved for `Unknown`.
pub(crate) fn native_classifier_for(lib: &Library, target: TargetArch) -> Option<String> {
    let natives = lib.natives.as_ref()?;
    let os_map = natives.as_object()?;
    let os_key = match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "osx",
        _ => std::env::consts::OS,
    };
    let classifier = os_map.get(os_key)?.as_str()?;
    if classifier.contains("${arch}") {
        let Some(token) = target.legacy_token() else {
            tracing::warn!(
                target: "launcher",
                "Cannot select native classifier '{}' for an unknown target architecture; no native archive will be used",
                classifier
            );
            return None;
        };
        Some(classifier.replace("${arch}", token))
    } else {
        Some(classifier.to_string())
    }
}

/// Legacy test hook: the native classifier for the launcher binary's own
/// architecture. Production code always uses [`native_classifier_for`] with
/// the chosen JVM's architecture.
#[cfg(test)]
pub(crate) fn native_classifier(lib: &Library) -> Option<String> {
    native_classifier_for(lib, TargetArch::current())
}

/// Look up the native artifact for a selected classifier and warn when the
/// metadata advertises a native archive that it does not actually contain.
fn native_classifier_artifact<'a>(
    classifiers: &'a serde_json::Value,
    classifier: &str,
    lib: &Library,
) -> Option<&'a serde_json::Value> {
    let artifact = classifiers.get(classifier);
    if artifact.is_none() {
        tracing::warn!(
            target: "launcher",
            "Native classifier '{}' is missing from metadata for '{}'; no native archive will be used",
            classifier,
            lib.name
        );
    }
    artifact
}

/// Read-only filesystem query used while composing a classpath.
///
/// Injected into `build_classpath_entries` so launch-profile composition can
/// be tested without touching the real disk; production uses
/// [`RealClasspathProbe`].
pub trait ClasspathProbe {
    fn is_file(&self, path: &Path) -> bool;
}

/// Production probe backed by `std::fs`.
pub struct RealClasspathProbe;

impl ClasspathProbe for RealClasspathProbe {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

/// Build the ordered vanilla classpath entries for a specific target
/// architecture. See [`build_classpath_entries`] for validation semantics.
pub(crate) fn build_classpath_entries_for<P: ClasspathProbe + ?Sized>(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    client_jar: &Path,
    probe: &P,
    target: TargetArch,
) -> Result<Vec<PathBuf>> {
    check_natives_resolvable_for(version_info, target)?;
    let mut classpath_entries: Vec<PathBuf> = Vec::new();

    for lib in &version_info.libraries {
        if !should_include_library_for(lib, target) {
            continue;
        }

        if let Some(downloads) = &lib.downloads {
            if let Some(artifact) = &downloads.artifact {
                let lib_path = checked_remote_join(libraries_dir, &artifact.path)?;
                if probe.is_file(&lib_path) {
                    classpath_entries.push(lib_path);
                } else {
                    return Err(LauncherError::Launch(format!(
                        "Required library is missing: {}",
                        lib_path.display()
                    )));
                }
            }
            // Add native classifier JAR (e.g. lwjgl-3.2.1-natives-windows.jar)
            if let Some(classifier) = native_classifier_for(lib, target) {
                if let Some(classifiers) = &downloads.classifiers {
                    if let Some(native_artifact) =
                        native_classifier_artifact(classifiers, &classifier, lib)
                    {
                        if let Some(path) = native_artifact.get("path").and_then(|p| p.as_str()) {
                            let native_path = checked_remote_join(libraries_dir, path)?;
                            if probe.is_file(&native_path) {
                                classpath_entries.push(native_path);
                            } else {
                                return Err(LauncherError::Launch(format!(
                                    "Required native library is missing: {}",
                                    native_path.display()
                                )));
                            }
                        }
                    }
                }
            }
        } else {
            let path = maven_to_path(&lib.name);
            let lib_path = checked_remote_join(libraries_dir, &path)?;
            if probe.is_file(&lib_path) {
                classpath_entries.push(lib_path);
            } else {
                return Err(LauncherError::Launch(format!(
                    "Required library is missing: {}",
                    lib_path.display()
                )));
            }
        }
    }

    classpath_entries.push(client_jar.to_path_buf());

    Ok(classpath_entries)
}

/// Build the ordered vanilla classpath entries from version metadata.
///
/// Paths come from remote metadata, so every join is validated. An unsafe
/// path is a hard error (never silently dropped), and a required library
/// that is missing on disk fails with a clear message instead of letting
/// Java die later with a cryptic `NoClassDefFoundError`.
pub fn build_classpath_entries<P: ClasspathProbe + ?Sized>(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    client_jar: &Path,
    probe: &P,
) -> Result<Vec<PathBuf>> {
    build_classpath_entries_for(
        version_info,
        libraries_dir,
        client_jar,
        probe,
        TargetArch::current(),
    )
}

/// Build the vanilla classpath as a platform-separated string.
///
/// Kept as the string-returning convenience used by tests and callers that do
/// not need the structured entries; `launch::build_launch_profile` uses
/// [`build_classpath_entries`] directly so it can reorder and deduplicate.
pub fn build_classpath(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    client_jar: &Path,
) -> Result<String> {
    build_classpath_for(
        version_info,
        libraries_dir,
        client_jar,
        TargetArch::current(),
    )
}

/// Build the joined classpath for a specific target architecture — the
/// launch-path entry point when the JVM's architecture is already known.
pub fn build_classpath_for(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    client_jar: &Path,
    target: TargetArch,
) -> Result<String> {
    let entries = build_classpath_entries_for(
        version_info,
        libraries_dir,
        client_jar,
        &RealClasspathProbe,
        target,
    )?;
    Ok(join_classpath(&entries))
}

/// Join classpath entries with the platform separator used by the launcher.
pub(crate) fn join_classpath(entries: &[PathBuf]) -> String {
    entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(";")
}

/// Evaluate a single Mojang argument rule entry (`{"rules": [...], "value": ...}`)
/// for a specific target architecture. `has_custom_resolution` is the only
/// feature flag this launcher can enable.
fn argument_rule_allows_for(
    entry: &serde_json::Value,
    has_custom_resolution: bool,
    target: TargetArch,
) -> bool {
    let Some(rules) = entry.get("rules").and_then(|r| r.as_array()) else {
        return true;
    };
    let mut action = "disallow";
    for rule in rules {
        let rule_action = rule
            .get("action")
            .and_then(|a| a.as_str())
            .unwrap_or("disallow");
        let mut matches = true;
        if let Some(os) = rule.get("os") {
            if let Some(name) = os.get("name").and_then(|n| n.as_str()) {
                if name != std::env::consts::OS {
                    matches = false;
                }
            }
            if matches {
                if let Some(arch) = os.get("arch").and_then(|a| a.as_str()) {
                    if !target.matches_mojang(arch) {
                        matches = false;
                    }
                }
            }
        }
        if matches {
            if let Some(features) = rule.get("features").and_then(|f| f.as_object()) {
                for (name, required) in features {
                    let enabled = match name.as_str() {
                        "has_custom_resolution" => has_custom_resolution,
                        _ => false,
                    };
                    if required.as_bool() != Some(enabled) {
                        matches = false;
                        break;
                    }
                }
            }
        }
        if matches {
            action = rule_action;
        }
    }
    action == "allow"
}

/// Expand a `value` field (string or array of strings) into the argument list.
fn expand_argument_value(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(items) => {
            for item in items {
                expand_argument_value(item, out);
            }
        }
        _ => {}
    }
}

/// Evaluate Mojang `arguments` entries for a target architecture: plain
/// strings pass through, objects with `rules`/`value` are evaluated against the
/// target OS/arch/features.
fn evaluate_arguments_for(
    args: &[serde_json::Value],
    has_custom_resolution: bool,
    target: TargetArch,
) -> Vec<String> {
    let mut out = Vec::new();
    for arg in args {
        if let Some(s) = arg.as_str() {
            out.push(s.to_string());
        } else if arg.is_object() && argument_rule_allows_for(arg, has_custom_resolution, target) {
            if let Some(value) = arg.get("value") {
                expand_argument_value(value, &mut out);
            }
        }
    }
    out
}

/// Split legacy `minecraftArguments` respecting double quotes
/// (e.g. `--foo "some value"` stays one token).
fn split_mc_arguments(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => in_quotes = !in_quotes,
            ' ' | '\t' if !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            '\\' if in_quotes => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Extract game arguments from version info for a specific target
/// architecture (handles both old and new format). `has_custom_resolution`
/// enables the manifest's `has_custom_resolution` feature rules so
/// `--width/--height` come from the manifest itself (no duplicate
/// resolution args added by the launcher).
pub fn get_game_arguments_for(
    version_info: &VersionInfo,
    has_custom_resolution: bool,
    target: TargetArch,
) -> Vec<String> {
    if let Some(arguments) = &version_info.arguments {
        evaluate_arguments_for(&arguments.game, has_custom_resolution, target)
    } else if let Some(mc_args) = &version_info.minecraft_arguments {
        split_mc_arguments(mc_args)
    } else {
        Vec::new()
    }
}

/// Extract JVM arguments from version info, with manifest `os.arch` rules
/// evaluated against `target` — the chosen JVM's architecture, not the
/// launcher binary's.
pub fn get_jvm_arguments_for(version_info: &VersionInfo, target: TargetArch) -> Vec<String> {
    if let Some(arguments) = &version_info.arguments {
        evaluate_arguments_for(&arguments.jvm, false, target)
    } else {
        vec![
            "-Djava.library.path=${natives_directory}".to_string(),
            "-Dminecraft.launcher.brand=${launcher_name}".to_string(),
            "-Dminecraft.launcher.version=${launcher_version}".to_string(),
            "-cp".to_string(),
            "${classpath}".to_string(),
        ]
    }
}

/// Collect all files that need to be downloaded for a version for a specific
/// target architecture, including native classifier JARs (e.g. lwjgl natives).
///
/// Every path is validated before joining. Invalid metadata fails the whole
/// collection rather than silently omitting a required file.
pub(crate) fn collect_downloads_for(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    versions_dir: &Path,
    target: TargetArch,
) -> Result<Vec<(String, PathBuf, String, u64)>> {
    collect_downloads_for_impl(version_info, libraries_dir, versions_dir, target, false)
}

/// Full install plan: unlike [`collect_downloads_for`], existing library files
/// are kept in the list. The downloader validates the cache and counts valid
/// cached files as completed work; invalid cached files are re-downloaded.
pub fn collect_download_plan(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    versions_dir: &Path,
) -> Result<Vec<(String, PathBuf, String, u64)>> {
    collect_downloads_for_impl(
        version_info,
        libraries_dir,
        versions_dir,
        TargetArch::current(),
        true,
    )
}

fn collect_downloads_for_impl(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    versions_dir: &Path,
    target: TargetArch,
    include_cached: bool,
) -> Result<Vec<(String, PathBuf, String, u64)>> {
    // Returns: (url, local_path, sha1, size)
    let mut files = Vec::new();

    check_natives_resolvable_for(version_info, target)?;

    // Client JAR — the version id becomes a directory name.
    crate::import::check_safe_file_name(&version_info.id).map_err(|_| {
        LauncherError::Version(format!(
            "Invalid version id in remote metadata: {}",
            version_info.id
        ))
    })?;
    let client_path = versions_dir.join(&version_info.id).join("client.jar");
    if !client_path.starts_with(versions_dir) {
        return Err(LauncherError::Version(format!(
            "Unsafe version id in remote metadata: {}",
            version_info.id
        )));
    }
    files.push((
        version_info.downloads.client.url.clone(),
        client_path,
        version_info.downloads.client.sha1.clone(),
        version_info.downloads.client.size,
    ));

    // Libraries
    for lib in &version_info.libraries {
        if !should_include_library_for(lib, target) {
            continue;
        }

        if let Some(downloads) = &lib.downloads {
            // Main artifact
            if let Some(artifact) = &downloads.artifact {
                let lib_path = checked_remote_join(libraries_dir, &artifact.path)?;
                if include_cached || !lib_path.exists() {
                    files.push((
                        artifact.url.clone(),
                        lib_path,
                        artifact.sha1.clone(),
                        artifact.size,
                    ));
                }
            }
            // Native classifier artifact for the target architecture
            if let Some(classifier) = native_classifier_for(lib, target) {
                if let Some(classifiers) = &downloads.classifiers {
                    if let Some(native_artifact) =
                        native_classifier_artifact(classifiers, &classifier, lib)
                    {
                        if let (Some(url), Some(path), Some(sha1), Some(size)) = (
                            native_artifact.get("url").and_then(|u| u.as_str()),
                            native_artifact.get("path").and_then(|p| p.as_str()),
                            native_artifact.get("sha1").and_then(|s| s.as_str()),
                            native_artifact.get("size").and_then(|s| s.as_u64()),
                        ) {
                            let native_path = checked_remote_join(libraries_dir, path)?;
                            if include_cached || !native_path.exists() {
                                files.push((url.to_string(), native_path, sha1.to_string(), size));
                            }
                        }
                    }
                }
            }
        } else if let Some(url_base) = &lib.url {
            let path = maven_to_path(&lib.name);
            let lib_path = checked_remote_join(libraries_dir, &path)?;
            let url = format!("{}{}", url_base, path);
            // Maven fallback artifacts have no publisher checksum or size, so
            // existence alone is not proof of a usable cache. Keep a file only
            // when its local integrity manifest proves it is still the bytes we
            // downloaded; otherwise it is planned for download/replacement.
            if include_cached
                || !lib_path.exists()
                || !crate::download::verify_integrity_manifest(&lib_path, &url)
            {
                files.push((
                    url,
                    lib_path,
                    String::new(), // no sha1 available
                    0,
                ));
            }
        }
    }

    Ok(files)
}

/// Collect all files that need to be downloaded for a version, including native
/// classifier JARs for the current target architecture.
///
/// Every path is validated before joining. Invalid metadata fails the whole
/// collection rather than silently omitting a required file.
pub fn collect_downloads(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    versions_dir: &Path,
) -> Result<Vec<(String, PathBuf, String, u64)>> {
    collect_downloads_for(
        version_info,
        libraries_dir,
        versions_dir,
        TargetArch::current(),
    )
}

/// Load a saved asset index (e.g. `indexes/legacy.json`) from disk.
///
/// This is the raw loader; use [`load_validated_asset_index`] for every
/// production consumer that is allowed to trust the document.
pub fn load_asset_index(path: &Path) -> Result<AssetIndexData> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| LauncherError::Version(format!("Failed to read asset index: {}", e)))?;

    let index: AssetIndexData = serde_json::from_str(&contents)
        .map_err(|e| LauncherError::Version(format!("Failed to parse asset index: {}", e)))?;

    Ok(index)
}

/// Load an asset index and apply the same structural checks used for newly
/// downloaded publisher bytes. The raw SHA-1/size check remains the caller's
/// responsibility because it depends on the version metadata.
pub fn load_validated_asset_index(path: &Path) -> Result<AssetIndexData> {
    let index = load_asset_index(path)?;
    index.validate_structure()?;
    Ok(index)
}

/// Download any missing native classifier JARs (e.g. LWJGL natives-windows)
/// for the target architecture. Called at launch to self-heal installs that
/// predate native-JAR support. The architecture is the chosen JVM's — never
/// the launcher binary's.
pub async fn ensure_native_libraries_for(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    target: TargetArch,
) -> Result<()> {
    let mut missing: Vec<(String, PathBuf, String)> = Vec::new();
    check_natives_resolvable_for(version_info, target)?;

    for lib in &version_info.libraries {
        if !should_include_library_for(lib, target) {
            continue;
        }
        if let Some(classifier) = native_classifier_for(lib, target) {
            if let Some(downloads) = &lib.downloads {
                if let Some(classifiers) = &downloads.classifiers {
                    if let Some(native_artifact) =
                        native_classifier_artifact(classifiers, &classifier, lib)
                    {
                        if let (Some(url), Some(path), sha1) = (
                            native_artifact.get("url").and_then(|u| u.as_str()),
                            native_artifact.get("path").and_then(|p| p.as_str()),
                            native_artifact
                                .get("sha1")
                                .and_then(|s| s.as_str())
                                .unwrap_or(""),
                        ) {
                            let native_path = checked_remote_join(libraries_dir, path)?;
                            if !native_path.exists() {
                                missing.push((url.to_string(), native_path, sha1.to_string()));
                            }
                        }
                    }
                }
            }
        }
    }

    if missing.is_empty() {
        return Ok(());
    }

    tracing::info!(target: "launcher", "Downloading {} missing native libraries...", missing.len());
    use futures::StreamExt;

    // LWJGL ships several independent classifier JARs. Downloading them
    // sequentially added their round-trips to every cold launch; four at a
    // time keeps the UI responsive without hammering the mirrors.
    let downloads = missing.into_iter().map(|(url, path, sha1)| async move {
        if let Some(parent) = path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        crate::download::download_file(&url, &path, &sha1)
            .await
            .map_err(|e| {
                LauncherError::Version(format!("Failed to download native library {}: {}", url, e))
            })
    });
    let mut downloads = futures::stream::iter(downloads).buffer_unordered(4);
    while let Some(result) = downloads.next().await {
        result?;
    }

    Ok(())
}

/// Manifest of files owned by native extraction. Without it, a file removed
/// from the current native JARs could not be distinguished from a user file.
const NATIVES_MANIFEST: &str = ".voidlauncher-natives.json";

/// Process-wide unique suffix for staging and temporary files. Concurrent
/// launches of the same version may prepare natives at the same time.
fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{}-{}", std::process::id(), n, nanos)
}

fn natives_staging_dir(natives_dir: &Path) -> PathBuf {
    let parent = natives_dir.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".natives-staging-{}", unique_suffix()))
}

/// Serialize the commit phase for one natives directory.
///
/// Staging extraction is caller-private and can stay parallel. The commit
/// phase replaces files, removes stale entries and writes the manifest; those
/// steps are one transaction for a given directory and must not interleave.
/// Different Minecraft versions have different keys and still prepare in
/// parallel. The launcher is a single process (enforced by `single_instance`),
/// so a process-wide map is sufficient; no cross-process file lock is needed.
type NativesCommitLocks = Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>;

fn natives_commit_lock(natives_dir: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<NativesCommitLocks> = OnceLock::new();
    // The directory exists by the time this is called (commit creates it).
    // Canonicalization gives the same key for equivalent paths; fall back to
    // the supplied path when the filesystem cannot resolve it yet.
    let key = std::fs::canonicalize(natives_dir).unwrap_or_else(|_| natives_dir.to_path_buf());
    let locks = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = locks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Weak entries keep the map bounded by operations currently in flight.
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&key).and_then(|lock| lock.upgrade()) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

/// Recognize launcher-owned transitory files (native install temps, manifest
/// temps). An interrupted preparation may leave these behind, so a stale sweep
/// must never consider them launcher-owned garbage to delete.
fn is_launcher_temp_file(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.starts_with('.') && name.ends_with(".tmp") && name.contains(".voidlauncher-")
}

/// Relative paths of every regular file below `root`, sorted for determinism.
fn collect_relative_files(root: &Path) -> Result<Vec<String>> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
        let entries = std::fs::read_dir(dir).map_err(|e| {
            LauncherError::Version(format!(
                "Failed to read natives directory {}: {}",
                dir.display(),
                e
            ))
        })?;
        for entry in entries {
            let entry = entry.map_err(|e| {
                LauncherError::Version(format!(
                    "Failed to read natives directory {}: {}",
                    dir.display(),
                    e
                ))
            })?;
            let path = entry.path();
            let file_type = entry.file_type().map_err(|e| {
                LauncherError::Version(format!(
                    "Failed to inspect native file {}: {}",
                    path.display(),
                    e
                ))
            })?;
            if file_type.is_dir() {
                walk(root, &path, out)?;
            } else if file_type.is_file() {
                let relative = path.strip_prefix(root).map_err(|_| {
                    LauncherError::Version(format!(
                        "Native file {} escaped {}",
                        path.display(),
                        root.display()
                    ))
                })?;
                let relative = relative.to_string_lossy().replace('\\', "/");
                if relative != NATIVES_MANIFEST && !is_launcher_temp_file(&relative) {
                    out.push(relative);
                }
            }
        }
        Ok(())
    }

    let mut files = Vec::new();
    if root.is_dir() {
        walk(root, root, &mut files)?;
    }
    files.sort();
    Ok(files)
}

fn read_natives_manifest(natives_dir: &Path) -> Option<Vec<String>> {
    let raw = std::fs::read_to_string(natives_dir.join(NATIVES_MANIFEST)).ok()?;
    let mut files: Vec<String> = serde_json::from_str(&raw).ok()?;
    files.retain(|file| !file.is_empty() && !crate::download::is_unsafe_archive_path(file));
    Some(files)
}

fn write_natives_manifest(natives_dir: &Path, files: &[String]) -> Result<()> {
    let mut files = files.to_vec();
    files.sort();
    files.dedup();
    let payload = serde_json::to_vec_pretty(&files)?;

    let manifest = natives_dir.join(NATIVES_MANIFEST);
    let temporary = natives_dir.join(format!(".voidlauncher-natives-{}.tmp", unique_suffix()));
    std::fs::write(&temporary, payload).map_err(|e| {
        LauncherError::Version(format!(
            "Failed to write natives manifest {}: {}",
            temporary.display(),
            e
        ))
    })?;
    // The manifest replacement stays atomic. A destination left delete-pending
    // by an interrupted earlier operation is retried briefly by the shared
    // replacement helper.
    replace_file_with_retry(
        &temporary,
        &manifest,
        |e| {
            LauncherError::Version(format!(
                "Failed to replace natives manifest {}: {}",
                manifest.display(),
                e
            ))
        },
        |e| {
            LauncherError::Version(format!(
                "Failed to write natives manifest {}: {}",
                manifest.display(),
                e
            ))
        },
    )
}

/// Extract every required native JAR into a fresh staging directory. Any
/// failure aborts preparation before the live natives directory is touched.
fn extract_natives_into(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    staging: &Path,
    target: TargetArch,
) -> Result<Vec<String>> {
    std::fs::create_dir_all(staging)?;
    let mut extracted = Vec::new();
    check_natives_resolvable_for(version_info, target)?;

    for lib in &version_info.libraries {
        if !should_include_library_for(lib, target) {
            continue;
        }
        let Some(classifier) = native_classifier_for(lib, target) else {
            continue;
        };
        let Some(downloads) = &lib.downloads else {
            continue;
        };
        let Some(classifiers) = &downloads.classifiers else {
            continue;
        };
        let Some(native_artifact) = native_classifier_artifact(classifiers, &classifier, lib)
        else {
            continue;
        };
        let Some(path) = native_artifact.get("path").and_then(|p| p.as_str()) else {
            continue;
        };

        let jar_path = checked_remote_join(libraries_dir, path)?;
        if !jar_path.is_file() {
            return Err(LauncherError::Version(format!(
                "Native library '{}' is missing: {}",
                lib.name,
                jar_path.display()
            )));
        }

        let file = std::fs::File::open(&jar_path).map_err(|e| {
            LauncherError::Version(format!(
                "Failed to open native library '{}' at {}: {}",
                lib.name,
                jar_path.display(),
                e
            ))
        })?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| {
            LauncherError::Version(format!(
                "Native library '{}' at {} is not a valid archive: {}",
                lib.name,
                jar_path.display(),
                e
            ))
        })?;

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| {
                LauncherError::Version(format!(
                    "Failed to read entry {} of native library '{}' at {}: {}",
                    i,
                    lib.name,
                    jar_path.display(),
                    e
                ))
            })?;
            let name = entry.name()?.replace('\\', "/");
            if name.starts_with("META-INF/") || name.ends_with('/') || name == NATIVES_MANIFEST {
                continue;
            }
            // Refuse path traversal: an entry such as "../evil.dll" must not
            // escape the staging/natives directory.
            if crate::download::is_unsafe_archive_path(&name) {
                tracing::warn!(target: "launcher", "Skipping unsafe native entry: {}", name);
                continue;
            }
            let dest = staging.join(&name);
            if !dest.starts_with(staging) {
                continue;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    LauncherError::Version(format!(
                        "Failed to create native directory {}: {}",
                        parent.display(),
                        e
                    ))
                })?;
            }
            let mut output = std::fs::File::create(&dest).map_err(|e| {
                LauncherError::Version(format!(
                    "Failed to write native file {} from native library '{}' at {}: {}",
                    dest.display(),
                    lib.name,
                    jar_path.display(),
                    e
                ))
            })?;
            std::io::copy(&mut entry, &mut output).map_err(|e| {
                LauncherError::Version(format!(
                    "Failed to extract native file {} from native library '{}' at {}: {}",
                    dest.display(),
                    lib.name,
                    jar_path.display(),
                    e
                ))
            })?;
            extracted.push(name);
        }
    }

    Ok(extracted)
}

fn files_equal(left: &Path, right: &Path) -> bool {
    match (std::fs::metadata(left), std::fs::metadata(right)) {
        (Ok(a), Ok(b)) if a.len() == b.len() => match (std::fs::read(left), std::fs::read(right)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        },
        _ => false,
    }
}

/// How many attempts a preflight write-open makes when the destination is
/// transiently delete-pending (for example, after an interrupted earlier
/// replacement). The commit phase itself is serialized per directory, so this
/// is only additional handling for states left by a crash or an external tool.
const PENDING_OPEN_ATTEMPTS: usize = 8;

/// Replace `destination` with `temporary` atomically. Windows cannot rename
/// over an entry that is still delete-pending, so a destination left in that
/// state needs another attempt after the entry settles; a destination that is
/// genuinely locked (a running game) keeps failing every attempt and is
/// reported by `on_locked`, otherwise `on_rename` reports a rename that fails
/// even after the destination was dropped.
fn replace_file_with_retry<FLocked, FRename>(
    temporary: &Path,
    destination: &Path,
    on_locked: FLocked,
    on_rename: FRename,
) -> Result<()>
where
    FLocked: Fn(std::io::Error) -> LauncherError,
    FRename: Fn(std::io::Error) -> LauncherError,
{
    const RENAME_ATTEMPTS: usize = 8;
    for attempt in 0..RENAME_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(attempt as u64));
        }
        match std::fs::rename(temporary, destination) {
            Ok(()) => return Ok(()),
            Err(_) if attempt + 1 < RENAME_ATTEMPTS => continue,
            Err(_) => {}
        }
        // After all retries: drop the destination so the replacement can
        // proceed. A removal failure means the file is not ours to replace.
        if let Err(e) = std::fs::remove_file(destination) {
            if e.kind() != std::io::ErrorKind::NotFound {
                let _ = std::fs::remove_file(temporary);
                return Err(on_locked(e));
            }
        }
        let rename_result = std::fs::rename(temporary, destination);
        let _ = std::fs::remove_file(temporary);
        return match rename_result {
            Ok(()) => Ok(()),
            Err(e) => Err(on_rename(e)),
        };
    }
    unreachable!("the retry loop always returns")
}

/// Move one staged file into place. The destination is removed only after the
/// staged copy exists, so a lock/read-only failure leaves the old file intact
/// and is reported with the path that could not be replaced.
fn install_native_file(source: &Path, destination: &Path) -> Result<()> {
    let temporary = destination.with_file_name(format!(
        ".{}.voidlauncher-{}.tmp",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("native"),
        unique_suffix()
    ));
    std::fs::rename(source, &temporary).map_err(|e| {
        LauncherError::Version(format!(
            "Failed to stage native file {}: {}",
            destination.display(),
            e
        ))
    })?;

    replace_file_with_retry(
        &temporary,
        destination,
        |e| {
            LauncherError::Version(format!(
                "Cannot replace native file {}: {}. Close any running game that uses this version and try again.",
                destination.display(),
                e
            ))
        },
        |e| {
            LauncherError::Version(format!(
                "Failed to install native file {}: {}",
                destination.display(),
                e
            ))
        },
    )
}

fn prune_empty_native_dirs(path: &Path, natives_dir: &Path) {
    let mut current = path.parent();
    while let Some(dir) = current {
        if dir == natives_dir || !dir.starts_with(natives_dir) {
            break;
        }
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}

/// Replace/add desired files, then drop files that the current native JARs no
/// longer ship. Unknown files are only removed when a previous manifest (or,
/// on the first run after an upgrade, the existing directory) owns them.
fn commit_natives(staging: &Path, natives_dir: &Path, desired: &[String]) -> Result<()> {
    std::fs::create_dir_all(natives_dir)?;
    // Every check and mutation below (preflight, installs, stale removal,
    // manifest) must be one atomic transaction per directory. Without this,
    // one preparer can observe another's delete-pending DLL as "exists but is
    // not a regular file", or write a manifest that no longer matches the
    // files that won the race.
    let commit_lock = natives_commit_lock(natives_dir);
    let _commit_guard = commit_lock.lock().map_err(|_| {
        LauncherError::Version(format!(
            "Native preparation lock for {} is poisoned",
            natives_dir.display()
        ))
    })?;

    // Before touching anything, prove that every file we would replace is
    // writable. A DLL loaded by another running instance fails here instead of
    // leaving a half-updated directory.
    for relative in desired {
        let source = staging.join(relative);
        let destination = natives_dir.join(relative);
        if destination.is_file() {
            if files_equal(&source, &destination) {
                continue;
            }
            // A destination left delete-pending by an interrupted earlier
            // replace can fail a write-open transiently. Retry briefly instead
            // of reporting a lock.
            let mut last_denied: Option<std::io::Error> = None;
            let mut writable = false;
            for attempt in 0..PENDING_OPEN_ATTEMPTS {
                if attempt > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(attempt as u64));
                }
                match std::fs::OpenOptions::new().write(true).open(&destination) {
                    Ok(_) => {
                        writable = true;
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        last_denied = Some(e);
                    }
                    Err(e) => {
                        last_denied = Some(e);
                        break;
                    }
                }
            }
            if !writable {
                let e = last_denied.expect("open failed without an error");
                return Err(LauncherError::Version(format!(
                    "Cannot replace native file {}: {}. Close any running game that uses this version and try again.",
                    destination.display(),
                    e
                )));
            }
        } else if destination.exists() {
            return Err(LauncherError::Version(format!(
                "Cannot replace native path {}: it is not a regular file",
                destination.display()
            )));
        }
    }

    for relative in desired {
        let source = staging.join(relative);
        let destination = natives_dir.join(relative);
        if destination.is_file() && files_equal(&source, &destination) {
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        install_native_file(&source, &destination)?;
        tracing::debug!(target: "launcher", "Extracted native: {}", destination.display());
    }

    let previous = match read_natives_manifest(natives_dir) {
        Some(files) => files,
        // No manifest yet (install from an older launcher): the natives
        // directory is launcher-owned, so treat its contents as ours once.
        None => collect_relative_files(natives_dir)?,
    };
    let desired_set: std::collections::HashSet<&str> =
        desired.iter().map(|file| file.as_str()).collect();
    let mut retained = Vec::new();

    for relative in previous {
        if desired_set.contains(relative.as_str())
            || relative.is_empty()
            || relative == NATIVES_MANIFEST
            || is_launcher_temp_file(&relative)
            || crate::download::is_unsafe_archive_path(&relative)
        {
            continue;
        }
        let destination = natives_dir.join(&relative);
        match std::fs::remove_file(&destination) {
            Ok(()) => {
                tracing::debug!(target: "launcher", "Removed stale native: {}", destination.display());
                prune_empty_native_dirs(&destination, natives_dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                // A file still mapped by a running game cannot be deleted.
                // Keep it in the manifest so the next launch retries.
                tracing::warn!(
                    target: "launcher",
                    "Could not remove stale native file {}: {}. It will be retried on the next launch.",
                    destination.display(),
                    e
                );
                retained.push(relative);
            }
        }
    }

    let mut managed = desired.to_vec();
    managed.extend(retained);
    write_natives_manifest(natives_dir, &managed)
}

/// Extract native libraries (DLLs etc.) from the native classifier JARs into
/// the natives directory so they can be found via -Djava.library.path.
/// This mirrors the official launcher behavior and also covers old LWJGL
/// versions that do not load natives from the classpath.
///
/// Extraction happens in a staging directory first: a corrupt archive, a read
/// failure or a locked destination aborts preparation and leaves the live
/// directory untouched. After a successful extraction, files from an older
/// native set are removed, so an outdated DLL can never shadow the current one.
///
/// The classifier path is validated before it is read: a crafted metadata
/// entry must not make the launcher open a file outside `libraries_dir`.
pub fn extract_natives(
    version_info: &VersionInfo,
    libraries_dir: &Path,
    natives_dir: &Path,
    target: TargetArch,
) -> Result<()> {
    let staging = natives_staging_dir(natives_dir);
    let _ = std::fs::remove_dir_all(&staging);

    let result = (|| {
        let mut desired = extract_natives_into(version_info, libraries_dir, &staging, target)?;
        desired.sort();
        desired.dedup();
        commit_natives(&staging, natives_dir, &desired)
    })();

    let _ = std::fs::remove_dir_all(&staging);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natives_commit_lock_is_per_directory_not_global() {
        let root = std::env::temp_dir().join(format!("vl-native-lock-{}", unique_suffix()));
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(&first).expect("create first natives dir");
        std::fs::create_dir_all(&second).expect("create second natives dir");

        let first_a = natives_commit_lock(&first);
        let first_b = natives_commit_lock(&first);
        let second_lock = natives_commit_lock(&second);
        assert!(
            Arc::ptr_eq(&first_a, &first_b),
            "the same natives directory must share one commit lock"
        );
        assert!(
            !Arc::ptr_eq(&first_a, &second_lock),
            "different versions must not share a global native commit lock"
        );

        drop(first_a);
        drop(first_b);
        drop(second_lock);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn library_with_natives(natives: &str) -> Library {
        Library {
            name: "org.lwjgl.lwjgl:lwjgl-platform:2.9.4".to_string(),
            url: None,
            rules: None,
            natives: Some(serde_json::json!({ "windows": natives })),
            downloads: None,
        }
    }

    #[test]
    fn native_classifier_substitutes_arch_per_target() {
        let lib = library_with_natives("natives-windows-${arch}");
        for (target, expected) in [
            (TargetArch::X86, Some("natives-windows-32")),
            (TargetArch::X86_64, Some("natives-windows-64")),
            (TargetArch::Arm64, Some("natives-windows-arm64")),
            (TargetArch::Unknown, None),
        ] {
            assert_eq!(
                native_classifier_for(&lib, target).as_deref(),
                expected,
                "unexpected classifier for {:?}",
                target
            );
        }
    }

    #[test]
    fn native_classifier_plain_windows() {
        let lib = library_with_natives("natives-windows");
        for target in [
            TargetArch::X86,
            TargetArch::X86_64,
            TargetArch::Arm64,
            TargetArch::Unknown,
        ] {
            assert_eq!(
                native_classifier_for(&lib, target).as_deref(),
                Some("natives-windows"),
                "a plain legacy classifier is not architecture-specific ({:?})",
                target
            );
        }
    }

    #[test]
    fn native_classifier_missing_os() {
        let lib = Library {
            name: "org.lwjgl.lwjgl:lwjgl-platform:2.9.4".to_string(),
            url: None,
            rules: None,
            natives: Some(serde_json::json!({ "osx": "natives-osx" })),
            downloads: None,
        };
        assert!(native_classifier(&lib).is_none());
    }

    fn library_named(name: &str) -> Library {
        Library {
            name: name.to_string(),
            url: None,
            rules: None,
            natives: None,
            downloads: None,
        }
    }

    #[test]
    fn native_name_classifier_filters_foreign_architectures() {
        let cases = [
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows",
                TargetArch::X86_64,
                true,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows",
                TargetArch::X86,
                false,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows",
                TargetArch::Arm64,
                false,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows-x86",
                TargetArch::X86,
                true,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows-x86",
                TargetArch::X86_64,
                false,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows-arm64",
                TargetArch::Arm64,
                true,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows-arm64",
                TargetArch::X86_64,
                false,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows-arm64",
                TargetArch::X86,
                false,
            ),
            (
                "org.lwjgl:lwjgl:3.3.1:natives-windows-arm",
                TargetArch::Arm64,
                false,
            ),
            ("org.lwjgl:lwjgl:3.3.1", TargetArch::X86_64, true),
        ];

        for (name, target, expected) in cases {
            assert_eq!(
                should_include_library_for(&library_named(name), target),
                expected,
                "unexpected inclusion for '{}' on {:?}",
                name,
                target
            );
        }
    }

    fn library_with_arch_rule(arch: &str) -> Library {
        Library {
            name: "org.example:arch-specific:1.0".to_string(),
            url: None,
            rules: Some(vec![Rule {
                action: "allow".to_string(),
                os: Some(OsRule {
                    name: Some("windows".to_string()),
                    arch: Some(arch.to_string()),
                }),
            }]),
            natives: None,
            downloads: None,
        }
    }

    #[test]
    fn library_arch_rule_matches_only_the_target_architecture() {
        for (target, expected) in [
            (TargetArch::X86, "x86"),
            (TargetArch::X86_64, "x86_64"),
            (TargetArch::Arm64, "arm64"),
        ] {
            assert!(
                should_include_library_for(&library_with_arch_rule(expected), target),
                "the {} rule must match {:?}",
                expected,
                target
            );
            for other in ["x86", "x86_64", "arm64"] {
                if other != expected {
                    assert!(
                        !should_include_library_for(&library_with_arch_rule(other), target),
                        "the {} rule must not match {:?}",
                        other,
                        target
                    );
                }
            }
        }
        assert!(
            !should_include_library_for(&library_with_arch_rule("x86_64"), TargetArch::Unknown),
            "unknown targets must not match an architecture rule"
        );
    }

    #[test]
    fn argument_arch_rules_match_mojang_tokens() {
        for (target, expected) in [
            (TargetArch::X86, "x86"),
            (TargetArch::X86_64, "x86_64"),
            (TargetArch::Arm64, "arm64"),
        ] {
            let entry = serde_json::json!({
                "rules": [{ "action": "allow", "os": { "name": "windows", "arch": expected } }],
                "value": "-Darch=true"
            });
            assert!(
                argument_rule_allows_for(&entry, false, target),
                "the {} rule must match {:?}",
                expected,
                target
            );
            assert!(
                !argument_rule_allows_for(&entry, false, TargetArch::Unknown),
                "an unknown target must not match the {} rule",
                expected
            );
        }
    }

    struct ExistingFiles(std::collections::HashSet<PathBuf>);

    impl ClasspathProbe for ExistingFiles {
        fn is_file(&self, path: &Path) -> bool {
            self.0.contains(path)
        }
    }

    fn native_artifact_json(name: &str, path: &str) -> serde_json::Value {
        serde_json::json!({
            "name": name,
            "downloads": {
                "artifact": {
                    "path": path,
                    "sha1": "",
                    "size": 1,
                    "url": format!("https://libraries.minecraft.net/{}", path)
                }
            }
        })
    }

    #[test]
    fn classpath_includes_only_the_target_architecture_native_variant() {
        let plain = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar";
        let x86 = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows-x86.jar";
        let arm64 = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows-arm64.jar";
        let vi = version_info_with_libraries(serde_json::json!([
            native_artifact_json(
                "org.lwjgl:lwjgl:3.3.1",
                "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"
            ),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows", plain),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows-x86", x86),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows-arm64", arm64),
        ]));
        let libraries = Path::new("libraries");
        let client = Path::new("versions/1.20.1/client.jar");

        let mut existing = std::collections::HashSet::new();
        for path in [plain, x86, arm64, "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"] {
            existing.insert(libraries.join(path));
        }
        let probe = ExistingFiles(existing);

        let entries =
            build_classpath_entries_for(&vi, libraries, client, &probe, TargetArch::X86_64)
                .expect("classpath");
        assert_eq!(
            entries,
            vec![
                libraries.join("org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"),
                libraries.join(plain),
                client.to_path_buf(),
            ],
            "only the x86_64 native variant may be put on the x64 classpath"
        );

        let entries =
            build_classpath_entries_for(&vi, libraries, client, &probe, TargetArch::Arm64)
                .expect("arm64 classpath");
        assert_eq!(
            entries,
            vec![
                libraries.join("org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"),
                libraries.join(arm64),
                client.to_path_buf(),
            ],
            "only the arm64 native variant may be put on the arm64 classpath"
        );

        let entries = build_classpath_entries_for(&vi, libraries, client, &probe, TargetArch::X86)
            .expect("x86 classpath");
        assert_eq!(
            entries,
            vec![
                libraries.join("org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"),
                libraries.join(x86),
                client.to_path_buf(),
            ],
            "only the x86 native variant may be put on the x86 classpath"
        );
    }

    #[test]
    fn classpath_does_not_fall_back_to_another_native_classifier() {
        let main = "org/example/native/1.0/native-1.0.jar";
        let x64 = "org/example/native/1.0/native-1.0-natives-windows-64.jar";
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "org.example:native:1.0",
            "natives": { "windows": "natives-windows-${arch}" },
            "downloads": {
                "artifact": {
                    "path": main,
                    "sha1": "",
                    "size": 1,
                    "url": format!("https://libraries.minecraft.net/{}", main)
                },
                "classifiers": {
                    "natives-windows-64": {
                        "path": x64,
                        "sha1": "",
                        "size": 1,
                        "url": format!("https://libraries.minecraft.net/{}", x64)
                    }
                }
            }
        }]));
        let libraries = Path::new("libraries");
        let client = Path::new("versions/1.20.1/client.jar");
        let mut existing = std::collections::HashSet::new();
        for path in [main, x64] {
            existing.insert(libraries.join(path));
        }
        let probe = ExistingFiles(existing);

        let entries =
            build_classpath_entries_for(&vi, libraries, client, &probe, TargetArch::Arm64)
                .expect("classpath");
        assert_eq!(
            entries,
            vec![libraries.join(main), client.to_path_buf()],
            "when the arm64 classifier is absent, the x64 archive must not be used"
        );
    }

    #[test]
    fn downloads_skip_foreign_native_architectures() {
        let plain = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar";
        let x86 = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows-x86.jar";
        let arm64 = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows-arm64.jar";
        let vi = version_info_with_libraries(serde_json::json!([
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows", plain),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows-x86", x86),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows-arm64", arm64),
        ]));

        for (target, expected) in [
            (TargetArch::X86, x86),
            (TargetArch::X86_64, plain),
            (TargetArch::Arm64, arm64),
        ] {
            let files =
                collect_downloads_for(&vi, Path::new("libraries"), Path::new("versions"), target)
                    .expect("downloads");
            let names: Vec<String> = files
                .iter()
                .map(|(_, path, _, _)| path.to_string_lossy().to_string())
                .collect();
            assert!(
                names.iter().any(|name| name.ends_with(expected)),
                "the {:?} native archive must be downloaded: {:?}",
                target,
                names
            );
            for foreign in [plain, x86, arm64] {
                if foreign != expected {
                    assert!(
                        !names.iter().any(|name| name.ends_with(foreign)),
                        "the {:?} native archive must not be downloaded for {:?}: {:?}",
                        foreign,
                        target,
                        names
                    );
                }
            }
        }
    }

    fn lib_with_rules(rules: Option<Vec<Rule>>) -> Library {
        Library {
            name: "org.lwjgl:lwjgl:3.2.1".to_string(),
            url: None,
            rules,
            natives: None,
            downloads: None,
        }
    }

    #[test]
    fn library_without_rules_is_included() {
        assert!(should_include_library(&lib_with_rules(None)));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn osx_only_library_is_excluded_on_other_os() {
        // 1.16.x ships LWJGL twice: 3.2.1 (allow:osx only) and 3.2.2
        // (allow + disallow:osx). On Windows the macOS variant must be
        // excluded, otherwise both versions land on the classpath and the
        // mismatched natives crash with EXCEPTION_ACCESS_VIOLATION.
        let rules = Some(vec![Rule {
            action: "allow".to_string(),
            os: Some(OsRule {
                name: Some("osx".to_string()),
                arch: None,
            }),
        }]);
        assert!(!should_include_library(&lib_with_rules(rules)));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn cross_platform_library_is_included_on_non_macos() {
        let rules = Some(vec![
            Rule {
                action: "allow".to_string(),
                os: None,
            },
            Rule {
                action: "disallow".to_string(),
                os: Some(OsRule {
                    name: Some("osx".to_string()),
                    arch: None,
                }),
            },
        ]);
        assert!(should_include_library(&lib_with_rules(rules)));
    }

    #[test]
    fn asset_index_parses_virtual_and_map_flags() {
        let json = r#"{
            "map_to_resources": true,
            "objects": {
                "sound/a.ogg": { "hash": "abc123", "size": 10, "virtual": true },
                "texts/b.txt": { "hash": "def456", "size": 20 }
            }
        }"#;
        let index: AssetIndexData = serde_json::from_str(json).unwrap();
        assert!(index.map_to_resources);
        assert!(index.objects["sound/a.ogg"].is_virtual);
        assert!(!index.objects["texts/b.txt"].is_virtual);
    }

    // Real publisher indexes used to prove that storage and verification use
    // the original bytes, not a re-serialized AssetIndexData.
    const INDEX_112: &[u8] = include_bytes!("versions/testdata/asset-index-1.12.json");
    const INDEX_1201: &[u8] = include_bytes!("versions/testdata/asset-index-1.20.1.json");
    const INDEX_PRE16: &[u8] = include_bytes!("versions/testdata/asset-index-pre-1.6.json");
    const INDEX_1214: &[u8] = include_bytes!("versions/testdata/asset-index-1.21.4.json");
    const INDEX_112_SHA1: &str = "a21e1ded1a24ea1548dd8db0cf30b6acb02655a9";
    const INDEX_1201_SHA1: &str = "7397e41cb1f5b1b9e14bfbd27ba44fc98b75727b";
    const INDEX_PRE16_SHA1: &str = "3d8e55480977e32acd9844e545177e69a52f594b";
    const INDEX_1214_SHA1: &str = "480d8ec8280fe619ae1df49dbe1da6f3a1849c7b";
    use crate::download::tests::{direct_proxy_lock, sha1_hex, spawn_mock, MockSpec};
    use std::sync::atomic::Ordering;

    fn asset_test_dir(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "vl_asset_index_{}_{}",
            label,
            uuid::Uuid::new_v4().simple()
        ))
    }

    #[test]
    fn publisher_asset_index_is_stored_byte_identical() {
        let dir = asset_test_dir("raw");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("1.12.json");
        let index =
            store_asset_index_bytes(&path, INDEX_112, INDEX_112_SHA1, INDEX_112.len() as u64)
                .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_112);
        assert_eq!(
            crate::download::hash_file_sha1(&path).unwrap(),
            INDEX_112_SHA1
        );
        assert!(!index.objects.is_empty());
        // Parsing again must not rewrite the publisher file.
        let before = std::fs::read(&path).unwrap();
        let _ = parse_asset_index_bytes(&before).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_112);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn modern_publisher_asset_index_is_stored_byte_identical() {
        let dir = asset_test_dir("raw_modern");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        store_asset_index_bytes(&path, INDEX_1201, INDEX_1201_SHA1, INDEX_1201.len() as u64)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_1201);
        assert_eq!(
            crate::download::hash_file_sha1(&path).unwrap(),
            INDEX_1201_SHA1
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_normalized_index_is_detected_and_replaced_with_publisher_bytes() {
        let dir = asset_test_dir("migrate");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("1.12.json");
        let parsed = parse_asset_index_bytes(INDEX_112).unwrap();
        let normalized = serde_json::to_vec_pretty(&parsed).unwrap();
        std::fs::write(&path, &normalized).unwrap();
        assert!(
            !crate::download::verify_sha1(&path, INDEX_112_SHA1).unwrap(),
            "the old launcher-normalized representation must not match the publisher SHA-1"
        );
        store_asset_index_bytes(&path, INDEX_112, INDEX_112_SHA1, INDEX_112.len() as u64).unwrap();
        assert!(crate::download::verify_sha1(&path, INDEX_112_SHA1).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_112);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_size_asset_index_corruption_is_detected_by_checksum() {
        let mut corrupt = INDEX_112.to_vec();
        corrupt[1000] ^= 0xff;
        assert_eq!(corrupt.len(), INDEX_112.len());
        assert!(!crate::integrity::HashSpec::sha1(INDEX_112_SHA1)
            .unwrap()
            .verify_bytes(&corrupt));
        let error = validate_asset_index_bytes(&corrupt, INDEX_112_SHA1, INDEX_112.len() as u64)
            .expect_err("same-size corruption must fail the publisher checksum");
        assert!(error.to_string().contains("SHA-1"), "got: {error}");
    }

    #[test]
    fn wrong_publisher_checksum_does_not_replace_the_working_index() {
        let dir = asset_test_dir("wrong_hash");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("1.12.json");
        std::fs::write(&path, b"previous-working-index").unwrap();
        let error = store_asset_index_bytes(
            &path,
            INDEX_112,
            "0000000000000000000000000000000000000000",
            INDEX_112.len() as u64,
        )
        .expect_err("a wrong checksum must fail before publication");
        assert!(error.to_string().contains("SHA-1"), "got: {error}");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"previous-working-index",
            "the old index must stay in place"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_asset_index_is_restored_with_publisher_bytes() {
        let dir = asset_test_dir("missing");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        assert!(!path.exists());
        store_asset_index_bytes(&path, INDEX_1201, INDEX_1201_SHA1, INDEX_1201.len() as u64)
            .unwrap();
        assert!(path.is_file());
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_1201);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_defaults_exist_only_after_deserialization() {
        let parsed = parse_asset_index_bytes(INDEX_112).unwrap();
        assert!(!parsed.map_to_resources);
        assert!(parsed.objects.values().all(|object| !object.is_virtual));
        // The exact publisher bytes do not contain the normalized flags.
        assert!(!INDEX_112
            .windows(12)
            .any(|window| window == b"\"virtual\":"));
    }

    #[tokio::test]
    async fn fetch_asset_index_returns_verified_publisher_bytes() {
        let _proxy = crate::download::tests::direct_proxy_lock().await;
        let server = crate::download::tests::spawn_mock(vec![MockSpec::ok(INDEX_112)]).await;
        let bytes = fetch_asset_index_bytes(&server.url, INDEX_112_SHA1, INDEX_112.len() as u64)
            .await
            .unwrap();
        assert_eq!(bytes, INDEX_112);
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn fetch_asset_index_rejects_wrong_checksum_before_storage() {
        let _proxy = crate::download::tests::direct_proxy_lock().await;
        let server = crate::download::tests::spawn_mock(vec![MockSpec::ok(INDEX_112)]).await;
        let error = fetch_asset_index_bytes(
            &server.url,
            "0000000000000000000000000000000000000000",
            INDEX_112.len() as u64,
        )
        .await
        .expect_err("a mismatching publisher checksum must fail");
        assert!(error.to_string().contains("SHA-1"), "got: {error}");
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn malformed_asset_index_checksum_fails_without_network() {
        let _proxy = crate::download::tests::direct_proxy_lock().await;
        let server = crate::download::tests::spawn_mock(vec![MockSpec::ok(INDEX_112)]).await;
        let error = fetch_asset_index_bytes(&server.url, "not-a-hash", 0)
            .await
            .expect_err("malformed checksum must fail before the request");
        assert!(error.to_string().to_lowercase().contains("sha1"));
        assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    }

    fn tiny_index(name: &str, hash: &str) -> Vec<u8> {
        let mut objects = serde_json::Map::new();
        objects.insert(
            name.to_string(),
            serde_json::json!({ "hash": hash, "size": 1 }),
        );
        serde_json::to_vec(&serde_json::json!({ "objects": objects })).unwrap()
    }

    #[test]
    fn asset_index_structure_rejects_unusable_documents() {
        let hash = "aa".repeat(20);
        let cases: &[(&[u8], &str)] = &[
            (br#"{"objects":{}}"#, "empty objects"),
            (br#"{"objects":[]}"#, "objects has the wrong type"),
            (br#"{"virtual":true}"#, "missing objects"),
            (br#"{"objects":{"a":{"hash":"zz","size":1}}}"#, "bad hash"),
            (
                br#"{"objects":{"a":{"hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":0}}}"#,
                "zero size",
            ),
            (
                br#"{"objects":{"a":{"hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}"#,
                "missing size",
            ),
            (b"not-json", "malformed json"),
        ];
        for (bytes, label) in cases {
            let result =
                parse_asset_index_bytes(bytes).and_then(|index| index.validate_structure());
            assert!(result.is_err(), "{label} must be rejected");
        }

        let valid = tiny_index("minecraft/test.bin", &hash);
        let index = parse_asset_index_bytes(&valid).unwrap();
        index.validate_structure().unwrap();

        // Unknown future fields are tolerated; required fields are not.
        let extra = serde_json::json!({
            "objects": { "minecraft/test.bin": { "hash": hash, "size": 1, "future": true } },
            "map_to_resources": false,
            "future_index_field": "ignored"
        });
        let extra = serde_json::to_vec(&extra).unwrap();
        parse_asset_index_bytes(&extra)
            .unwrap()
            .validate_structure()
            .unwrap();
    }

    #[test]
    fn real_legacy_and_modern_indexes_pass_structural_validation() {
        for (bytes, sha1, label) in [
            (INDEX_PRE16, INDEX_PRE16_SHA1, "pre-1.6"),
            (INDEX_112, INDEX_112_SHA1, "1.12.2"),
            (INDEX_1201, INDEX_1201_SHA1, "1.20.1"),
            (INDEX_1214, INDEX_1214_SHA1, "1.21.4"),
        ] {
            assert_eq!(sha1_hex(bytes), sha1, "{label} fixture publisher SHA-1");
            parse_asset_index_bytes(bytes)
                .unwrap_or_else(|error| panic!("{label}: {error}"))
                .validate_structure()
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    #[test]
    fn structurally_invalid_trusted_index_is_not_loaded_by_the_validated_helper() {
        let dir = asset_test_dir("validated");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        std::fs::write(&path, br#"{"objects":{}}"#).unwrap();
        assert!(
            load_asset_index(&path).is_ok(),
            "raw loader remains available"
        );
        assert!(load_validated_asset_index(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_rejects_invalid_structure_without_replacing_the_old_index() {
        let dir = asset_test_dir("invalid_store");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        std::fs::write(&path, b"previous-working-index").unwrap();
        let empty = br#"{"objects":{}}"#;
        let error = store_asset_index_bytes(&path, empty, &sha1_hex(empty), empty.len() as u64)
            .expect_err("an empty index must be rejected before publication");
        assert!(error.to_string().contains("no objects"), "got: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"previous-working-index");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_unique_publication_cleans_temporary_files() {
        let dir = asset_test_dir("failed_unique");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        std::fs::create_dir_all(&path).unwrap();
        let body = tiny_index("minecraft/test.bin", &"aa".repeat(20));
        let error = store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64)
            .expect_err("a directory at the final path must fail publication");
        assert!(!error.to_string().is_empty());
        assert!(path.is_dir(), "the pre-existing path must not be removed");
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| { !entry.file_name().to_string_lossy().ends_with(".tmp") }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_same_index_publication_is_serialized() {
        let dir = asset_test_dir("concurrent_same");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("1.12.json");
        let (first_inside_tx, first_inside_rx) = std::sync::mpsc::channel();
        let (observed_tx, observed_rx) = std::sync::mpsc::channel();
        let (release_first_tx, release_first_rx) = std::sync::mpsc::channel();
        let (second_inside_tx, second_inside_rx) = std::sync::mpsc::channel();
        let before_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let after_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let state = install_asset_index_test_hooks(
            &path,
            {
                let before_calls = before_calls.clone();
                let observed_tx = std::sync::Mutex::new(observed_tx);
                move |state: &AssetIndexPublishState| {
                    // The first writer must proceed; the second writer checks
                    // that the same per-target mutex is still held before it
                    // calls the production lock.
                    if before_calls.fetch_add(1, Ordering::SeqCst) != 1 {
                        return;
                    }
                    let observation = match state.expected_sha1.try_lock() {
                        Ok(guard) => {
                            drop(guard);
                            "unlocked"
                        }
                        Err(std::sync::TryLockError::WouldBlock) => "locked",
                        Err(std::sync::TryLockError::Poisoned(_)) => "poisoned",
                    };
                    observed_tx.lock().unwrap().send(observation).unwrap();
                }
            },
            {
                let after_calls = after_calls.clone();
                let first_inside_tx = std::sync::Mutex::new(first_inside_tx);
                let second_inside_tx = std::sync::Mutex::new(second_inside_tx);
                let release_first_rx = std::sync::Mutex::new(release_first_rx);
                move |_state: &AssetIndexPublishState| {
                    let call = after_calls.fetch_add(1, Ordering::SeqCst) + 1;
                    if call == 1 {
                        // Hold the production guard while the second writer
                        // attempts publication. Releasing this channel is the
                        // only way the first critical section can finish.
                        first_inside_tx.lock().unwrap().send(()).unwrap();
                        release_first_rx.lock().unwrap().recv().unwrap();
                    } else {
                        second_inside_tx.lock().unwrap().send(()).unwrap();
                    }
                }
            },
        );

        let first_path = path.clone();
        let first = std::thread::spawn(move || {
            store_asset_index_bytes(
                &first_path,
                INDEX_112,
                INDEX_112_SHA1,
                INDEX_112.len() as u64,
            )
            .map(|_| ())
        });
        first_inside_rx
            .recv()
            .expect("the first writer must enter the protected publication section");

        let second_path = path.clone();
        let second = std::thread::spawn(move || {
            store_asset_index_bytes(
                &second_path,
                INDEX_112,
                INDEX_112_SHA1,
                INDEX_112.len() as u64,
            )
            .map(|_| ())
        });
        let observation = observed_rx
            .recv()
            .expect("the second writer must reach the publication lock");
        let entered_before_release = second_inside_rx.try_recv().is_ok();
        release_first_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
        state.clear_test_hooks();

        // If the per-target lock is removed from the production path, the
        // second writer's try_lock succeeds here and the test fails.
        assert_eq!(observation, "locked", "the target lock was not held");
        assert!(
            !entered_before_release,
            "the second publisher entered before the first left the protected section"
        );
        second_inside_rx
            .recv()
            .expect("the second writer must enter after the first releases the lock");
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_112);
        assert_eq!(
            crate::download::hash_file_sha1(&path).unwrap(),
            INDEX_112_SHA1
        );
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| { !entry.file_name().to_string_lossy().ends_with(".tmp") }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_publication_releases_the_target_lock() {
        let dir = asset_test_dir("failed_releases_lock");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        std::fs::create_dir_all(&path).unwrap();
        let body = tiny_index("minecraft/test.bin", &"aa".repeat(20));
        store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64)
            .expect_err("a directory at the final path must fail publication");
        std::fs::remove_dir(&path).unwrap();

        store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64)
            .expect("the failed writer must release the target lock");
        assert_eq!(std::fs::read(&path).unwrap(), body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn panicking_publication_does_not_leave_the_target_lock_poisoned() {
        let dir = asset_test_dir("panic_releases_lock");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        let body = tiny_index("minecraft/test.bin", &"aa".repeat(20));
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let state = install_asset_index_test_hooks(&path, |_| {}, {
            let calls = calls.clone();
            move |_state: &AssetIndexPublishState| {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("injected publication panic");
                }
            }
        });

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64)
        }));
        assert!(result.is_err(), "the injected panic must unwind the writer");
        state.clear_test_hooks();

        store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64)
            .expect("a poisoned target lock must still be recoverable");
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| { !entry.file_name().to_string_lossy().ends_with(".tmp") }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflicting_expected_checksums_are_not_last_writer_wins() {
        let dir = asset_test_dir("conflicting_hashes");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        let first = tiny_index("minecraft/a.bin", &"aa".repeat(20));
        let second = tiny_index("minecraft/b.bin", &"bb".repeat(20));
        store_asset_index_bytes(&path, &first, &sha1_hex(&first), first.len() as u64).unwrap();
        let error =
            store_asset_index_bytes(&path, &second, &sha1_hex(&second), second.len() as u64)
                .expect_err("a different publisher checksum for the same id must fail");
        assert!(error.to_string().contains("Conflicting publisher checksum"));
        assert_eq!(std::fs::read(&path).unwrap(), first);
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| { !entry.file_name().to_string_lossy().ends_with(".tmp") }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verified_index_is_not_replaced_by_an_empty_publisher_checksum() {
        let dir = asset_test_dir("verified_empty_checksum");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        let body = tiny_index("minecraft/test.bin", &"aa".repeat(20));
        store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64).unwrap();
        let error = store_asset_index_bytes(&path, &body, "", body.len() as u64)
            .expect_err("a verified target must not accept an empty expected checksum");
        assert!(
            error.to_string().contains("no publisher checksum"),
            "got: {error}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_conflicting_checksums_have_exactly_one_winner() {
        let dir = asset_test_dir("concurrent_conflict");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("5.json");
        let first = tiny_index("minecraft/a.bin", &"aa".repeat(20));
        let second = tiny_index("minecraft/b.bin", &"bb".repeat(20));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for body in [first.clone(), second.clone()] {
            let path = path.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                store_asset_index_bytes(&path, &body, &sha1_hex(&body), body.len() as u64)
                    .map(|_| ())
            }));
        }
        let results: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
        let stored = std::fs::read(&path).unwrap();
        assert!(stored == first || stored == second);
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| { !entry.file_name().to_string_lossy().ends_with(".tmp") }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_index_size_cap_is_32_mib() {
        assert_eq!(MAX_ASSET_INDEX_BYTES, 32 * 1024 * 1024);
    }

    #[tokio::test]
    async fn asset_index_streaming_accepts_the_boundary_and_rejects_chunked_overflow() {
        let _proxy = direct_proxy_lock().await;
        let server = spawn_mock(vec![MockSpec::chunked(b"1234")]).await;
        let body = fetch_asset_index_bytes_with_limit(&server.url, "", 4, 4)
            .await
            .unwrap();
        assert_eq!(body, b"1234");

        let server = spawn_mock(vec![MockSpec::chunked(b"12345")]).await;
        let error = fetch_asset_index_bytes_with_limit(&server.url, "", 0, 4)
            .await
            .expect_err("chunked body above the cap must fail");
        assert!(
            error.to_string().contains("unreasonably large"),
            "got: {error}"
        );
    }

    #[tokio::test]
    async fn asset_index_streaming_rejects_declared_and_actual_overflow() {
        let _proxy = direct_proxy_lock().await;
        let server = spawn_mock(vec![MockSpec::truncated(b"x", 10)]).await;
        let error = fetch_asset_index_bytes_with_limit(&server.url, "", 0, 4)
            .await
            .expect_err("declared oversized body must fail before reading");
        assert!(
            error.to_string().contains("unreasonably large"),
            "got: {error}"
        );

        let server = spawn_mock(vec![MockSpec::truncated(b"12", 4)]).await;
        let error = fetch_asset_index_bytes_with_limit(&server.url, "", 4, 4)
            .await
            .expect_err("truncated stream must not be accepted");
        assert!(!error.to_string().is_empty());
    }

    #[test]
    fn arguments_strings_pass_through() {
        let args = serde_json::json!([
            "--username",
            "${auth_player_name}",
            "--version",
            "${version_name}"
        ]);
        let out = evaluate_arguments_for(args.as_array().unwrap(), false, TargetArch::X86_64);
        assert_eq!(
            out,
            vec![
                "--username",
                "${auth_player_name}",
                "--version",
                "${version_name}"
            ]
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn arguments_object_os_rules_are_evaluated() {
        // macOS-only arg must be dropped on Windows/Linux
        let args = serde_json::json!([
            "--gameDir", "${game_directory}",
            { "rules": [{ "action": "allow", "os": { "name": "osx" } }], "value": "-XstartOnFirstThread" }
        ]);
        let out = evaluate_arguments_for(args.as_array().unwrap(), false, TargetArch::X86_64);
        assert_eq!(out, vec!["--gameDir", "${game_directory}"]);
    }

    #[test]
    fn arguments_object_value_array_expands() {
        let args = serde_json::json!([
            {
                "rules": [{ "action": "allow", "features": { "has_custom_resolution": true } }],
                "value": ["--width", "${resolution_width}", "--height", "${resolution_height}"]
            }
        ]);
        // Feature disabled → skipped
        let out = evaluate_arguments_for(args.as_array().unwrap(), false, TargetArch::Arm64);
        assert!(out.is_empty());
        // Feature enabled → array expands
        let out = evaluate_arguments_for(args.as_array().unwrap(), true, TargetArch::Arm64);
        assert_eq!(
            out,
            vec![
                "--width",
                "${resolution_width}",
                "--height",
                "${resolution_height}"
            ]
        );
    }

    #[test]
    fn legacy_arguments_split_respects_quotes() {
        let out = split_mc_arguments(r#"--username ${auth_player_name} --demo --foo "some value""#);
        assert_eq!(
            out,
            vec![
                "--username",
                "${auth_player_name}",
                "--demo",
                "--foo",
                "some value"
            ]
        );
    }

    // ── Remote-metadata path validation ─────────────────────────

    fn version_info_with_libraries(libraries: serde_json::Value) -> VersionInfo {
        serde_json::from_value(serde_json::json!({
            "id": "1.20.1",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "libraries": libraries,
            "downloads": {
                "client": {
                    "sha1": "",
                    "size": 0,
                    "url": "https://piston-data.mojang.com/v1/objects/client.jar"
                }
            },
            "assetIndex": {
                "id": "5",
                "sha1": "",
                "size": 0,
                "totalSize": 0,
                "url": "https://piston-meta.mojang.com/v1/packages/5.json"
            },
            "assets": "5"
        }))
        .expect("minimal version info must deserialize")
    }

    #[test]
    fn collect_downloads_rejects_unsafe_client_version_id() {
        let mut vi = version_info_with_libraries(serde_json::json!([]));
        vi.id = "../outside".into();
        let err = collect_downloads(&vi, Path::new("libraries"), Path::new("versions"))
            .expect_err("unsafe version id must fail");
        assert!(err.to_string().contains("version id"), "got: {}", err);
    }

    #[test]
    fn collect_downloads_rejects_unsafe_library_path() {
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "com.example:evil:1.0",
            "downloads": {
                "artifact": {
                    "path": "../../evil.jar",
                    "sha1": "",
                    "size": 1,
                    "url": "https://libraries.minecraft.net/evil.jar"
                }
            }
        }]));
        let err = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::X86_64,
        )
        .expect_err("traversal path must fail");
        assert!(err.to_string().contains("Unsafe path"), "got: {}", err);
    }

    #[test]
    fn collect_downloads_rejects_unsafe_maven_fallback_name() {
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "com.example:..:1.0",
            "url": "https://libraries.minecraft.net/"
        }]));
        let err = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::X86_64,
        )
        .expect_err("traversal in maven name must fail");
        assert!(err.to_string().contains("Unsafe path"), "got: {}", err);
    }

    #[test]
    fn collect_download_plan_includes_valid_cached_libraries() {
        let dir = std::env::temp_dir().join(format!(
            "voidlauncher_download_plan_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let libraries = dir.join("libraries");
        let versions = dir.join("versions");
        let library_rel = "com/example/good/1.0/good-1.0.jar";
        let library_path = libraries.join(library_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        std::fs::create_dir_all(library_path.parent().unwrap()).unwrap();
        std::fs::write(&library_path, b"cached").unwrap();

        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "com.example:good:1.0",
            "downloads": {
                "artifact": {
                    "path": library_rel,
                    "sha1": "",
                    "size": 6,
                    "url": "https://libraries.minecraft.net/good.jar"
                }
            }
        }]));

        let missing = collect_downloads(&vi, &libraries, &versions).unwrap();
        assert_eq!(
            missing.len(),
            1,
            "only the missing client jar is downloaded"
        );
        assert!(missing[0].1.ends_with("client.jar"));

        let plan = collect_download_plan(&vi, &libraries, &versions).unwrap();
        assert_eq!(plan.len(), 2);
        assert!(
            plan.iter().any(|(_, path, _, _)| path == &library_path),
            "cached libraries stay in the full plan"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_downloads_keeps_safe_paths_under_libraries() {
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "com.example:good:1.0",
            "downloads": {
                "artifact": {
                    "path": "com/example/good/1.0/good-1.0.jar",
                    "sha1": "",
                    "size": 1,
                    "url": "https://libraries.minecraft.net/good.jar"
                }
            }
        }]));
        let files = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::X86_64,
        )
        .expect("safe metadata must pass");
        assert_eq!(files.len(), 2, "client jar + one library");
        assert!(files[1].1.starts_with(Path::new("libraries")));
        assert!(files[1].1.ends_with("good-1.0.jar"));
    }

    #[test]
    fn build_classpath_rejects_unsafe_library_path() {
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "com.example:evil:1.0",
            "downloads": {
                "artifact": {
                    "path": "../../../evil.jar",
                    "sha1": "",
                    "size": 1,
                    "url": "https://libraries.minecraft.net/evil.jar"
                }
            }
        }]));
        let err = build_classpath(
            &vi,
            Path::new("libraries"),
            Path::new("versions/1.20.1/client.jar"),
        )
        .expect_err("traversal path must fail");
        assert!(err.to_string().contains("Unsafe path"), "got: {}", err);
    }

    #[test]
    fn build_classpath_fails_when_required_library_is_missing() {
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "com.example:missing:1.0",
            "downloads": {
                "artifact": {
                    "path": "com/example/missing/1.0/missing-1.0.jar",
                    "sha1": "",
                    "size": 1,
                    "url": "https://libraries.minecraft.net/missing.jar"
                }
            }
        }]));
        let err = build_classpath(
            &vi,
            Path::new("libraries"),
            Path::new("versions/1.20.1/client.jar"),
        )
        .expect_err("missing required library must fail");
        assert!(err.to_string().contains("missing"), "got: {}", err);
    }

    // ── Native selection follows the chosen JVM's architecture ──

    #[test]
    fn from_java_arch_maps_every_probed_variant() {
        use crate::java::JavaArch;
        assert_eq!(
            TargetArch::from_java_arch(JavaArch::X86_64),
            TargetArch::X86_64
        );
        assert_eq!(TargetArch::from_java_arch(JavaArch::X86), TargetArch::X86);
        assert_eq!(
            TargetArch::from_java_arch(JavaArch::Arm64),
            TargetArch::Arm64
        );
        assert_eq!(
            TargetArch::from_java_arch(JavaArch::Unknown),
            TargetArch::Unknown,
            "Unknown must stay Unknown — never fall back to the launcher process's arch"
        );
    }

    #[test]
    fn unknown_jvm_architectures_abort_on_arch_specific_natives() {
        // Modern manifest: the architecture is encoded in the artifact name.
        let vi = version_info_with_libraries(serde_json::json!([native_artifact_json(
            "org.lwjgl:lwjgl:3.3.1:natives-windows",
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar"
        )]));
        let err = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::Unknown,
        )
        .expect_err("an unknown JVM arch must not silently pick a native archive");
        assert!(
            err.to_string().contains("architecture"),
            "the error must explain the unknown-arch problem: {}",
            err
        );
        assert!(
            err.to_string().contains(&vi.libraries[0].name),
            "the failing library must be named: {}",
            err
        );
    }

    #[test]
    fn unknown_jvm_architectures_abort_on_legacy_arch_placeholder() {
        // Legacy metadata: `natives-windows-${arch}` with a classifier map.
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "org.lwjgl:lwjgl:3.2.1:natives",
            "natives": { "windows": "natives-windows-${arch}", "osx": "natives-osx" },
            "downloads": {
                "classifiers": {
                    "natives-windows-64": { "path": "org/lwjgl/lwjgl/3.2.1/lwjgl-3.2.1-natives-windows-64.jar", "sha1": "", "size": 1, "url": "u" },
                    "natives-windows-32": { "path": "org/lwjgl/lwjgl/3.2.1/lwjgl-3.2.1-natives-windows-32.jar", "sha1": "", "size": 1, "url": "u" }
                }
            }
        }]));
        let err = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::Unknown,
        )
        .expect_err("${arch} must never resolve for an unknown JVM");
        assert!(err.to_string().contains("architecture"), "got: {}", err);
    }

    #[test]
    fn unknown_jvm_architectures_keep_arch_neutral_legacy_natives() {
        // Pre-1.19 metadata: a plain classifier (no `${arch}`, no arch in the
        // artifact name) is architecture-agnostic and must keep working even
        // when the JVM architecture could not be probed.
        let vi = version_info_with_libraries(serde_json::json!([{
            "name": "org.lwjgl:lwjgl:3.2.1:natives",
            "natives": { "windows": "natives-windows", "osx": "natives-osx" },
            "downloads": {
                "classifiers": {
                    "natives-windows": { "path": "org/lwjgl/lwjgl/3.2.1/lwjgl-3.2.1-natives-windows.jar", "sha1": "", "size": 1, "url": "u" }
                }
            }
        }]));
        let files = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::Unknown,
        )
        .expect("an arch-neutral legacy classifier needs no probe");
        let names: Vec<String> = files
            .iter()
            .map(|(_, path, _, _)| path.to_string_lossy().to_string())
            .collect();
        assert!(
            names
                .iter()
                .any(|n| n.ends_with("lwjgl-3.2.1-natives-windows.jar")),
            "the legacy native archive must still be collected: {:?}",
            names
        );
    }

    #[test]
    fn unknown_jvm_architectures_pass_when_nothing_is_arch_specific() {
        let vi = version_info_with_libraries(serde_json::json!([native_artifact_json(
            "com.example:plain:1.0",
            "com/example/plain/1.0/plain-1.0.jar"
        )]));
        let files = collect_downloads_for(
            &vi,
            Path::new("libraries"),
            Path::new("versions"),
            TargetArch::Unknown,
        )
        .expect("metadata without natives must not care about the JVM arch");
        assert_eq!(files.len(), 2, "client jar + the one plain library");
    }

    #[test]
    fn the_probe_and_the_downloads_agree_on_one_architecture() {
        // Whatever the target, classpath entries and the download list must
        // contain the SAME native archive — one architecture everywhere.
        let plain = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar";
        let arm64 = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows-arm64.jar";
        let vi = version_info_with_libraries(serde_json::json!([
            native_artifact_json(
                "org.lwjgl:lwjgl:3.3.1",
                "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"
            ),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows", plain),
            native_artifact_json("org.lwjgl:lwjgl:3.3.1:natives-windows-arm64", arm64),
        ]));
        let libraries = Path::new("libraries");
        let client = Path::new("versions/1.20.4/client.jar");

        let mut existing = std::collections::HashSet::new();
        for path in ["org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar", plain, arm64] {
            existing.insert(libraries.join(path));
        }
        let probe = ExistingFiles(existing);

        for target in [TargetArch::X86_64, TargetArch::Arm64, TargetArch::X86] {
            let downloads = collect_downloads_for(&vi, libraries, Path::new("versions"), target)
                .expect("downloads");
            let downloaded: Vec<String> = downloads
                .iter()
                .map(|(_, p, _, _)| p.to_string_lossy().to_string())
                .collect();
            let cp = build_classpath_entries_for(&vi, libraries, client, &probe, target)
                .expect("classpath");
            let cp_names: Vec<String> =
                cp.iter().map(|p| p.to_string_lossy().to_string()).collect();

            for suffix in ["natives-windows.jar", "natives-windows-arm64.jar"] {
                let on_cp = cp_names.iter().any(|n| n.ends_with(suffix));
                let in_dl = downloaded.iter().any(|n| n.ends_with(suffix));
                assert_eq!(
                    on_cp, in_dl,
                    "for {:?}, classpath and downloads must agree on {}",
                    target, suffix
                );
            }
            // Exactly one of the two variants must appear when the metadata
            // ships something for this architecture, and (scenario 9) an
            // absent classifier must never be replaced by another arch.
            let native_count = cp_names
                .iter()
                .filter(|n| {
                    n.ends_with("natives-windows.jar") || n.ends_with("natives-windows-arm64.jar")
                })
                .count();
            let expected: Option<&str> = match target {
                TargetArch::X86_64 => Some(plain),
                TargetArch::Arm64 => Some(arm64),
                TargetArch::X86 => None, // no x86 variant in metadata
                TargetArch::Unknown => unreachable!(),
            };
            assert_eq!(
                native_count,
                expected.is_some() as usize,
                "for {:?} the classpath must carry exactly the matching native set: {:?}",
                target,
                cp_names
            );
            if let Some(expected) = expected {
                assert!(
                    cp_names.iter().any(|n| n.ends_with(expected)),
                    "for {:?}, {} must be on the classpath: {:?}",
                    target,
                    expected,
                    cp_names
                );
            }
        }
    }
}

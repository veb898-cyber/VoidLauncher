use crate::config::AppConfig;
use crate::error::{LauncherError, Result};
use crate::instances::Instance;
use crate::java::{
    describe_explicit_rejection, detect_java_installations, resolve_java, JavaChoice,
    JavaInstallation, JavaRequirement,
};
use crate::jvm::{
    build_jvm_args, enforce_memory_flags, strip_gc_selection_flags, strip_heap_sizing_flags,
    strip_removed_jvm_flags, GcPreset,
};
use crate::versions::{get_game_arguments_for, get_jvm_arguments_for, VersionInfo};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Open (create) files to receive a raw byte-for-byte copy of the game
/// process stdout/stderr (crash forensics).
///
/// Returns `None` for a stream when its file cannot be created РІР‚вЂќ the unified
/// session log still receives every line via the pipe readers, so a tee
/// failure must never block the game.
fn open_game_output_files(
    data_dir: &std::path::Path,
    instance_name: &str,
) -> Result<(Option<std::fs::File>, Option<std::fs::File>)> {
    use std::io::Write;

    let game_logs_dir = data_dir.join("logs").join("game");
    std::fs::create_dir_all(&game_logs_dir)
        .map_err(|e| LauncherError::Launch(format!("Failed to create game logs dir: {}", e)))?;

    let now = chrono::Local::now();
    let timestamp = now.format("%Y%m%d_%H%M%S");
    let safe_name = crate::game_logs::sanitize_instance_name(instance_name);
    let base = game_logs_dir.join(format!("{}_{}", safe_name, timestamp));
    let stdout_path = format!("{}.stdout.log", base.display());
    let stderr_path = format!("{}.stderr.log", base.display());

    let open_raw = |path: &str, label: &str| -> Option<std::fs::File> {
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            Ok(f) => Some(f),
            Err(e) => {
                tracing::warn!(target: "launcher", "Raw {} tee unavailable ({}): {}", label, path, e);
                None
            }
        }
    };
    let stdout_file = open_raw(&stdout_path, "stdout");
    let stderr_file = open_raw(&stderr_path, "stderr");

    let header = format!(
        "VoidLauncher game stdout\nInstance: {}\nStarted: {}\n{}\n",
        instance_name,
        now.format("%d/%m/%Y %H:%M:%S"),
        "=".repeat(60),
    );
    if let Some(f) = &stdout_file {
        let mut f = f;
        let _ = writeln!(f, "{}", header);
    }
    if let Some(f) = &stderr_file {
        let mut f = f;
        let _ = writeln!(f, "{}", header);
    }

    tracing::info!(target: "launcher", "Game stdout -> {}, stderr -> {}", stdout_path, stderr_path);
    Ok((stdout_file, stderr_file))
}

/// Account credentials handed to the launched game process.
pub struct LaunchAuth<'a> {
    pub access_token: &'a str,
    pub uuid: &'a str,
    pub username: &'a str,
    /// Minecraft's `--userType`: `msa` for Microsoft, `mojang` for Ely.by,
    /// `legacy` for offline accounts. Passing `msa` for a Yggdrasil/Ely.by
    /// session makes the client choose the wrong user API.
    pub user_type: &'a str,
    /// Ely.by-only in-game skin integration. Prepared by the launcher before
    /// the profile is built; `None` for Microsoft/offline accounts and when
    /// the setting is disabled or the MC version is unsupported.
    pub authlib_injector: Option<&'a crate::authlib_injector::AuthlibInjector>,
}

/// Fully composed Java invocation for one launch: paths resolved, arguments
/// substituted and validated, but no process created yet.
///
/// This is the process-level projection of [`LaunchProfile`]: `args` is the
/// exact Java argv. Tests assert against it, and [`spawn_launch`] executes it.
/// Java selection is injected: the caller passes the already-probed path and
/// major version into the profile.
pub struct LaunchCommand {
    pub java_path: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

const LAUNCHER_NAME: &str = "VoidLauncher";
const ENTRY_JAR_NAME: &str = "VoidLauncherEntry.jar";
const ENTRY_MAIN_CLASS: &str = "voidlauncher.entry.VoidLauncherEntry";
const CLASSPATH_SEPARATOR: &str = ";";

/// Semantic description of one launch: what to start and with which arguments.
///
/// `LaunchProfile` is pure data. It contains no Java executable and no flattened
/// argv РІР‚вЂќ the process layer is [`LaunchCommand`], produced by
/// [`LaunchProfile::to_command`]. Building a profile never writes files; the
/// only filesystem input is the injected [`LaunchFs`] probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchProfile {
    /// Effective main class: the loader's main class or Mojang's `mainClass`.
    /// For vanilla the profile also sets `traits.entry_wrapper`, which routes
    /// the launch through `VoidLauncherEntry.jar`.
    pub main_class: String,
    /// Ordered, deduplicated and validated classpath. The entry JAR is first;
    /// loader libraries precede vanilla ones.
    pub classpath: Vec<PathBuf>,
    pub natives_dir: PathBuf,
    /// JVM arguments without the `-cp` pair and without GC-selection flags
    /// from Mojang/loader metadata. The user's preset and custom args are here.
    pub jvm_args: Vec<String>,
    /// Game arguments with every known placeholder expanded.
    pub game_args: Vec<String>,
    pub traits: LaunchTraits,
}

/// Behavioural flags that are not fully represented by the argument list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaunchTraits {
    /// The loader profile's `game_args` came from a legacy
    /// `minecraftArguments` string and replace the vanilla arguments.
    pub legacy_args: bool,
    /// The manifest's `has_custom_resolution` feature rule was enabled, so
    /// `--width/--height` came from the manifest itself.
    pub has_custom_resolution: bool,
    /// Quick Play join arguments were added (rather than the legacy
    /// `--server/--port` pair).
    pub quick_play: bool,
    /// Launch through `VoidLauncherEntry.jar`; vanilla only.
    pub entry_wrapper: bool,
}

impl LaunchProfile {
    /// Project the profile onto a concrete Java invocation.
    ///
    /// This is the only place that decides how the profile is flattened into
    /// argv: JVM arguments, `-cp <classpath>`, the entry/main class, then game
    /// arguments.
    pub fn to_command(&self, java_path: PathBuf, cwd: PathBuf) -> LaunchCommand {
        let mut args = Vec::with_capacity(self.jvm_args.len() + self.game_args.len() + 4);
        args.extend(self.jvm_args.iter().cloned());
        args.push("-cp".to_string());
        args.push(crate::versions::join_classpath(&self.classpath));
        if self.traits.entry_wrapper {
            args.push(format!("-Dvoidlauncher.mainClass={}", self.main_class));
            args.push(ENTRY_MAIN_CLASS.to_string());
        } else {
            args.push(self.main_class.clone());
        }
        args.extend(self.game_args.iter().cloned());
        LaunchCommand {
            java_path,
            args,
            cwd,
        }
    }
}

/// Read-only filesystem queries the profile builder is allowed to make.
///
/// Writes (entry JAR, natives extraction, directories) happen in
/// [`prepare_launch_files`]. Injecting this probe lets the composition be
/// tested without touching disk.
pub trait LaunchFs: crate::versions::ClasspathProbe {
    /// Does the path exist (file or directory)?
    fn exists(&self, path: &Path) -> bool;
    /// Does a processor-generated SRG JAR for this Minecraft version exist?
    fn has_srg_jar(&self, libraries_dir: &Path, mc_version: &str) -> bool;
}

/// Production [`LaunchFs`] backed by `std::fs`.
pub struct RealLaunchFs;

impl crate::versions::ClasspathProbe for RealLaunchFs {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

impl LaunchFs for RealLaunchFs {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn has_srg_jar(&self, libraries_dir: &Path, mc_version: &str) -> bool {
        // Check if THIS version's processor-generated SRG JAR exists
        // (libraries/net/minecraft/client/<mcp-version>/client-<mcp-version>-srg.jar).
        // The check MUST be scoped to the instance's MC version: old Forge
        // (e.g. 1.8.9) has no processor JARs and still needs client.jar on the
        // classpath, while a global scan would see SRG JARs from other
        // versions (1.14+/1.19+) and wrongly strip client.jar from old ones.
        let client_base = libraries_dir.join("net").join("minecraft").join("client");
        let prefix = format!("client-{}-", mc_version);
        let Ok(entries) = std::fs::read_dir(&client_base) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                // Scan inside version subdirectory
                std::fs::read_dir(&path)
                    .ok()
                    .map(|inner| {
                        inner.flatten().any(|f| {
                            let name = f.file_name().to_string_lossy().to_string();
                            name.starts_with(&prefix) && name.ends_with("-srg.jar")
                        })
                    })
                    .unwrap_or(false)
            } else {
                let name = entry.file_name().to_string_lossy().to_string();
                name.starts_with(&prefix) && name.ends_with("-srg.jar")
            }
        })
    }
}

/// All inputs needed to build a [`LaunchProfile`]. Paths are explicit so the
/// builder does not have to reach into `AppConfig`.
pub struct LaunchProfileRequest<'a> {
    pub instance: &'a Instance,
    pub version_info: &'a VersionInfo,
    pub auth: &'a LaunchAuth<'a>,
    pub server: Option<(&'a str, Option<u16>)>,
    pub session_log_path: Option<&'a str>,
    pub java_major: u32,
    /// Native-selection target: the architecture of the chosen Minecraft JVM
    /// (probed by M3.1), never the launcher binary's own architecture.
    pub target_arch: crate::versions::TargetArch,
    pub versions_dir: &'a Path,
    pub libraries_dir: &'a Path,
    pub assets_dir: &'a Path,
    pub game_dir: &'a Path,
    pub default_memory_mb: u32,
    pub max_memory_mb: u32,
    pub total_ram_mb: u64,
    pub default_gc_preset: &'a str,
    pub default_jvm_args: &'a [String],
}

/// Build the two JVM arguments required by authlib-injector.
///
/// The path is passed as one argv element, so spaces are safe. `=` is not:
/// the JVM treats the first `=` after `-javaagent:` as the options separator.
/// The managed cache path never contains one, but a corrupt/unexpected value
/// must fail loudly instead of silently loading the wrong path.
fn authlib_agent_args(agent: &crate::authlib_injector::AuthlibInjector) -> Result<Vec<String>> {
    let jar = agent
        .jar
        .to_str()
        .ok_or_else(|| LauncherError::Launch("authlib-injector path is not valid UTF-8".into()))?;
    if jar.is_empty() || jar.contains('=') || jar.contains('\n') || jar.contains('\r') {
        return Err(LauncherError::Launch(
            "authlib-injector path contains an unsupported character".into(),
        ));
    }
    if !agent.api_root.starts_with("https://")
        || agent.api_root.contains('=')
        || agent.api_root.chars().any(char::is_whitespace)
    {
        return Err(LauncherError::Launch(
            "authlib-injector API root is invalid".into(),
        ));
    }
    if agent.prefetched_metadata.is_empty()
        || !agent
            .prefetched_metadata
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    {
        return Err(LauncherError::Launch(
            "authlib-injector prefetched metadata is invalid".into(),
        ));
    }

    Ok(vec![
        format!("-javaagent:{jar}={}", agent.api_root),
        format!(
            "-Dauthlibinjector.yggdrasil.prefetched={}",
            agent.prefetched_metadata
        ),
    ])
}

/// Expand every placeholder the launcher knows about.
struct PlaceholderContext<'a> {
    username: &'a str,
    uuid: &'a str,
    access_token: &'a str,
    auth_session: &'a str,
    user_type: &'a str,
    version_name: &'a str,
    version_type: &'a str,
    game_dir: &'a Path,
    assets_dir: &'a Path,
    game_assets_dir: &'a Path,
    assets_index: &'a str,
    resolution_width: &'a str,
    resolution_height: &'a str,
    natives_dir: &'a Path,
    library_dir: &'a Path,
    classpath: &'a str,
}

impl PlaceholderContext<'_> {
    /// Expand every known `${...}` token in one pass over the *template*.
    ///
    /// Substituted values are appended literally and never scanned again: an
    /// instance directory, username or other value containing placeholder-like
    /// text (for example `${auth_access_token}`) must stay data and must not
    /// leak another value into the resulting argument.
    fn expand(&self, arg: &str) -> String {
        let mut out = String::with_capacity(arg.len());
        let mut rest = arg;
        while let Some(start) = rest.find("${") {
            out.push_str(&rest[..start]);
            let token_start = &rest[start..];
            let Some(close) = token_start[2..].find('}') else {
                out.push_str(token_start);
                return out;
            };
            let token_end = 2 + close + 1;
            let token = &token_start[..token_end];
            match token {
                "${auth_player_name}" => out.push_str(self.username),
                "${version_name}" => out.push_str(self.version_name),
                "${game_directory}" => out.push_str(&self.game_dir.to_string_lossy()),
                "${assets_root}" => out.push_str(&self.assets_dir.to_string_lossy()),
                "${game_assets}" => out.push_str(&self.game_assets_dir.to_string_lossy()),
                "${assets_index_name}" => out.push_str(self.assets_index),
                "${auth_uuid}" => out.push_str(self.uuid),
                "${auth_access_token}" => out.push_str(self.access_token),
                "${auth_session}" => out.push_str(self.auth_session),
                "${user_type}" => out.push_str(self.user_type),
                "${version_type}" => out.push_str(self.version_type),
                "${auth_xuid}" => out.push_str("0"),
                "${clientid}" => {}
                "${user_properties}" => out.push_str("{}"),
                "${resolution_width}" => out.push_str(self.resolution_width),
                "${resolution_height}" => out.push_str(self.resolution_height),
                "${natives_directory}" => out.push_str(&self.natives_dir.to_string_lossy()),
                "${library_directory}" => out.push_str(&self.library_dir.to_string_lossy()),
                "${classpath_separator}" => out.push_str(CLASSPATH_SEPARATOR),
                "${classpath}" => out.push_str(self.classpath),
                "${launcher_name}" => out.push_str(LAUNCHER_NAME),
                "${launcher_version}" => out.push_str(LAUNCHER_VERSION),
                // Unknown tokens are left verbatim for `expand_checked` /
                // caller handling; they are never re-interpreted.
                _ => out.push_str(token),
            }
            rest = &token_start[token_end..];
        }
        out.push_str(rest);
        out
    }

    /// Tokens [`Self::expand`] knows how to replace. Kept next to `expand` so
    /// the two lists cannot drift silently; `placeholder_expansion_covers_every_known_token`
    /// exercises every entry through `expand_checked`.
    fn is_known(token: &str) -> bool {
        matches!(
            token,
            "${auth_player_name}"
                | "${version_name}"
                | "${game_directory}"
                | "${assets_root}"
                | "${game_assets}"
                | "${assets_index_name}"
                | "${auth_uuid}"
                | "${auth_access_token}"
                | "${auth_session}"
                | "${user_type}"
                | "${version_type}"
                | "${auth_xuid}"
                | "${clientid}"
                | "${user_properties}"
                | "${resolution_width}"
                | "${resolution_height}"
                | "${natives_directory}"
                | "${library_directory}"
                | "${classpath_separator}"
                | "${classpath}"
                | "${launcher_name}"
                | "${launcher_version}"
        )
    }
}

/// Expand a metadata-provided argument and fail loudly if a placeholder
/// survived.
///
/// A literal `${...}` handed to Java is never useful: it either becomes a
/// bogus property value (KI-5) or silently changes the launch. Real metadata
/// only uses the tokens handled by [`PlaceholderContext`]. User-provided JVM
/// arguments are intentionally not passed through this check РІР‚вЂќ they are the
/// user's responsibility and may legitimately contain `${...}`.
fn expand_checked(arg: &str, placeholders: &PlaceholderContext<'_>, kind: &str) -> Result<String> {
    if let Some(token) = unknown_template_placeholder(arg) {
        return Err(LauncherError::Launch(format!(
            "Unresolved {} placeholder after expansion: {} (in {})",
            kind, token, arg
        )));
    }
    Ok(placeholders.expand(arg))
}

/// Find a `${...}` token in a metadata *template* that the launcher does not
/// know how to replace.
///
/// Only the template is checked. The expanded value may legitimately contain
/// `${...}` when a substituted value (an instance directory, a username, ...)
/// contains it; that text is data, not a placeholder.
fn unknown_template_placeholder(template: &str) -> Option<String> {
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            return Some(rest[start..].to_string());
        };
        let token = &rest[start..start + 2 + end + 1];
        if !PlaceholderContext::is_known(token) {
            return Some(token.to_string());
        }
        rest = &rest[start + 2 + end + 1..];
    }
    None
}

/// Compose a launch profile from pure inputs and an injected FS probe.
///
/// No files are written and no network is touched. The caller is responsible
/// for preparing the entry JAR, natives directory and game directory first
/// (see [`prepare_and_build_launch_profile`]).
pub fn build_launch_profile(
    request: &LaunchProfileRequest<'_>,
    fs: &dyn LaunchFs,
) -> Result<LaunchProfile> {
    let instance = request.instance;
    let version_info = request.version_info;

    // The version id is used as a directory name below and ultimately came
    // from remote metadata РІР‚вЂќ refuse anything that is not a bare name.
    crate::import::check_safe_file_name(&version_info.id)
        .map_err(|_| LauncherError::Launch(format!("Invalid version id: {}", version_info.id)))?;

    let version_dir = request.versions_dir.join(&version_info.id);
    let client_jar = version_dir.join("client.jar");
    let entry_jar = version_dir.join("entry").join(ENTRY_JAR_NAME);
    let natives_dir = version_dir.join("natives");

    if !fs.is_file(&client_jar) {
        return Err(LauncherError::Launch(format!(
            "Client JAR is missing for version {}: {}",
            version_info.id,
            client_jar.display()
        )));
    }
    if !fs.is_file(&entry_jar) {
        return Err(LauncherError::Launch(format!(
            "Launch entry JAR is missing: {}",
            entry_jar.display()
        )));
    }

    // Vanilla classpath (includes client.jar last). Native selection follows
    // the chosen JVM's architecture, not the launcher build's.
    let vanilla_entries = crate::versions::build_classpath_entries_for(
        version_info,
        request.libraries_dir,
        &client_jar,
        fs,
        request.target_arch,
    )?;

    // Collect loader libraries (if any).
    let mut loader_entries: Vec<PathBuf> = Vec::new();
    if let Some(profile) = &instance.loader_profile {
        tracing::info!(target: "launcher", "Mod loader: main_class={}", profile.main_class);
        for lib in &profile.libraries {
            let lib_path = loader_library_path(request.libraries_dir, lib)?;
            if fs.is_file(&lib_path) {
                loader_entries.push(lib_path);
            } else {
                return Err(LauncherError::Launch(format!(
                    "Mod loader library is missing: {} ({})",
                    lib.name,
                    lib_path.display()
                )));
            }
        }
    }

    // NeoForge/Forge profiles override some vanilla libraries with newer
    // versions (e.g. NeoForge 21.x ships asm 9.8 while MC 1.21.4 vanilla
    // carries asm 9.6). Both must not sit on the classpath together: the
    // module system aborts with "Module ... already on the module path but
    // class-path contains it" when the loader's -p modules collide with a
    // different-version JAR on the classpath. Skip any vanilla library
    // whose artifact (group:artifact) is provided by a loader library that
    // actually exists on disk (loader wins РІР‚вЂќ dedup by path couldn't handle
    // the same artifact under different versions).
    let mut skip_vanilla_paths: std::collections::HashSet<PathBuf> =
        std::collections::HashSet::new();
    if let Some(profile) = &instance.loader_profile {
        let loader_artifacts: std::collections::HashSet<String> = profile
            .libraries
            .iter()
            .filter(|lib| {
                crate::import::check_safe_remote_path(&lib.path).is_ok()
                    && fs.exists(&request.libraries_dir.join(&lib.path))
            })
            .filter_map(|lib| artifact_key(&lib.name))
            .collect();
        if !loader_artifacts.is_empty() {
            for lib in &version_info.libraries {
                if !crate::versions::should_include_library_for(lib, request.target_arch) {
                    continue;
                }
                let Some(key) = artifact_key(&lib.name) else {
                    continue;
                };
                if loader_artifacts.contains(&key) {
                    if let Some(artifact) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref())
                    {
                        // Remote metadata path РІР‚вЂќ never let it point outside
                        // the libraries directory, even in the dedup set.
                        if crate::import::check_safe_remote_path(&artifact.path).is_err() {
                            continue;
                        }
                        let path = request.libraries_dir.join(&artifact.path);
                        if fs.exists(&path) {
                            skip_vanilla_paths.insert(path);
                        }
                    }
                }
            }
        }
    }

    // Loader libraries first (highest priority), then vanilla libraries.
    // Deduplicate by exact path after the override filter.
    let mut classpath: Vec<PathBuf> = Vec::new();
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for entry in loader_entries {
        if seen.insert(entry.clone()) {
            classpath.push(entry);
        }
    }
    for entry in vanilla_entries {
        if skip_vanilla_paths.contains(&entry) {
            tracing::debug!(target: "launcher", "Skipping vanilla library overridden by loader: {}", entry.display());
            continue;
        }
        if seen.insert(entry.clone()) {
            classpath.push(entry);
        }
    }

    // For Forge/NeoForge instances, remove vanilla client.jar to avoid JPMS
    // split-package conflict with processor-generated JARs (client-*-srg.jar,
    // forge-*-client.jar). The processor JARs contain the same packages and
    // replace client.jar. They are NOT in the loader profile's library list
    // (they're discovered by MinecraftLocator / the production client
    // provider at runtime), so the presence check is part of the FS probe.
    if matches!(
        instance.loader,
        crate::instances::LoaderType::Forge | crate::instances::LoaderType::NeoForge
    ) && fs.has_srg_jar(request.libraries_dir, &instance.mc_version)
    {
        let before = classpath.len();
        classpath.retain(|entry| entry != &client_jar);
        if classpath.len() < before {
            tracing::debug!(target: "launcher", "Removed vanilla client.jar for Forge (replaced by srg/extra JARs)");
        }
    }

    // VoidLauncherEntry.jar is first: the JVM derives the automatic module
    // from the JAR that contains the main class, and the entry point lives
    // outside the obfuscated client.jar. Vanilla launches route through it;
    // loader launches keep it on the classpath but use the loader main class.
    classpath.insert(0, entry_jar);

    // JVM arguments.
    //   - Memory: instance override > launcher default. Xms == Xmx.
    //   - Preset: instance override > default_gc_preset (safe default).
    //   - Any custom instance.jvm_args are appended AFTER the preset.
    let memory_mb = instance.effective_memory_mb(
        request.default_memory_mb,
        request.max_memory_mb,
        request.total_ram_mb,
    );
    let preset_str = instance.effective_gc_preset(request.default_gc_preset);
    let requested_preset = GcPreset::from_str(preset_str);
    let (mut jvm_args, effective_preset) =
        build_jvm_args(requested_preset, memory_mb, request.java_major);

    // User-provided custom args go AFTER the preset so they can override
    // anything it decided. Instance-level args take priority over the global
    // default. Both are stripped of GC-selection flags: the chosen preset is
    // the single source of truth for which GC the JVM starts with. Heap sizing
    // flags are stripped too: the launcher-computed memory wins.
    let user_args = instance
        .jvm_args
        .as_deref()
        .unwrap_or(request.default_jvm_args);
    for arg in strip_heap_sizing_flags(&strip_gc_selection_flags(user_args)) {
        jvm_args.push(arg);
    }

    let classpath_string = crate::versions::join_classpath(&classpath);

    // 1.6.x and older read flat files straight from --assetsDir, so the
    // launcher points them at the mirrored virtual/legacy tree.
    let game_assets_dir = if version_info.assets == "legacy" {
        request.assets_dir.join("virtual").join("legacy")
    } else {
        request.assets_dir.to_path_buf()
    };

    // Old session format (1.6.x): --session <token>:<uuid>:<username>.
    // "0" is the conventional offline token.
    let auth_session = format!("0:{}:{}", request.auth.uuid, request.auth.username);

    // Resolution: when the instance sets it, the manifest's
    // `has_custom_resolution` feature rule emits --width/--height for versions
    // with structured arguments; for legacy versions the manifest has no
    // resolution placeholders, so they are appended below РІР‚вЂќ but only if the
    // manifest did not already provide them.
    let (res_w, res_h) = match &instance.resolution {
        Some(res) => (res.width.to_string(), res.height.to_string()),
        None => ("1280".to_string(), "720".to_string()),
    };

    let placeholders = PlaceholderContext {
        username: request.auth.username,
        uuid: request.auth.uuid,
        access_token: request.auth.access_token,
        auth_session: &auth_session,
        user_type: request.auth.user_type,
        version_name: &version_info.id,
        version_type: &version_info.version_type,
        game_dir: request.game_dir,
        assets_dir: request.assets_dir,
        game_assets_dir: &game_assets_dir,
        assets_index: &version_info.assets,
        resolution_width: &res_w,
        resolution_height: &res_h,
        natives_dir: &natives_dir,
        library_dir: request.libraries_dir,
        classpath: &classpath_string,
    };

    // Add mod loader JVM args (skip the standalone `-cp` / `${classpath}`
    // pair; the final classpath is added by `to_command`). Loader profiles
    // (Forge/NeoForge in particular) sometimes include their own GC selector,
    // so those are stripped too РІР‚вЂќ the user's chosen preset wins.
    if let Some(profile) = &instance.loader_profile {
        let loader_args = strip_heap_sizing_flags(&strip_gc_selection_flags(&profile.jvm_args));
        let mut i = 0;
        while i < loader_args.len() {
            let raw = &loader_args[i];
            if raw == "-cp" || raw == "${classpath}" {
                i += 1;
                continue;
            }
            let processed = expand_checked(raw, &placeholders, "JVM")?;

            // Diagnostics: log -p value at INFO and check module JARs exist.
            if raw == "-p" && i + 1 < loader_args.len() {
                let modpath = placeholders.expand(&loader_args[i + 1]);
                tracing::info!(target: "launcher", "Module path (-p): {}", modpath);
                for (j, entry) in modpath.split(CLASSPATH_SEPARATOR).enumerate() {
                    let p = std::path::Path::new(entry);
                    if p.exists() {
                        tracing::info!(target: "launcher", "  [{}] EXISTS: {}", j, entry);
                    } else {
                        tracing::warn!(target: "launcher", "  [{}] MISSING: {}", j, entry);
                    }
                }
            }

            jvm_args.push(processed);
            i += 1;
        }
    }

    // JVM arguments from the version manifest (skip the standalone `-cp` /
    // `${classpath}` pair).
    //
    // IMPORTANT: Mojang's 1.20.5+ manifests ship `-XX:+UseG1GC` as the
    // default GC selector. If the user picked a different preset
    // (ZGC, Standard, РІР‚В¦) we MUST drop every GC-selection flag from the
    // upstream args first РІР‚вЂќ otherwise HotSpot aborts with
    // "multiple garbage collectors selected" before the game can start.
    // See `jvm::strip_gc_selection_flags` for the full list.
    let version_jvm_args = get_jvm_arguments_for(version_info, request.target_arch);
    tracing::debug!(target: "launcher", "Version manifest JVM args ({} total):", version_jvm_args.len());
    for a in &version_jvm_args {
        tracing::debug!(target: "launcher", "  raw: {}", a);
    }
    let version_jvm_args = strip_heap_sizing_flags(&strip_gc_selection_flags(&version_jvm_args));
    tracing::debug!(target: "launcher", "After GC/heap strip ({} remaining):", version_jvm_args.len());
    for a in &version_jvm_args {
        tracing::debug!(target: "launcher", "  kept: {}", a);
    }
    for arg in &version_jvm_args {
        if arg == "-cp" || arg == "${classpath}" {
            continue;
        }
        jvm_args.push(expand_checked(arg, &placeholders, "JVM")?);
    }

    // Remove obsolete/invalid-on-this-Java flags from everything assembled
    // above (custom args, loader profile args, version-manifest args):
    // `-XX:+G1UnlockCommercialFeatures` never existed in any Java version
    // (old Forge profiles shipped it incorrectly), and `-XX:[+-]ZGenerational`
    // was removed in Java 23+/24 (JEP 474) where it only prints an
    // "Ignoring option" warning on every launch.
    strip_removed_jvm_flags(&mut jvm_args, request.java_major);

    // The launcher-computed heap is the single source of truth. Every heap
    // sizing flag from user args, the loader profile and the version manifest
    // was removed above; this re-asserts exactly one -Xms/-Xmx pair so no
    // source can enlarge the safe limit behind the user's back. Logging after
    // this step reflects the flags the JVM really receives.
    enforce_memory_flags(&mut jvm_args, memory_mb);
    tracing::info!(target: "launcher", "Memory: Xms=Xmx={}M, preset={:?} (requested {:?})",
              memory_mb, effective_preset, requested_preset);

    // Ely.by in-game skins: authlib-injector is a JVM agent, not a classpath
    // entry and not a mod. It is only present for Ely.by accounts when the
    // launcher prepared a verified JAR and metadata; Microsoft/offline
    // launches keep their argument list unchanged. Prepending keeps the
    // arguments before `-cp` and the main class.
    if let Some(agent) = request.auth.authlib_injector {
        let agent_args = authlib_agent_args(agent)?;
        let mut unique = Vec::with_capacity(agent_args.len());
        for arg in agent_args {
            if !jvm_args.iter().any(|existing| existing == &arg) {
                unique.push(arg);
            }
        }
        jvm_args.splice(0..0, unique);
    }

    // Game arguments.
    //
    // For legacy loaders (MC <= 1.12.2 Forge), the loader profile carries the
    // FULL game argument list in its `minecraftArguments` string РІР‚вЂќ those
    // REPLACE the vanilla args.
    let legacy_full_args = instance
        .loader_profile
        .as_ref()
        .map(|p| p.legacy_args && !p.game_args.is_empty())
        .unwrap_or(false);

    let mut game_args: Vec<String> = Vec::new();
    if !legacy_full_args {
        for arg in get_game_arguments_for(
            version_info,
            instance.resolution.is_some(),
            request.target_arch,
        ) {
            game_args.push(expand_checked(&arg, &placeholders, "game")?);
        }
    } else {
        tracing::info!(target: "launcher", "Using legacy loader game arguments (replaces vanilla)");
    }

    if let Some(profile) = &instance.loader_profile {
        for arg in &profile.game_args {
            game_args.push(expand_checked(arg, &placeholders, "game")?);
        }
    }

    // Add resolution if specified AND not already provided by the manifest
    // (feature rule has_custom_resolution above) or the loader profile.
    if let Some(res) = &instance.resolution {
        if !game_args.iter().any(|a| a == "--width") {
            game_args.push("--width".to_string());
            game_args.push(res.width.to_string());
        }
        if !game_args.iter().any(|a| a == "--height") {
            game_args.push("--height".to_string());
            game_args.push(res.height.to_string());
        }
    }

    // Room auto-join, version-aware. Minecraft РІвЂ°В¤ 1.19.4 still supports the
    // legacy `--server/--port` pair; from 1.20+ (including 26.x and
    // snapshots) the client reads Quick Play arguments instead:
    // `--quickPlayMultiplayer <host>:<port>` plus `--quickPlayPath` РІР‚вЂќ the
    // client writes a machine-readable join-log there on a successful
    // connection, which the launcher uses to confirm the auto-join.
    let mut quick_play = false;
    if let Some((host, Some(port))) = request.server.filter(|(h, _)| !h.trim().is_empty()) {
        let connector = crate::rooms::minecraft_connector::MinecraftConnector::default();
        let mechanism = connector.discovery().join_mechanism(&instance.mc_version);
        if let Some(mut join_args) =
            connector
                .discovery()
                .build_join_args(&instance.mc_version, host.trim(), port)
        {
            if mechanism == Some(crate::rooms::minecraft_connector::JoinMechanism::QuickPlay) {
                quick_play = true;
                // For Quick Play, also hand the client the log file to write
                // so the join can be verified (path derived from the active
                // session).
                if let Some(session_path) = request.session_log_path {
                    join_args.push("--quickPlayPath".to_string());
                    join_args.push(format!("{}.quickplay.json", session_path));
                }
            }
            tracing::info!(target: "launcher", "Room join args for MC {}: {:?}", instance.mc_version, join_args);
            game_args.extend(join_args);
        } else {
            tracing::warn!(target: "launcher", "MC {} has no auto-join mechanism; joining manually", instance.mc_version);
        }
    }

    // Main class selection:
    //   - Vanilla: use the VoidLauncherEntry wrapper to avoid module-system
    //     derivation errors (client.jar has classes in the unnamed package).
    //   - Forge/NeoForge/Fabric: use the loader profile's main class
    //     directly. Its -p (module path) contains the bootstrap JARs and the
    //     real main class lives there РІР‚вЂќ Class.forName from our entry point
    //     would NOT find it because it only searches the classpath.
    let main_class = instance
        .loader_profile
        .as_ref()
        .map(|p| p.main_class.clone())
        .unwrap_or_else(|| version_info.main_class.clone());
    let entry_wrapper = instance.loader_profile.is_none();
    tracing::info!(
        target: "launcher",
        "Main class: {} ({})",
        main_class,
        if entry_wrapper { "vanilla entry wrapper" } else { "loader" }
    );

    Ok(LaunchProfile {
        main_class,
        classpath,
        natives_dir,
        jvm_args,
        game_args,
        traits: LaunchTraits {
            legacy_args: legacy_full_args,
            // The trait describes the manifest feature rule; legacy
            // `minecraftArguments` versions get `--width/--height` appended
            // directly, not through the manifest.
            has_custom_resolution: instance.resolution.is_some()
                && version_info.arguments.is_some(),
            quick_play,
            entry_wrapper,
        },
    })
}

/// Launch-owned files that must exist before the pure profile builder runs.
struct PreparedLaunch {
    game_dir: PathBuf,
}

/// Create directories, the entry JAR and extracted natives. This is the only
/// write side of launch composition; the profile builder itself is pure.
/// Write the generated entry JAR atomically.
///
/// Two instances of the same Minecraft version can launch concurrently and
/// share `versions/<id>/entry`. Writing directly to the final path would let
/// one launch (or the JVM classloader) observe a truncated file. An identical
/// JAR is left alone; otherwise a unique temp file is fully written and then
/// renamed, so readers only ever see the old or the new complete archive.
fn write_entry_jar(entry_dir: &Path, entry_jar: &Path) -> Result<()> {
    let bytes = crate::entry::JAR_BYTES;
    if std::fs::read(entry_jar)
        .map(|existing| existing == bytes)
        .unwrap_or(false)
    {
        return Ok(());
    }
    let tmp = entry_dir.join(format!(
        ".{}.{}.tmp",
        ENTRY_JAR_NAME,
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, bytes)?;
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&tmp) {
            let _ = file.sync_all();
        }
        std::fs::rename(&tmp, entry_jar)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        // A concurrent launch may have published the same bytes first (the
        // rename fails on Windows while another handle is open). Re-read
        // before reporting a failure.
        if std::fs::read(entry_jar)
            .map(|existing| existing == bytes)
            .unwrap_or(false)
        {
            return Ok(());
        }
        return Err(LauncherError::Launch(format!(
            "Failed to write entry JAR {}: {}",
            entry_jar.display(),
            e
        )));
    }
    Ok(())
}

fn prepare_launch_files(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
    target_arch: crate::versions::TargetArch,
) -> Result<PreparedLaunch> {
    // The version id becomes a directory name below and ultimately came from
    // remote metadata РІР‚вЂќ validate it before any write or join.
    crate::import::check_safe_file_name(&version_info.id)
        .map_err(|_| LauncherError::Launch(format!("Invalid version id: {}", version_info.id)))?;

    let version_dir = config.versions_dir().join(&version_info.id);
    let client_jar = version_dir.join("client.jar");

    // Fallback: migrate old {version}.jar to client.jar.
    if !client_jar.exists() {
        let old_jar = version_dir.join(format!("{}.jar", version_info.id));
        if old_jar.exists() {
            std::fs::rename(&old_jar, &client_jar).ok();
        }
    }
    tracing::debug!(target: "launcher", "Client JAR: {:?}", client_jar);

    if !client_jar.is_file() {
        return Err(LauncherError::Launch(format!(
            "Client JAR is missing for version {}: {}",
            version_info.id,
            client_jar.display()
        )));
    }

    // Write VoidLauncherEntry.jar and keep it first on the classpath. Always
    // overwrite to ensure embedded bytes match (an old JAR from a previous
    // build may contain a class without the voidlauncher.entry package).
    let entry_dir = version_dir.join("entry");
    std::fs::create_dir_all(&entry_dir).map_err(|e| {
        LauncherError::Launch(format!(
            "Failed to create entry JAR directory {}: {}",
            entry_dir.display(),
            e
        ))
    })?;
    let entry_jar = entry_dir.join(ENTRY_JAR_NAME);
    write_entry_jar(&entry_dir, &entry_jar)?;
    // Remove old .class file from previous versions (was in the default
    // package and did not work with the package-based main class name).
    let _ = std::fs::remove_file(entry_dir.join("VoidLauncherEntry.class"));

    let natives_dir = version_dir.join("natives");
    std::fs::create_dir_all(&natives_dir)?;

    // Extract native libraries (DLLs) from native classifier JARs into the
    // natives directory, so old LWJGL versions can find them via
    // -Djava.library.path. The native JARs are also on the classpath (added
    // by build_classpath_entries), which covers newer LWJGL.
    crate::versions::extract_natives(
        version_info,
        &config.libraries_dir(),
        &natives_dir,
        target_arch,
    )?;

    let game_dir = instance.minecraft_dir(&config.instances_dir());
    std::fs::create_dir_all(&game_dir)?;

    Ok(PreparedLaunch { game_dir })
}

/// Prepare launch-owned files, then compose the pure launch profile.
///
/// Returns the profile and the game directory (the process working directory).
#[allow(clippy::too_many_arguments)]
pub fn prepare_and_build_launch_profile(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
    auth: &LaunchAuth,
    server: Option<(&str, Option<u16>)>,
    session_log_path: Option<&str>,
    java_major: u32,
    target_arch: crate::versions::TargetArch,
    total_ram_mb: u64,
) -> Result<(LaunchProfile, PathBuf)> {
    let prepared = prepare_launch_files(config, instance, version_info, target_arch)?;

    let versions_dir = config.versions_dir();
    let libraries_dir = config.libraries_dir();
    let assets_dir = config.assets_dir();
    let request = LaunchProfileRequest {
        instance,
        version_info,
        auth,
        server,
        session_log_path,
        java_major,
        target_arch,
        versions_dir: &versions_dir,
        libraries_dir: &libraries_dir,
        assets_dir: &assets_dir,
        game_dir: &prepared.game_dir,
        default_memory_mb: config.default_memory_mb,
        max_memory_mb: config.max_memory_mb,
        total_ram_mb,
        default_gc_preset: &config.default_gc_preset,
        default_jvm_args: &config.default_jvm_args,
    };
    let profile = build_launch_profile(&request, &RealLaunchFs)?;
    Ok((profile, prepared.game_dir))
}

/// Mask credentials in argv before logging it.
///
/// In addition to the dedicated token flags, every occurrence of the actual
/// access token is replaced in every argument, so a value that happened to be
/// embedded in `--gameDir` or another argument can never leak through the log.
fn sanitize_launch_args(args: &[String], access_token: &str) -> Vec<String> {
    const SECRET_VALUE_FLAGS: [&str; 3] = ["--accessToken", "--authAccessToken", "--session"];
    let mut out = Vec::with_capacity(args.len());
    let mut mask_next = false;
    for arg in args {
        if mask_next {
            out.push("***".to_string());
            mask_next = false;
            continue;
        }
        if SECRET_VALUE_FLAGS.contains(&arg.as_str()) {
            out.push(arg.clone());
            mask_next = true;
            continue;
        }
        // Also cover the single-token `--flag=value` form used by some
        // metadata: the flag stays visible, the entire value is masked.
        if let Some(flag) = SECRET_VALUE_FLAGS
            .iter()
            .find(|flag| arg.starts_with(&format!("{flag}=")))
        {
            out.push(format!("{flag}=***"));
            continue;
        }
        let mut safe = arg.clone();
        if !access_token.is_empty() && safe.contains(access_token) {
            safe = safe.replace(access_token, "***");
        }
        out.push(safe);
    }
    out
}

/// Compose the Java command line for an instance.
///
/// Thin wrapper around [`prepare_and_build_launch_profile`] +
/// [`LaunchProfile::to_command`]. Nothing is spawned.
#[allow(clippy::too_many_arguments)]
pub fn build_launch_command(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
    auth: &LaunchAuth,
    server: Option<(&str, Option<u16>)>,
    session_log_path: Option<&str>,
    java_path: PathBuf,
    java_major: u32,
    target_arch: crate::versions::TargetArch,
    total_ram_mb: u64,
) -> Result<LaunchCommand> {
    tracing::info!(target: "launcher", "Building launch command for instance: {}", instance.name);
    tracing::info!(target: "launcher", "MC version: {}", instance.mc_version);
    tracing::info!(target: "launcher", "Username: {}", auth.username);
    tracing::info!(target: "launcher", "Using Java: {:?} (major {})", java_path, java_major);

    let (profile, game_dir) = prepare_and_build_launch_profile(
        config,
        instance,
        version_info,
        auth,
        server,
        session_log_path,
        java_major,
        target_arch,
        total_ram_mb,
    )?;
    Ok(profile.to_command(java_path, game_dir))
}

/// Spawn the already-composed launch profile.
pub fn spawn_launch(
    profile: &LaunchProfile,
    java_path: &Path,
    cwd: &Path,
) -> Result<std::process::Child> {
    let command = profile.to_command(java_path.to_path_buf(), cwd.to_path_buf());
    let mut cmd = Command::new(&command.java_path);
    cmd.args(&command.args)
        .current_dir(&command.cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd.spawn().map_err(|e| {
        let msg = if e.raw_os_error() == Some(740) {
            format!("Java requires administrator privileges. Right-click java.exe РІвЂ вЂ™ Properties РІвЂ вЂ™ Compatibility РІвЂ вЂ™ disable 'Run as admin'. Java path: {}", command.java_path.display())
        } else {
            format!("Failed to launch: {}", e)
        };
        tracing::error!(target: "launcher", "FAILED to spawn Java: {}", msg);
        LauncherError::Launch(msg)
    })?;

    // Логирование PID намеренно оставлено вызывающему: между успешным
    // `spawn` и передачей child под owning guard не должно быть ни одного
    // потенциально panic-опасного действия.
    Ok(child)
}

/// Launch Minecraft for a given instance. `session_log_path` is this run's
/// game-log file (used for the Quick Play join log) РІР‚вЂќ passed explicitly so
/// concurrent launches cannot mix their logs up via a global pointer.
///
/// `prepared_java` is the installation already chosen (and possibly
/// downloaded and re-probed) by the prepare phase; when present it is used
/// verbatim, so prepare and spawn always run the same JVM and its probed
/// architecture drives the native selection. `None` resolves the JVM here.
///
/// У возвращённого child ещё не подключены readers для stdout/stderr.
/// Вызывающий обязан сначала взять процесс под ownership (команда запуска
/// создаёт guard, удерживающий reservation), и только затем вызвать
/// [`attach_output_readers_for_launch`]. Так все потенциально panic-опасные
/// действия после `spawn` остаются вне окна, где процесс ещё без владельца.
#[allow(clippy::too_many_arguments)]
pub fn launch_minecraft(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
    auth: &LaunchAuth,
    server: Option<(&str, Option<u16>)>,
    session_log_path: Option<&str>,
    prepared_java: Option<&crate::java::JavaInstallation>,
    total_ram_mb: u64,
) -> Result<std::process::Child> {
    tracing::info!(target: "launcher", "Starting launch for instance: {}", instance.name);

    // 1. Determine the Java executable РІР‚вЂќ and with it the native-selection
    //    target architecture, taken from the M3.1 probe of that very
    //    executable (never from the launcher binary's build target).
    tracing::info!(target: "launcher", "Detecting Java installation...");
    let java_installation = match prepared_java {
        Some(inst) => {
            tracing::debug!(
                target: "launcher",
                "Using the Java pre-selected by the launch prepare phase: {:?} (arch {:?})",
                inst.path,
                inst.arch
            );
            inst.clone()
        }
        None => resolve_launch_java(config, instance, version_info)?,
    };
    let java_path = java_installation.path.clone();
    tracing::info!(target: "launcher", "Using Java: {:?}", java_path);

    // 2. The major version and architecture come from the same probe that
    //    validated the executable РІР‚вЂќ no second JVM spawn is needed.
    let java_major = java_installation.major_version;
    let target_arch = crate::versions::TargetArch::from_java_arch(java_installation.arch);
    tracing::info!(target: "launcher", "Java major {}: native target {:?}", java_major, target_arch);

    // 3. Prepare launch-owned files, then build the pure profile.
    let (profile, game_dir) = prepare_and_build_launch_profile(
        config,
        instance,
        version_info,
        auth,
        server,
        session_log_path,
        java_major,
        target_arch,
        total_ram_mb,
    )?;
    let command = profile.to_command(java_path.clone(), game_dir.clone());

    // 4. Spawn.
    tracing::debug!(target: "launcher", "Game dir: {:?}", game_dir);
    tracing::debug!(target: "launcher", "argv:");
    let sanitized = sanitize_launch_args(&command.args, auth.access_token);
    for (i, a) in sanitized.iter().enumerate() {
        tracing::info!(target: "launcher", "  [{}] {}", i, a);
    }
    tracing::info!(target: "launcher", "Spawning Java process...");

    // Никаких fallible/panic-опасных действий после успешного `spawn`:
    // вызывающий сразу создаёт owning guard и лишь затем подключает readers.
    spawn_launch(&profile, &java_path, &game_dir)
}

#[cfg(test)]
static TEST_PANIC_DURING_OUTPUT_ATTACH: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn set_test_panic_during_output_attach(value: bool) {
    TEST_PANIC_DURING_OUTPUT_ATTACH.store(value, std::sync::atomic::Ordering::SeqCst);
}

/// Подключает readers stdout/stderr после того, как вызывающий создал
/// owning guard для child. `launch_minecraft` намеренно не делает этого сам:
/// guard должен появиться сразу после `spawn`, до любых fallible действий.
pub(crate) fn attach_output_readers_for_launch(
    config: &AppConfig,
    instance: &Instance,
    session_log_path: Option<&str>,
    child: &mut std::process::Child,
) {
    #[cfg(test)]
    if TEST_PANIC_DURING_OUTPUT_ATTACH.load(std::sync::atomic::Ordering::SeqCst) {
        panic!("injected panic during output attachment");
    }
    // Prism-style unified logging: drain BOTH pipes concurrently and append
    // every line to the current session log as it arrives (interleaved with
    // the launcher's own messages). Raw bytes are also teed to forensic
    // files. Piping is safe here РІР‚вЂќ dedicated reader threads guarantee the
    // OS pipe buffers never fill up and block the game.
    if let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) {
        // Raw tee files are best-effort: if they fail we still stream to the
        // session log (passing None disables only the forensic copy).
        let raw = open_game_output_files(&config.data_dir, &instance.name);
        if let Err(e) = &raw {
            tracing::warn!(target: "launcher", "Raw output tee unavailable: {}", e);
        }
        let (raw_out, raw_err) = raw.unwrap_or((None, None));
        crate::game_logs::attach_output_readers(
            child.id(),
            Box::new(out),
            Box::new(err),
            raw_out,
            raw_err,
            session_log_path.map(|s| s.to_string()),
        );
    }
}

/// Find all available Java installations (system + managed)
pub fn find_all_java_installations(data_dir: &Path) -> Vec<JavaInstallation> {
    let mut installations = detect_java_installations();
    installations.extend(
        crate::java_download::list_managed_java(data_dir)
            .into_iter()
            .map(|m| JavaInstallation {
                path: m.path,
                version: m.version,
                major_version: m.major_version,
                is_64bit: m.is_64bit,
                vendor: m.vendor,
                arch: m.arch,
            }),
    );
    installations
}

/// Turn a selection verdict into the launch executable. An explicit-but-
/// incompatible Java is reported with the long-standing wording instead of
/// being silently replaced by another JVM.
/// Map the unified policy's JavaChoice to the concrete, probed installation.
/// Rejected or missing Java aborts with an actionable message РІР‚вЂќ the launch
/// pipeline never downloads on its own (`ensure_java_for_launch` owns the
/// managed fallback); reaching this arm means no usable 64-bit major exists.
fn java_installation_from_choice(choice: &JavaChoice) -> Result<JavaInstallation> {
    match choice {
        JavaChoice::Explicit { install } | JavaChoice::Selected { install } => Ok(install.clone()),
        JavaChoice::ExplicitRejected { path, source, problem } => Err(LauncherError::Java(
            describe_explicit_rejection(path, source, problem),
        )),
        JavaChoice::UseManaged { major } => Err(LauncherError::Java(format!(
            "No 64-bit Java {} found. Install Java {} or let the launcher download it automatically.",
            major, major
        ))),
        JavaChoice::Unavailable { reason, .. } => Err(LauncherError::Java(reason.clone())),
    }
}

/// Resolve the Java installation for a game launch.
///
/// The unified policy (`java::resolve_java`) performs the whole selection:
/// instance Java, then launcher settings, then detected installations
/// (system + managed). The returned installation carries the probed major
/// version AND architecture РІР‚вЂќ both feed the launch composition (GC fallback
/// and native selection) so no second JVM probe is needed.
pub(crate) fn resolve_launch_java(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
) -> Result<JavaInstallation> {
    // Only the EXACT 64-bit major is acceptable. "Closest newer" is never
    // safe: modern JDKs abort on obfuscated old clients (unnamed-package
    // classes trigger java.lang.module.FindException during boot-layer
    // scanning) РІР‚вЂќ hence `allow_newer: false` for game launches.
    let req = JavaRequirement {
        major: version_info.required_java_major(),
        arch: None,
        require_64bit: true,
        allow_newer: false,
    };

    tracing::info!(target: "launcher", "Auto-detecting Java installations...");
    let installations = find_all_java_installations(&config.data_dir);
    tracing::info!(target: "launcher", "Found {} Java installations", installations.len());
    for (i, inst) in installations.iter().enumerate() {
        tracing::debug!(target: "launcher", "  [{}] {} v{} at {:?}", i, inst.vendor, inst.version, inst.path.display());
    }
    tracing::info!(target: "launcher", "Required Java version: {}", req.major);

    let choice = resolve_java(
        &req,
        instance.java_path.as_deref(),
        config.java_path.as_deref(),
        &installations,
    );
    let install = java_installation_from_choice(&choice)?;
    if let JavaChoice::Selected { install: chosen } = &choice {
        tracing::info!(
            target: "launcher",
            "Selected Java: {} v{} at {:?}",
            chosen.vendor,
            chosen.version,
            chosen.path
        );
    }
    Ok(install)
}

/// Best-effort native target for verify/repair paths: resolve the Java
/// policy the same way a launch would, but never download and never fail.
/// An explicit or selected executable contributes its probed architecture;
/// anything else (auto-detected, managed, missing) yields `Unknown`, which
/// library checks treat leniently РІР‚вЂќ arch-neutral files are still verified,
/// and no guess is made about the game JVM.
pub(crate) fn best_effort_target_arch(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
) -> crate::versions::TargetArch {
    best_effort_target_arch_with_discovery(config, instance, version_info, || {
        find_all_java_installations(&config.data_dir)
    })
}

fn best_effort_target_arch_with_discovery(
    config: &AppConfig,
    instance: &Instance,
    version_info: &VersionInfo,
    discover: impl FnOnce() -> Vec<JavaInstallation>,
) -> crate::versions::TargetArch {
    // Automatic and managed Java selection cannot contribute a trustworthy
    // architecture to Verify. Avoid probing every system JVM just to return
    // Unknown; only inspect candidates when the user explicitly selected one.
    if instance.java_path.is_none() && config.java_path.is_none() {
        return crate::versions::TargetArch::Unknown;
    }
    let req = JavaRequirement {
        major: version_info.required_java_major(),
        arch: None,
        require_64bit: true,
        allow_newer: false,
    };
    let installations = discover();
    match resolve_java(
        &req,
        instance.java_path.as_deref(),
        config.java_path.as_deref(),
        &installations,
    ) {
        JavaChoice::Explicit { install } | JavaChoice::Selected { install } => {
            crate::versions::TargetArch::from_java_arch(install.arch)
        }
        _ => crate::versions::TargetArch::Unknown,
    }
}

/// Resolve a loader-library path from the persisted instance profile.
///
/// Loader metadata decides these relative paths. An unsafe path means the
/// profile was tampered with; fail loudly instead of launching with a
/// silently incomplete (or externally sourced) classpath.
fn loader_library_path(
    libraries_dir: &Path,
    lib: &crate::modloaders::LoaderLibrary,
) -> Result<PathBuf> {
    if crate::import::check_safe_remote_path(&lib.path).is_err() {
        return Err(LauncherError::Launch(format!(
            "Unsafe path in loader library: {} ({})",
            lib.name, lib.path
        )));
    }
    Ok(libraries_dir.join(&lib.path))
}

/// Extract "group:artifact" from a Maven coordinate like
/// "org.ow2.asm:asm:9.8" or "com.google.code.findbugs:jsr305:3.0.2".
fn artifact_key(name: &str) -> Option<String> {
    let mut parts = name.split(':');
    let group = parts.next()?;
    let artifact = parts.next()?;
    if group.is_empty() || artifact.is_empty() {
        return None;
    }
    Some(format!("{}:{}", group, artifact))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_jar_is_written_once_and_replaced_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "vl_entry_jar_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let entry_dir = dir.join("entry");
        std::fs::create_dir_all(&entry_dir).unwrap();
        let entry_jar = entry_dir.join(ENTRY_JAR_NAME);

        write_entry_jar(&entry_dir, &entry_jar).unwrap();
        assert_eq!(std::fs::read(&entry_jar).unwrap(), crate::entry::JAR_BYTES);

        // An identical JAR is not rewritten (another launch may have it open).
        let before = std::fs::metadata(&entry_jar).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_entry_jar(&entry_dir, &entry_jar).unwrap();
        let after = std::fs::metadata(&entry_jar).unwrap().modified().unwrap();
        assert_eq!(before, after);

        // A stale/truncated JAR is replaced with the complete archive.
        std::fs::write(&entry_jar, b"truncated").unwrap();
        write_entry_jar(&entry_dir, &entry_jar).unwrap();
        assert_eq!(std::fs::read(&entry_jar).unwrap(), crate::entry::JAR_BYTES);
        assert!(
            !std::fs::read_dir(&entry_dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .any(|e| e.file_name().to_string_lossy().ends_with(".tmp")),
            "no temp file may survive an atomic publish"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn loader_lib(path: &str) -> crate::modloaders::LoaderLibrary {
        crate::modloaders::LoaderLibrary {
            name: "com.example:evil:1.0".to_string(),
            url: "https://libraries.minecraft.net/".to_string(),
            path: path.to_string(),
            sha1: None,
            sha256: None,
            sha512: None,
            checksum_source: None,
            size: None,
        }
    }

    #[test]
    fn loader_library_path_rejects_traversal() {
        let err = loader_library_path(Path::new("libraries"), &loader_lib("../../evil.jar"))
            .expect_err("traversal path must fail launch");
        assert!(err.to_string().contains("Unsafe path"), "got: {}", err);
    }

    #[test]
    fn loader_library_path_keeps_safe_path_under_libraries() {
        let path = loader_library_path(
            Path::new("libraries"),
            &loader_lib("com/example/evil/1.0/evil-1.0.jar"),
        )
        .expect("safe path must resolve");
        assert!(path.starts_with("libraries"));
    }

    // -------------------------------
    // M3.3.2a: single-executable run
    // -------------------------------

    fn fake_x64(major: u32) -> JavaInstallation {
        JavaInstallation {
            path: PathBuf::from(format!(r"C:\Java\jdk{major}\bin\java.exe")),
            version: format!("{major}.0.0"),
            major_version: major,
            is_64bit: true,
            vendor: "Test".to_string(),
            arch: crate::java::JavaArch::X86_64,
        }
    }

    #[test]
    fn the_prepared_installation_passes_through_with_its_probed_arch() {
        // launch_minecraft uses a prepared JavaInstallation verbatim; the
        // native target must then be the install's own architecture РІР‚вЂќ even
        // when a differently-socialized Java path is configured elsewhere.
        let mut prepared = fake_x64(17);
        prepared.arch = crate::java::JavaArch::Arm64;
        let target = crate::versions::TargetArch::from_java_arch(prepared.arch);
        assert_eq!(
            target,
            crate::versions::TargetArch::Arm64,
            "an ARM64 JVM must drive ARM64 natives, not the launcher build's arch"
        );
    }

    #[test]
    fn prepare_and_spawn_agree_on_one_executable() {
        // The prepare phase resolves through the unified policy...
        let choice = JavaChoice::Selected {
            install: fake_x64(17),
        };
        let (prepared_path, prepared_major) = match crate::java::preparation_from_choice(&choice) {
            Ok(crate::java::JavaPreparation::Ready { install, .. }) => {
                (install.path.clone(), install.major_version)
            }
            other => panic!("expected Ready, got {other:?}"),
        };
        // ...the spawn step maps the very same verdict back to an install.
        let spawn = java_installation_from_choice(&choice).expect("spawn uses the choice");
        assert_eq!(
            prepared_path, spawn.path,
            "prepare and spawn must share the JVM"
        );
        assert_eq!(
            prepared_major, spawn.major_version,
            "prepare and spawn must agree on the probed major"
        );
    }

    #[test]
    fn an_incompatible_explicit_java_is_a_launch_error_without_downloads() {
        let bad = fake_x64(8);
        let choice = JavaChoice::ExplicitRejected {
            path: bad.path.clone(),
            source: crate::java::SOURCE_INSTANCE,
            problem: crate::java::ExplicitJavaProblem::VersionMismatch {
                got: 8,
                got_version: bad.version.clone(),
                want: 17,
            },
        };
        let err = java_installation_from_choice(&choice).expect_err("rejected Java must abort");
        let msg = err.to_string();
        assert!(msg.contains("requires Java 17"), "got: {msg}");
        assert!(msg.contains("Automatic"), "got: {msg}");
        // The prepare phase refuses the very same verdict РІР‚вЂќ a managed
        // download must not be scheduled behind an explicit rejection.
        assert!(crate::java::preparation_from_choice(&choice).is_err());
    }

    #[test]
    fn missing_java_reports_the_runtime_requirement_at_spawn() {
        let err = java_installation_from_choice(&JavaChoice::UseManaged { major: 21 })
            .expect_err("UseManaged must not silently pick nothing at spawn time");
        let msg = err.to_string();
        assert!(msg.contains("No 64-bit Java 21"), "got: {msg}");
    }

    /// In-memory FS probe: proves the profile builder never touches disk.
    struct FakeLaunchFs {
        files: std::collections::HashSet<PathBuf>,
        srg: bool,
    }

    impl crate::versions::ClasspathProbe for FakeLaunchFs {
        fn is_file(&self, path: &Path) -> bool {
            self.files.contains(path)
        }
    }

    impl LaunchFs for FakeLaunchFs {
        fn exists(&self, path: &Path) -> bool {
            self.files.contains(path)
        }

        fn has_srg_jar(&self, _libraries_dir: &Path, _mc_version: &str) -> bool {
            self.srg
        }
    }

    fn synthetic_version(id: &str) -> VersionInfo {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "type": "release",
            "mainClass": "synthetic.Main",
            "arguments": {
                "game": ["--username", "${auth_player_name}"],
                "jvm": ["-cp", "${classpath}"]
            },
            "libraries": [],
            "downloads": { "client": { "sha1": "", "size": 0, "url": "" } },
            "assetIndex": { "id": "1", "sha1": "", "size": 0, "totalSize": 0, "url": "" },
            "assets": "1"
        }))
        .expect("synthetic version JSON")
    }

    #[test]
    fn verify_arch_does_not_probe_system_java_for_automatic_selection() {
        let config = crate::config::AppConfig::default();
        let instance = crate::instances::Instance::new(
            "Automatic Java",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        let version = synthetic_version("1.20.1");

        let target = best_effort_target_arch_with_discovery(&config, &instance, &version, || {
            panic!("automatic Java selection must not probe global installations")
        });

        assert_eq!(target, crate::versions::TargetArch::Unknown);
    }

    #[test]
    fn profile_builder_uses_only_the_injected_probe() {
        let root = std::env::temp_dir().join(format!(
            "voidlauncher-pure-profile-{}-does-not-exist",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);

        let version = synthetic_version("1.20.1");
        let instance = crate::instances::Instance::new(
            "Pure",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        let client_jar = root.join("versions/1.20.1/client.jar");
        let entry_jar = root.join("versions/1.20.1/entry/VoidLauncherEntry.jar");
        let files = [client_jar.clone(), entry_jar.clone()]
            .into_iter()
            .collect();
        let fs = FakeLaunchFs { files, srg: false };
        let auth = LaunchAuth {
            access_token: "token",
            uuid: "uuid",
            username: "Player",
            user_type: "msa",
            authlib_injector: None,
        };
        let default_jvm_args = vec!["-XX:+DisableExplicitGC".to_string()];
        let versions_dir = root.join("versions");
        let libraries_dir = root.join("libraries");
        let assets_dir = root.join("assets");
        let game_dir = root.join("instances/Pure/.minecraft");
        let request = LaunchProfileRequest {
            instance: &instance,
            version_info: &version,
            auth: &auth,
            server: None,
            session_log_path: None,
            java_major: 17,
            target_arch: crate::versions::TargetArch::X86_64,
            versions_dir: &versions_dir,
            libraries_dir: &libraries_dir,
            assets_dir: &assets_dir,
            game_dir: &game_dir,
            default_memory_mb: 4096,
            max_memory_mb: 8192,
            total_ram_mb: 0,
            default_gc_preset: "g1gc",
            default_jvm_args: &default_jvm_args,
        };

        let profile = build_launch_profile(&request, &fs).expect("profile builds");

        assert!(!root.exists(), "builder must not create the fake data dir");
        assert_eq!(profile.classpath, vec![entry_jar, client_jar]);
        assert_eq!(profile.main_class, "synthetic.Main");
        assert!(profile.traits.entry_wrapper);
        assert_eq!(profile.game_args, vec!["--username", "Player"]);
        assert_eq!(
            profile.jvm_args.first().map(String::as_str),
            Some("-Xms4096M")
        );
    }

    #[test]
    fn placeholder_values_are_not_reexpanded_and_secrets_are_redacted() {
        let root = std::env::temp_dir().join(format!(
            "voidlauncher-placeholder-profile-{}-does-not-exist",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let version: VersionInfo = serde_json::from_value(serde_json::json!({
            "id": "1.20.1",
            "type": "release",
            "mainClass": "synthetic.Main",
            "arguments": {
                "game": [
                    "--gameDir", "${game_directory}",
                    "--accessToken", "${auth_access_token}",
                    "--session", "${auth_session}"
                ],
                "jvm": ["-cp", "${classpath}"]
            },
            "libraries": [],
            "downloads": { "client": { "sha1": "", "size": 0, "url": "" } },
            "assetIndex": { "id": "1", "sha1": "", "size": 0, "totalSize": 0, "url": "" },
            "assets": "1"
        }))
        .expect("synthetic version JSON");
        let instance = crate::instances::Instance::new(
            "Pack${auth_access_token}",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        let client_jar = root.join("versions/1.20.1/client.jar");
        let entry_jar = root.join("versions/1.20.1/entry/VoidLauncherEntry.jar");
        let files = [client_jar.clone(), entry_jar.clone()]
            .into_iter()
            .collect();
        let fs = FakeLaunchFs { files, srg: false };
        let secret = "SECRET-ACCESS-TOKEN";
        let auth = LaunchAuth {
            access_token: secret,
            uuid: "uuid",
            username: "Player",
            user_type: "msa",
            authlib_injector: None,
        };
        let default_jvm_args = Vec::new();
        let versions_dir = root.join("versions");
        let libraries_dir = root.join("libraries");
        let assets_dir = root.join("assets");
        let game_dir = root.join("instances/Pack${auth_access_token}/.minecraft");
        let request = LaunchProfileRequest {
            instance: &instance,
            version_info: &version,
            auth: &auth,
            server: None,
            session_log_path: None,
            java_major: 17,
            target_arch: crate::versions::TargetArch::X86_64,
            versions_dir: &versions_dir,
            libraries_dir: &libraries_dir,
            assets_dir: &assets_dir,
            game_dir: &game_dir,
            default_memory_mb: 4096,
            max_memory_mb: 8192,
            total_ram_mb: 0,
            default_gc_preset: "g1gc",
            default_jvm_args: &default_jvm_args,
        };
        let profile = build_launch_profile(&request, &fs).expect("profile builds");
        let game_dir_arg = profile
            .game_args
            .windows(2)
            .find(|pair| pair[0] == "--gameDir")
            .map(|pair| pair[1].clone())
            .expect("--gameDir argument");
        assert!(
            game_dir_arg.ends_with("Pack${auth_access_token}\\.minecraft")
                || game_dir_arg.ends_with("Pack${auth_access_token}/.minecraft"),
            "literal placeholder-like instance name must remain data: {game_dir_arg}"
        );
        assert!(
            !game_dir_arg.contains(secret),
            "access token leaked into --gameDir: {game_dir_arg}"
        );
        let token_arg = profile
            .game_args
            .windows(2)
            .find(|pair| pair[0] == "--accessToken")
            .map(|pair| pair[1].clone())
            .expect("--accessToken argument");
        assert_eq!(token_arg, secret, "the real token argument still expands");

        let args = vec![
            "--gameDir".to_string(),
            format!("C:\\games\\{secret}\\.minecraft"),
            "--accessToken".to_string(),
            secret.to_string(),
            "--session".to_string(),
            format!("token:{secret}:uuid"),
            "--session=0:uuid:Player".to_string(),
            "--accessToken=inline-credential".to_string(),
            "--userProperties".to_string(),
            "{}".to_string(),
        ];
        let logged = sanitize_launch_args(&args, secret);
        assert!(
            logged.iter().all(|a| !a.contains(secret)),
            "all token occurrences must be masked: {logged:?}"
        );
        assert_eq!(logged[1], "C:\\games\\***\\.minecraft");
        assert_eq!(logged[3], "***");
        assert_eq!(logged[5], "***");
        assert_eq!(logged[6], "--session=***");
        assert_eq!(logged[7], "--accessToken=***");
        assert!(!logged.iter().any(|a| a.contains("inline-credential")));
    }

    #[test]
    fn launch_profile_heap_cannot_be_overridden_by_any_argument_source() {
        let root = std::env::temp_dir().join(format!(
            "voidlauncher-heap-guard-{}-does-not-exist",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);

        let version: VersionInfo = serde_json::from_value(serde_json::json!({
            "id": "1.20.1",
            "type": "release",
            "mainClass": "synthetic.Main",
            "arguments": {
                "game": ["--username", "${auth_player_name}"],
                "jvm": [
                    "-cp", "${classpath}",
                    "-Xmx12G",
                    "-XX:MaxHeapSize=12g",
                    "-Dmanifest.arg=1"
                ]
            },
            "libraries": [],
            "downloads": { "client": { "sha1": "", "size": 0, "url": "" } },
            "assetIndex": { "id": "1", "sha1": "", "size": 0, "totalSize": 0, "url": "" },
            "assets": "1"
        }))
        .expect("synthetic version JSON");

        let mut instance = crate::instances::Instance::new(
            "HeapGuard",
            "1.20.1",
            crate::instances::LoaderType::Forge,
            Some("47.2.0".to_string()),
        );
        // Old config: 8 GB instance value on an 8 GB machine (safe ceiling 6 GB).
        instance.memory_mb = Some(8192);
        instance.gc_preset = Some("zgc".into());
        instance.jvm_args = Some(vec![
            "-Xms8192M".into(),
            "-Xmx8192M".into(),
            "-XX:InitialHeapSize=8192m".into(),
            "-XX:MaxRAMPercentage=90".into(),
            "-Duser.arg=1".into(),
        ]);
        instance.loader_profile = Some(crate::modloaders::LoaderProfile {
            main_class: "synthetic.LoaderMain".into(),
            libraries: Vec::new(),
            jvm_args: vec![
                "-Xmx16384M".into(),
                "-XX:MaxHeapSize=16g".into(),
                "-Dloader.arg=1".into(),
            ],
            game_args: Vec::new(),
            legacy_args: false,
        });

        let client_jar = root.join("versions/1.20.1/client.jar");
        let entry_jar = root.join("versions/1.20.1/entry/VoidLauncherEntry.jar");
        let files = [client_jar, entry_jar].into_iter().collect();
        let fs = FakeLaunchFs { files, srg: false };
        let auth = LaunchAuth {
            access_token: "token",
            uuid: "uuid",
            username: "Player",
            user_type: "msa",
            authlib_injector: None,
        };
        let default_jvm_args = vec!["-XX:+DisableExplicitGC".to_string()];
        let versions_dir = root.join("versions");
        let libraries_dir = root.join("libraries");
        let assets_dir = root.join("assets");
        let game_dir = root.join("instances/HeapGuard/.minecraft");
        let request = LaunchProfileRequest {
            instance: &instance,
            version_info: &version,
            auth: &auth,
            server: None,
            session_log_path: None,
            java_major: 21,
            target_arch: crate::versions::TargetArch::X86_64,
            versions_dir: &versions_dir,
            libraries_dir: &libraries_dir,
            assets_dir: &assets_dir,
            game_dir: &game_dir,
            default_memory_mb: 8192,
            max_memory_mb: 8192,
            total_ram_mb: 8 * 1024,
            default_gc_preset: "g1gc",
            default_jvm_args: &default_jvm_args,
        };

        let profile = build_launch_profile(&request, &fs).expect("profile builds");

        // Exactly one authoritative heap pair, using the safe 6 GB ceiling,
        // regardless of user/loader/manifest flags that asked for more.
        let heap_flags: Vec<String> = profile
            .jvm_args
            .iter()
            .filter(|arg| {
                let lower = arg.to_ascii_lowercase();
                lower.starts_with("-xms")
                    || lower.starts_with("-xmx")
                    || lower.starts_with("-xx:maxheapsize")
                    || lower.starts_with("-xx:initialheapsize")
                    || lower.starts_with("-xx:softmaxheapsize")
                    || lower.starts_with("-xx:maxram")
            })
            .cloned()
            .collect();
        assert_eq!(
            heap_flags,
            vec!["-Xms6144M".to_string(), "-Xmx6144M".to_string()],
            "unexpected heap flags: {:?}",
            profile.jvm_args
        );

        // ZGC needs 8 GB, so the same capped 6144 MB makes the GC decision
        // fall back consistently with the flags the JVM actually receives.
        assert!(profile.jvm_args.iter().any(|arg| arg == "-XX:+UseG1GC"));
        assert!(!profile.jvm_args.iter().any(|arg| arg == "-XX:+UseZGC"));

        // Unrelated custom args survive.
        for expected in ["-Duser.arg=1", "-Dloader.arg=1", "-Dmanifest.arg=1"] {
            assert!(
                profile.jvm_args.iter().any(|arg| arg == expected),
                "missing {expected} in {:?}",
                profile.jvm_args
            );
        }
    }

    #[test]
    fn profile_builder_reports_missing_client_jar_through_the_probe() {
        let version = synthetic_version("1.20.1");
        let instance = crate::instances::Instance::new(
            "Pure",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        let fs = FakeLaunchFs {
            files: std::collections::HashSet::new(),
            srg: false,
        };
        let auth = LaunchAuth {
            access_token: "token",
            uuid: "uuid",
            username: "Player",
            user_type: "msa",
            authlib_injector: None,
        };
        let default_jvm_args = Vec::new();
        let root = PathBuf::from("missing");
        let request = LaunchProfileRequest {
            instance: &instance,
            version_info: &version,
            auth: &auth,
            server: None,
            session_log_path: None,
            java_major: 17,
            target_arch: crate::versions::TargetArch::X86_64,
            versions_dir: &root,
            libraries_dir: &root,
            assets_dir: &root,
            game_dir: &root,
            default_memory_mb: 4096,
            max_memory_mb: 8192,
            total_ram_mb: 0,
            default_gc_preset: "g1gc",
            default_jvm_args: &default_jvm_args,
        };

        let err = build_launch_profile(&request, &fs).expect_err("client jar missing");
        assert!(
            err.to_string().contains("Client JAR is missing"),
            "got: {}",
            err
        );
    }

    /// An ARM64 game JVM (probed by M3.1) must drive ARM64 native selection
    /// even when the launcher binary itself is built as x64. The profile
    /// request carries the JVM's architecture, so a foreign native bundle
    /// must never reach the classpath РІР‚вЂќ and the probed major feeds the JVM
    /// args exactly like a real probe would.
    #[test]
    fn native_selection_uses_the_game_jvm_architecture_not_the_launcher_build() {
        let root =
            std::env::temp_dir().join(format!("voidlauncher-archtest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let plain = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar";
        let arm64 = "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows-arm64.jar";
        let version: VersionInfo = serde_json::from_value(serde_json::json!({
            "id": "1.20.4",
            "type": "release",
            "mainClass": "synthetic.Main",
            "arguments": {
                "game": ["--username", "${auth_player_name}"],
                "jvm": ["-cp", "${classpath}"]
            },
            "libraries": [
                {
                    "name": "org.lwjgl:lwjgl:3.3.1",
                    "downloads": { "artifact": {
                        "path": "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar",
                        "sha1": "", "size": 1, "url": "u"
                    }}
                },
                {
                    "name": "org.lwjgl:lwjgl:3.3.1:natives-windows",
                    "downloads": { "artifact": { "path": plain, "sha1": "", "size": 1, "url": "u" } }
                },
                {
                    "name": "org.lwjgl:lwjgl:3.3.1:natives-windows-arm64",
                    "downloads": { "artifact": { "path": arm64, "sha1": "", "size": 1, "url": "u" } }
                }
            ],
            "downloads": { "client": { "sha1": "", "size": 0, "url": "" } },
            "assetIndex": { "id": "1", "sha1": "", "size": 0, "totalSize": 0, "url": "" },
            "assets": "1"
        }))
        .expect("synthetic arm64 version JSON");

        let instance = crate::instances::Instance::new(
            "Arch",
            "1.20.4",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        let libraries_dir = root.join("libraries");
        let versions_dir = root.join("versions");
        let client_jar = versions_dir.join("1.20.4/client.jar");
        let entry_jar = versions_dir.join("1.20.4/entry/VoidLauncherEntry.jar");

        // Every candidate file exists on disk, so the ONLY filter at work is
        // the requested target architecture.
        let mut files = std::collections::HashSet::new();
        for path in [client_jar.clone(), entry_jar.clone()] {
            files.insert(path);
        }
        for rel in ["org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar", plain, arm64] {
            files.insert(libraries_dir.join(rel));
        }
        let fs = FakeLaunchFs { files, srg: false };
        let auth = LaunchAuth {
            access_token: "token",
            uuid: "uuid",
            username: "Player",
            user_type: "msa",
            authlib_injector: None,
        };
        let default_jvm_args = vec![];

        for (java_arch, expected, foreign) in [
            (crate::java::JavaArch::Arm64, arm64, plain),
            (crate::java::JavaArch::X86_64, plain, arm64),
        ] {
            let java = crate::java::JavaInstallation {
                path: root.join("jvm/java.exe"),
                version: "17.0.9".to_string(),
                major_version: 17,
                is_64bit: java_arch != crate::java::JavaArch::X86,
                vendor: "Test".to_string(),
                arch: java_arch,
            };
            let request = LaunchProfileRequest {
                instance: &instance,
                version_info: &version,
                auth: &auth,
                server: None,
                session_log_path: None,
                java_major: java.major_version,
                target_arch: crate::versions::TargetArch::from_java_arch(java.arch),
                versions_dir: &versions_dir,
                libraries_dir: &libraries_dir,
                assets_dir: &root.join("assets"),
                game_dir: &root.join("instances/Arch/.minecraft"),
                default_memory_mb: 4096,
                max_memory_mb: 8192,
                total_ram_mb: 0,
                default_gc_preset: "g1gc",
                default_jvm_args: &default_jvm_args,
            };

            let profile = build_launch_profile(&request, &fs).expect("profile builds");
            let classpath: Vec<String> = profile
                .classpath
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            assert!(
                classpath.iter().any(|p| p.ends_with(expected)),
                "the {:?} JVM ({:?} target) must use {}: {:?}",
                java_arch,
                request.target_arch,
                expected,
                classpath
            );
            assert!(
                !classpath.iter().any(|p| p.ends_with(foreign)),
                "the {:?} JVM must never get another architecture's natives {}: {:?}",
                java_arch,
                foreign,
                classpath
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}

// ==================== Version Commands ====================
// Version manifest/info and Java management commands.

use crate::is_allowed_download_host;
use crate::java;
use crate::java_download;
use crate::versions;
use crate::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn cmd_get_versions() -> Result<versions::VersionManifest, String> {
    versions::fetch_version_manifest()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_get_version_info(url: String) -> Result<versions::VersionInfo, String> {
    if !is_allowed_download_host(&url) {
        return Err("Access denied: download host not allowed".to_string());
    }
    versions::fetch_version_info(&url)
        .await
        .map_err(|e| e.to_string())
}

// ==================== Java Commands ====================

#[tauri::command]
pub async fn cmd_detect_java(
    state: State<'_, AppState>,
) -> Result<Vec<java::JavaInstallation>, String> {
    let data_dir = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.data_dir.clone()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut installations = java::detect_java_installations();
        installations.extend(
            java_download::list_managed_java(&data_dir)
                .into_iter()
                .map(|m| java::JavaInstallation {
                    path: m.path,
                    version: m.version,
                    major_version: m.major_version,
                    is_64bit: m.is_64bit,
                    vendor: m.vendor,
                    arch: m.arch,
                }),
        );
        installations
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_list_available_java() -> Result<Vec<java_download::AvailableJavaVersion>, String> {
    java_download::list_available_java_versions()
        .await
        .map_err(|e| e.to_string())
}

fn ensure_managed_java_mutation_allowed(
    state: &State<'_, AppState>,
    data_dir: &std::path::Path,
    action: &str,
) -> Result<(), String> {
    if state.launches.any_running_or_starting() {
        return Err(format!(
            "Close Minecraft and wait for all instances to finish before {action} Java."
        ));
    }
    let scan = crate::running_state::scan_games(data_dir);
    if !scan.confirmed.is_empty() || !scan.unverified.is_empty() {
        return Err(format!(
            "A Minecraft process is still using this data directory. Close it before {action} Java."
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn cmd_download_java(
    state: State<'_, AppState>,
    app: AppHandle,
    major_version: u32,
) -> Result<java_download::ManagedJavaRuntime, String> {
    let _operation = java_download::ManagedJavaOperationGuard::try_acquire()
        .ok_or_else(|| "Another managed Java operation is already running.".to_string())?;
    let data_dir = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.data_dir.clone()
    };
    ensure_managed_java_mutation_allowed(&state, &data_dir, "installing")?;
    java_download::download_java_runtime(major_version, &data_dir, &app)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_list_managed_java(
    state: State<'_, AppState>,
) -> Result<Vec<java_download::ManagedJavaRuntime>, String> {
    let data_dir = {
        let c = state.config.lock().map_err(|e| e.to_string());
        match c {
            Ok(cfg) => cfg.data_dir.clone(),
            Err(_) => return Ok(Vec::new()),
        }
    };
    tauri::async_runtime::spawn_blocking(move || java_download::list_managed_java(&data_dir))
        .await
        .map_err(|e| e.to_string())
}

/// Compare installed managed runtimes with Adoptium's current GA release.
/// Network/parse failures are reported per runtime, never as "up to date".
#[tauri::command]
pub async fn cmd_check_managed_java_security(
    state: State<'_, AppState>,
) -> Result<Vec<java_download::ManagedJavaSecurity>, String> {
    let data_dir = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.data_dir.clone()
    };
    Ok(java_download::check_managed_java_security(&data_dir).await)
}

/// Download and safely replace one managed Java runtime. Refuses while a game
/// is running or starting; a second environment check runs immediately before
/// the old runtime is swapped out.
#[tauri::command]
pub async fn cmd_update_managed_java(
    state: State<'_, AppState>,
    app: AppHandle,
    major_version: u32,
) -> Result<java_download::ManagedJavaRuntime, String> {
    let _operation = java_download::ManagedJavaOperationGuard::try_acquire()
        .ok_or_else(|| "Another managed Java operation is already running.".to_string())?;
    let data_dir = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.data_dir.clone()
    };
    ensure_managed_java_mutation_allowed(&state, &data_dir, "updating")?;
    let check_dir = data_dir.clone();
    let before_publish = std::sync::Arc::new(move || {
        let scan = crate::running_state::scan_games(&check_dir);
        scan.confirmed.is_empty() && scan.unverified.is_empty()
    });
    java_download::update_java_runtime(major_version, &data_dir, &app, before_publish)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_remove_managed_java(
    state: State<'_, AppState>,
    major_version: u32,
) -> Result<(), String> {
    let _operation = java_download::ManagedJavaOperationGuard::try_acquire()
        .ok_or_else(|| "Another managed Java operation is already running.".to_string())?;
    let data_dir = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.data_dir.clone()
    };
    ensure_managed_java_mutation_allowed(&state, &data_dir, "removing")?;
    java_download::remove_managed_java(major_version, &data_dir)
        .await
        .map_err(|e| e.to_string())
}

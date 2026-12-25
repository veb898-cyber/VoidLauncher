//! Modpack catalog commands: ATLauncher / CurseForge / Modrinth browsing + install.

use crate::atlauncher;
use crate::commands::instances::validate_instance_name;
use crate::curseforge;
use crate::modrinth;
use crate::AppState;
use tauri::{AppHandle, State};

// ==================== ATLauncher ====================

#[tauri::command]
pub fn cmd_pause_modpack_install() {
    crate::download::request_pause();
}

#[tauri::command]
pub fn cmd_resume_modpack_install() {
    crate::download::clear_pause();
}

#[tauri::command]
pub async fn cmd_search_atlauncher() -> Result<Vec<atlauncher::AtModpackEntry>, String> {
    let packs = atlauncher::fetch_packs().await.map_err(|e| e.to_string())?;
    let entries = packs
        .into_iter()
        .map(|p| {
            let safe = p.safe_name();
            atlauncher::AtModpackEntry {
                id: p.id,
                name: p.name,
                safe_name: safe,
                description: p.description,
                icon: p.icon,
                versions: p.versions,
            }
        })
        .collect();
    Ok(entries)
}

#[tauri::command]
pub async fn cmd_get_atlauncher_pack_versions(
    pack_id: u64,
) -> Result<atlauncher::AtModpackEntry, String> {
    let packs = atlauncher::fetch_packs().await.map_err(|e| e.to_string())?;
    let pack = packs
        .into_iter()
        .find(|p| p.id == pack_id)
        .ok_or_else(|| format!("Pack {} not found", pack_id))?;
    let safe = pack.safe_name();
    Ok(atlauncher::AtModpackEntry {
        id: pack.id,
        name: pack.name,
        safe_name: safe,
        description: pack.description,
        icon: pack.icon,
        versions: pack.versions,
    })
}

#[tauri::command]
pub async fn cmd_get_atlauncher_version_detail(
    safe_name: String,
    version: String,
) -> Result<atlauncher::AtVersionDetailEntry, String> {
    let detail = atlauncher::fetch_version_detail(&safe_name, &version)
        .await
        .map_err(|e| e.to_string())?;
    let loader = detail.loader.as_ref().map(|l| l.type_.clone());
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
    Ok(atlauncher::AtVersionDetailEntry {
        version: detail.version,
        minecraft: detail.minecraft,
        loader,
        loader_version,
        mods: detail.mods,
        has_configs: detail
            .configs
            .as_ref()
            .map(|c| c.sha1.as_deref().map(|s| !s.is_empty()).unwrap_or(false))
            .unwrap_or(false),
    })
}

#[tauri::command]
pub async fn cmd_install_atlauncher_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: u64,
    version: String,
    instance_name: String,
) -> Result<crate::import::ImportOutcome, String> {
    let _pause_scope = crate::download::PausableInstallScope::begin();
    validate_instance_name(&instance_name)?;
    // ATLauncher install writes loader libraries and prepares shared game
    // files; keep cache clearing out for the whole command.
    let _cache_use = crate::cache_gate::try_begin_cache_use(&state.cache_gate)?;
    let config = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.clone()
    };
    // Check before any network work — a same-named instance would be
    // overwritten by the importer.
    crate::import::ensure_instance_target_free(&config.instances_dir(), &instance_name)
        .map_err(|e| e.to_string())?;
    // Reserve the target atomically and clean it up on failure. The catalog
    // install may create files before the loader/config download fails; only
    // the directory created by this operation may be removed.
    let instances_dir = config.instances_dir();
    let (instance, mut reservation) = crate::import::import_with_cleanup_keep(
        &instances_dir,
        &instance_name,
        &state.launches,
        "install",
        || async {
            atlauncher::install_atlauncher_pack(
                &instances_dir,
                &config.libraries_dir(),
                &config.versions_dir(),
                pack_id,
                &version,
                &instance_name,
                Some(&app),
            )
            .await
        },
    )
    .await
    .map_err(|e| e.to_string())?;

    // Download the loader profile, game files and assets right away, so the
    // first launch does not have to fetch them while the player waits. The
    // reservation stays live until this whole command is done.
    let outcome = crate::import::finish_import_for_launch(
        Some(&app),
        &config,
        &instance_name,
        crate::import::ImportOutcome {
            instance,
            report: crate::import::ImportReport::complete(0, 0),
        },
        &mut reservation,
    )
    .await
    .map_err(|e| e.to_string())?;
    let done = if outcome.report.warnings.is_empty() {
        "Install complete!"
    } else {
        "Install finished, but setup is incomplete. Open the instance to finish setup before launching."
    };
    crate::import::emit_progress(Some(&app), "done", 1, 1, done);
    Ok(outcome)
}

// ==================== CurseForge ====================

const CF_MODPACK_CLASS_ID: u32 = 4471;

#[tauri::command]
pub async fn cmd_search_curseforge_modpacks(
    state: State<'_, AppState>,
    query: String,
    mc_version: Option<String>,
    loader: Option<String>,
    index: Option<String>,
    offset: u32,
    limit: u32,
) -> Result<curseforge::CfSearchResponse, String> {
    let api_key = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.curseforge_api_key.clone()
    };
    curseforge::search_mods_filtered(
        &curseforge::CfSearchQuery {
            query: &query,
            mc_version: mc_version.as_deref(),
            loader: loader.as_deref(),
            class_id: Some(CF_MODPACK_CLASS_ID),
            category_id: None,
            index: index.as_deref(),
            offset,
            limit,
        },
        &api_key,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_get_curseforge_modpack_files(
    state: State<'_, AppState>,
    mod_id: u64,
    mc_version: Option<String>,
    loader: Option<String>,
) -> Result<curseforge::CfFilesResponse, String> {
    let api_key = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.curseforge_api_key.clone()
    };
    curseforge::get_mod_files(
        mod_id,
        mc_version.as_deref(),
        loader.as_deref(),
        0,
        &api_key,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_install_curseforge_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    mod_id: u64,
    file_id: u64,
    instance_name: String,
) -> Result<crate::import::ImportOutcome, String> {
    let _pause_scope = crate::download::PausableInstallScope::begin();
    validate_instance_name(&instance_name)?;
    // CurseForge import + preparation writes shared libraries/assets/version
    // files; keep cache clearing out for the whole command.
    let _cache_use = crate::cache_gate::try_begin_cache_use(&state.cache_gate)?;
    let (instances_dir, api_key, libraries_dir) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (
            config.instances_dir().clone(),
            config.curseforge_api_key.clone(),
            config.libraries_dir(),
        )
    };
    crate::import::ensure_instance_target_free(&instances_dir, &instance_name)
        .map_err(|e| e.to_string())?;
    let file = curseforge::get_mod_file(mod_id, file_id, &api_key)
        .await
        .map_err(|e| e.to_string())?;
    let safe_instance = instance_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect::<String>();
    let temp_path =
        std::env::temp_dir().join(format!("voidlauncher-cf-{}-{}.zip", safe_instance, file_id));
    if let Err(e) =
        curseforge::download_mod_file(mod_id, file_id, &file, &api_key, &temp_path).await
    {
        let _ = std::fs::remove_file(&temp_path);
        return Err(e.to_string());
    }

    // Pack metadata for the update lock — read while the temp zip exists.
    let (manifest, overrides, override_hashes) = match crate::packlock::pack_zip_info(&temp_path) {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(e);
        }
    };

    let temp_path_str = temp_path.to_string_lossy().to_string();
    let imported = crate::import::import_with_cleanup_keep(
        &instances_dir,
        &instance_name,
        &state.launches,
        "install",
        || async {
            crate::import::import_curseforge_pack(
                &instances_dir,
                &temp_path_str,
                &instance_name,
                &api_key,
                &libraries_dir,
                Some(&app),
            )
            .await
        },
    )
    .await;
    let _ = std::fs::remove_file(&temp_path);
    let ((instance, mut report), mut reservation) = imported.map_err(|e| e.to_string())?;

    reservation
        .set_stage(crate::instance_readiness::SetupStage::Preparing)
        .map_err(|e| e.to_string())?;

    // Track the pack so update/repair can find it later. A failed lock write
    // leaves an untracked but fully usable instance, so warn instead of
    // pretending pack updates will work.
    let pack_name = match curseforge::get_mod(mod_id, &api_key).await {
        Ok(p) => p.name,
        Err(_) => file.file_name.clone(),
    };
    let overrides_prefix = crate::import::curseforge_overrides_prefix(&manifest)
        .unwrap_or_else(|_| "overrides/".to_string());
    let lock = crate::packlock::PackLock {
        provider: "curseforge".to_string(),
        pack_project_id: mod_id.to_string(),
        pack_name,
        file_id: file_id.to_string(),
        file_name: file.file_name.clone(),
        file_display_name: file.display_name.clone(),
        channel: crate::packlock::PackChannel::from_curseforge(file.release_type)
            .map(|channel| channel.as_str().to_string())
            .unwrap_or_default(),
        installed_at: chrono::Utc::now().to_rfc3339(),
        mc_version: instance.mc_version.clone(),
        loader: crate::packlock::loader_slug(&instance.loader).to_string(),
        manifest,
        overrides,
        overrides_prefix,
        override_hashes,
    };
    if let Err(e) = lock.write(&instances_dir.join(&instance_name)) {
        tracing::warn!(
            target: "launcher",
            "Failed to write pack lock for '{}': {}",
            instance_name, e
        );
        report
            .warnings
            .push(format!("Pack update tracking could not be saved: {}", e));
    }
    let _ = std::fs::remove_file(&temp_path);

    // Download the loader profile, game files and assets right away, so the
    // first launch does not have to fetch them while the player waits.
    let config = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.clone()
    };
    let outcome = crate::import::finish_import_for_launch(
        Some(&app),
        &config,
        &instance_name,
        crate::import::ImportOutcome { instance, report },
        &mut reservation,
    )
    .await
    .map_err(|e| e.to_string())?;
    let done = if outcome.report.warnings.is_empty() {
        "Install complete!"
    } else {
        "Install finished, but setup is incomplete. Open the instance to finish setup before launching."
    };
    crate::import::emit_progress(Some(&app), "done", 1, 1, done);
    Ok(outcome)
}

/// Request payload for retrying the files a CurseForge import failed to get.
///
/// The frontend sends `{ projectId, fileId }` (see `modpacksStore` and
/// `CreateInstanceWizard`), so the nested DTO must opt into camelCase. Tauri
/// only camel-cases the command's top-level argument names, not fields inside
/// a nested struct.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryCurseForgeFile {
    pub project_id: u64,
    pub file_id: u64,
}

fn retry_pairs(files: &[RetryCurseForgeFile]) -> Vec<(u64, u64)> {
    files
        .iter()
        .filter(|f| f.project_id > 0 && f.file_id > 0)
        .map(|f| (f.project_id, f.file_id))
        .collect()
}

pub(crate) async fn retry_curseforge_import_files_guarded(
    state: &crate::AppState,
    instance_name: &str,
    pairs: &[(u64, u64)],
) -> Result<crate::import::ImportReport, String> {
    // Retrying writes content into the instance: it needs the same exclusive
    // mutation/running reservation as every other content install.
    let _mutation_guard =
        crate::commands::instances::InstanceMutationGuard::acquire(state, instance_name)?;
    let (instances_dir, api_key) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (
            config.instances_dir().clone(),
            config.curseforge_api_key.clone(),
        )
    };
    crate::import::retry_curseforge_import_files(&instances_dir, instance_name, pairs, &api_key)
        .await
        .map_err(|e| e.to_string())
}

/// Re-download the files that a previous CurseForge import could not install.
/// The instance is kept as-is; the returned report lists what still failed.
#[tauri::command]
pub async fn cmd_retry_curseforge_import_files(
    state: State<'_, AppState>,
    instance_name: String,
    files: Vec<RetryCurseForgeFile>,
) -> Result<crate::import::ImportReport, String> {
    validate_instance_name(&instance_name)?;
    if files.is_empty() {
        return Ok(crate::import::ImportReport::default());
    }
    let pairs = retry_pairs(&files);
    if pairs.is_empty() {
        // Silently returning an empty report would make the UI announce a
        // successful retry while nothing was downloaded.
        return Err("No retryable CurseForge files were provided.".to_string());
    }
    retry_curseforge_import_files_guarded(state.inner(), &instance_name, &pairs).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_payload_accepts_the_frontend_camel_case_contract() {
        let files: Vec<RetryCurseForgeFile> =
            serde_json::from_str(r#"[{"projectId":123,"fileId":456},{"projectId":7,"fileId":8}]"#)
                .expect("frontend payload must deserialize");

        assert_eq!(files.len(), 2);
        assert_eq!(files[0].project_id, 123);
        assert_eq!(files[0].file_id, 456);
        assert_eq!(retry_pairs(&files), vec![(123, 456), (7, 8)]);
    }

    #[test]
    fn retry_pairs_drops_entries_without_usable_ids() {
        let files = vec![
            RetryCurseForgeFile {
                project_id: 1,
                file_id: 2,
            },
            RetryCurseForgeFile {
                project_id: 0,
                file_id: 2,
            },
            RetryCurseForgeFile {
                project_id: 1,
                file_id: 0,
            },
        ];

        assert_eq!(retry_pairs(&files), vec![(1, 2)]);
    }

    #[tokio::test]
    async fn retry_requires_exclusive_instance_mutation_guard() {
        let dir = std::env::temp_dir().join(format!(
            "vl_cf_retry_guard_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(dir.join("instances/Pack/.minecraft")).unwrap();
        let state = crate::AppState {
            config: std::sync::Mutex::new(crate::AppConfig {
                data_dir: dir.clone(),
                ..crate::AppConfig::default()
            }),
            auth_state: std::sync::Mutex::new(crate::auth::AuthState::default()),
            launches: crate::launch_state::LaunchRegistry::new(),
            pack_watcher: std::sync::Mutex::new(None),
            active_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            room_state: std::sync::Arc::new(crate::rooms::room_state::RoomStateManager::new(&dir)),
            tailscale: crate::rooms::tailscale::TailscaleManager::new(dir.clone()),
            cache_gate: crate::cache_gate::new_cache_gate(),
        };
        let first =
            crate::commands::instances::InstanceMutationGuard::acquire(&state, "Pack").unwrap();
        let err = super::retry_curseforge_import_files_guarded(&state, "Pack", &[(10, 100)])
            .await
            .expect_err("a concurrent retry must not enter the write phase");
        assert!(err.contains("already modifying"), "got: {err}");
        drop(first);
        // The slot is free again; the next attempt reaches the (network-free)
        // pack-lock validation because the fixture is not a tracked pack.
        let err = super::retry_curseforge_import_files_guarded(&state, "Pack", &[(10, 100)])
            .await
            .expect_err("untracked instance is rejected");
        assert!(err.contains("not tracked"), "got: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ==================== Modrinth ====================

#[tauri::command]
pub async fn cmd_search_modrinth_modpacks(
    query: String,
    mc_version: Option<String>,
    loader: Option<String>,
    index: Option<String>,
    offset: u32,
    limit: u32,
) -> Result<modrinth::ModrinthSearchResponse, String> {
    modrinth::search_mods(
        &query,
        "modpack",
        mc_version.as_deref(),
        loader.as_deref(),
        index.as_deref(),
        offset,
        limit,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_get_modrinth_modpack_versions(
    project_id: String,
) -> Result<Vec<modrinth::ModrinthVersion>, String> {
    modrinth::get_versions(&project_id, None, None)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_install_modrinth_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    version_id: String,
    instance_name: String,
) -> Result<crate::import::ImportOutcome, String> {
    let _pause_scope = crate::download::PausableInstallScope::begin();
    validate_instance_name(&instance_name)?;
    // Modrinth import + preparation writes shared libraries/assets/version
    // files; keep cache clearing out for the whole command.
    let _cache_use = crate::cache_gate::try_begin_cache_use(&state.cache_gate)?;
    let config = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.clone()
    };
    let instances_dir = config.instances_dir();
    crate::import::ensure_instance_target_free(&instances_dir, &instance_name)
        .map_err(|e| e.to_string())?;
    let version = modrinth::get_version_by_id(&version_id)
        .await
        .map_err(|e| e.to_string())?;
    if version.id != version_id {
        return Err(format!(
            "Modrinth returned metadata for version {} instead of the requested {version_id}",
            version.id
        ));
    }
    let archive = crate::content_install::resolve_modrinth_archive(&version.files)
        .map_err(|e| format!("Pack archive metadata rejected: {e}"))?;
    let safe_instance = instance_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect::<String>();
    let temp_path = std::env::temp_dir().join(format!(
        "voidlauncher-mr-{}-{}.mrpack",
        safe_instance, version_id
    ));
    if let Err(e) = crate::content_install::download_modrinth_archive(&archive, &temp_path).await {
        let _ = std::fs::remove_file(&temp_path);
        return Err(e.to_string());
    }

    // Pack metadata for the update lock — read while the temp zip exists.
    let (manifest, overrides, override_hashes) = match crate::packlock::mrpack_zip_info(&temp_path)
    {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(e);
        }
    };

    let temp_path_str = temp_path.to_string_lossy().to_string();
    let imported = crate::import::import_with_cleanup_keep(
        &instances_dir,
        &instance_name,
        &state.launches,
        "install",
        || crate::import::import_mrpack(&instances_dir, &temp_path_str, &instance_name, Some(&app)),
    )
    .await;
    let _ = std::fs::remove_file(&temp_path);
    let (instance, mut reservation) = imported.map_err(|e| e.to_string())?;

    let mut report = crate::import::ImportReport::complete(0, 0);
    reservation
        .set_stage(crate::instance_readiness::SetupStage::Preparing)
        .map_err(|e| e.to_string())?;

    // Track the pack so update/repair can find it later. A failed lock write
    // leaves an untracked but fully usable instance, so warn instead of
    // pretending pack updates will work.
    let pack_name = match modrinth::get_project(&version.project_id).await {
        Ok(p) => p.title,
        Err(_) => version.name.clone(),
    };
    let lock = crate::packlock::PackLock {
        provider: "modrinth".to_string(),
        pack_project_id: version.project_id.clone(),
        pack_name,
        file_id: version.id.clone(),
        file_name: archive.file_name.clone(),
        file_display_name: version.version_number.clone(),
        channel: crate::packlock::PackChannel::from_modrinth(&version.version_type)
            .map(|channel| channel.as_str().to_string())
            .unwrap_or_default(),
        installed_at: chrono::Utc::now().to_rfc3339(),
        mc_version: instance.mc_version.clone(),
        loader: crate::packlock::loader_slug(&instance.loader).to_string(),
        manifest,
        overrides,
        overrides_prefix: String::new(),
        override_hashes,
    };
    if let Err(e) = lock.write(&instances_dir.join(&instance_name)) {
        tracing::warn!(
            target: "launcher",
            "Failed to write pack lock for '{}': {}",
            instance_name, e
        );
        report
            .warnings
            .push(format!("Pack update tracking could not be saved: {}", e));
    }
    let _ = std::fs::remove_file(&temp_path);

    // Download the loader profile, game files and assets right away, so the
    // first launch does not have to fetch them while the player waits.
    let outcome = crate::import::finish_import_for_launch(
        Some(&app),
        &config,
        &instance_name,
        crate::import::ImportOutcome { instance, report },
        &mut reservation,
    )
    .await
    .map_err(|e| e.to_string())?;
    let done = if outcome.report.warnings.is_empty() {
        "Install complete!"
    } else {
        "Install finished, but setup is incomplete. Open the instance to finish setup before launching."
    };
    crate::import::emit_progress(Some(&app), "done", 1, 1, done);
    Ok(outcome)
}

//! Instance management commands: CRUD on instances, worlds, screenshots,
//! resource packs, modpack import/export, and the pack-folder watcher.

use crate::events;
use crate::instances;
use crate::playtime;
use crate::AppState;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

/// Maximum size for a Base64-encoded instance icon.
/// 3 MB of Base64 ≈ 2.2 MB decoded — enough for any reasonable image.
const MAX_ICON_DATA_BYTES: usize = 9 * 1024 * 1024;
const MAX_BANNER_DATA_BYTES: usize = 18 * 1024 * 1024;

/// Read-only FreeType security check for an installed version. The command
/// never downloads or modifies game files.
#[tauri::command]
pub async fn cmd_check_instance_freetype_security(
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<crate::instance_security::FreeTypeSecurityReport, String> {
    validate_instance_name(&instance_name)?;
    let config = {
        let guard = state.config.lock().map_err(|e| e.to_string())?;
        guard.clone()
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        crate::instance_security::check_instance_freetype(&config, &instance_name)
    })
    .await
    .map_err(|e| e.to_string())?;
    let report = result.map_err(|error| {
        tracing::warn!(target: "security", "FreeType check failed: {}", error);
        error
    })?;
    // Keep the full technical state available in launcher.log even when the
    // ordinary instance page intentionally hides unknown/unlisted versions.
    tracing::debug!(
        target: "security",
        "FreeType status {:?} (integrity {:?}, FreeType {:?}, LWJGL {:?}, advisories {:?}): {:?}",
        report.status,
        report.integrity,
        report.freetype_version,
        report.lwjgl_version,
        report.advisories.iter().map(|advisory| advisory.id).collect::<Vec<_>>(),
        report.reason
    );
    Ok(report)
}

/// Validate an instance name. Used by every Tauri command that takes an
/// `instance_name` parameter, to prevent path-traversal attacks where a
/// malicious frontend sends `..` or other escape characters that would
/// otherwise be joined onto `instances_dir` and traverse the filesystem.
pub(crate) fn validate_instance_name(name: &str) -> Result<(), String> {
    if name != name.trim() {
        return Err("Instance name may not start or end with spaces.".to_string());
    }
    if name.is_empty() {
        return Err("Instance name is required.".to_string());
    }
    if name.chars().count() < 3 {
        return Err("Instance name is too short (min 3 characters).".to_string());
    }
    if name.chars().count() > 64 {
        return Err("Instance name is too long (max 64 characters).".to_string());
    }
    if name.starts_with('.') {
        return Err("Instance name may not start with a dot.".to_string());
    }
    instances::validate_instance_dir_name(name, "Instance name").map_err(|e| e.to_string())
}

/// Path-safety for an already existing instance name (`old_name`). Length and
/// leading-dot rules belong to new names; the point here is to guarantee the
/// joined path stays inside `instances_dir`.
pub(crate) fn validate_existing_instance_name(name: &str) -> Result<(), String> {
    if name != name.trim() {
        return Err("Instance name may not start or end with spaces.".to_string());
    }
    instances::validate_instance_dir_name(name, "Instance name").map_err(|e| e.to_string())
}

/// Validates a raw folder name for path safety only (no length/leading-dot
/// constraints). Used for Minecraft world/save names, which are free-form:
/// a single character is valid, and names may legitimately start with a dot.
/// The only enforced rules are the ones that keep the name from escaping the
/// containing directory (traversal, separators, NUL) or from breaking on
/// Windows (control chars, `<>:"|?*`, reserved device names).
fn validate_safe_folder_name(trimmed: &str, what: &str) -> Result<(), String> {
    instances::validate_path_component(trimmed, what).map_err(|e| e.to_string())
}

/// Path-safety validation for free-form world/save folder names.
pub(crate) fn validate_world_name(name: &str) -> Result<(), String> {
    validate_safe_folder_name(name.trim(), "World name")
}

/// Refuse whole-instance file operations while the instance is in use: the
/// live process holds `session.lock` and region files open, so copying,
/// deleting or restoring its files can produce corrupt backups/worlds — or
/// delete the directory out from under a running game. A launch may also be
/// still *preparing* (`Starting`, no process yet), and a config mutation may
/// hold it (`Editing`). A game orphaned by a launcher restart is still
/// running — the persisted pid file covers that case.
fn ensure_instance_not_running(state: &AppState, instance_name: &str) -> Result<(), String> {
    if let Some(phase) = state.launches.phase(instance_name) {
        let msg = match phase {
            crate::launch_state::LaunchPhase::Starting => format!(
                "Instance '{}' is still starting. Wait for the game to launch, then try again.",
                instance_name
            ),
            crate::launch_state::LaunchPhase::Editing => format!(
                "Instance '{}' is being modified. Try again in a moment.",
                instance_name
            ),
            crate::launch_state::LaunchPhase::Running => format!(
                "Instance '{}' is currently running. Close the game first, then try again.",
                instance_name
            ),
            crate::launch_state::LaunchPhase::Preparing => format!(
                "Instance '{}' is still being installed or prepared. Wait for setup to finish, then try again.",
                instance_name
            ),
        };
        return Err(msg);
    }
    let data_dir = state
        .config
        .lock()
        .map(|c| c.data_dir.clone())
        .map_err(|_| "Cannot check whether the instance is running".to_string())?;
    let scan = crate::running_state::scan_games(&data_dir);
    if scan.confirmed.iter().any(|g| g.instance == instance_name) {
        return Err(format!(
            "Instance '{}' is currently running. Close the game first, then try again.",
            instance_name
        ));
    }
    if scan.unverified.iter().any(|g| g.instance == instance_name) {
        // A pid is occupied but its identity cannot be verified (record from
        // an older launcher). Touching the files could corrupt a live world,
        // so refuse and let the user resolve it.
        return Err(format!(
            "Instance '{}' may still be running: the launcher cannot verify the game process recorded for it. Close the game manually, then try again.",
            instance_name
        ));
    }
    Ok(())
}

// ==================== Instance Commands ====================

#[tauri::command]
pub async fn cmd_list_instances(
    state: State<'_, AppState>,
) -> Result<Vec<instances::InstanceSummary>, String> {
    let (instances_dir, data_dir) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (config.instances_dir(), config.data_dir.clone())
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut insts =
            instances::list_instance_summaries(&instances_dir).map_err(|e| e.to_string())?;
        let known: Vec<instances::Instance> = insts
            .iter()
            .map(|summary| summary.instance.clone())
            .collect();
        let ledger = playtime::load_playtime_for_instances(&data_dir, &known);
        for inst in &mut insts {
            inst.instance.play_time_seconds =
                playtime::minutes_for(&ledger, &inst.instance.id) * 60;
        }
        Ok(insts)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_create_instance(
    state: State<'_, AppState>,
    name: String,
    mc_version: String,
    loader: Option<instances::LoaderType>,
    loader_version: Option<String>,
) -> Result<instances::Instance, String> {
    validate_instance_name(&name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    let loader = loader.unwrap_or(instances::LoaderType::Vanilla);
    let instance = instances::Instance::new(
        &name,
        &mc_version,
        loader.clone(),
        if loader == instances::LoaderType::Vanilla {
            None
        } else {
            loader_version
        },
    );
    // Creating an instance writes a handful of small files. Doing it in place
    // lets the reservation hold the launch slot for the whole operation.
    instances::create_instance(&instances_dir, &instance, &state.launches)
        .map_err(|e| e.to_string())?;
    Ok(instance)
}

#[tauri::command]
pub async fn cmd_delete_instance(state: State<'_, AppState>, name: String) -> Result<(), String> {
    validate_instance_name(&name)?;
    ensure_instance_not_running(state.inner(), &name)?;
    // The check above produces a clear message; this guard is the atomic
    // reservation. A launch (or another mutation) that wins the race after the
    // check makes `begin_edit` fail, so the directory is never removed from
    // under a starting/running game.
    let _guard = InstanceMutationGuard::acquire(state.inner(), &name)?;
    // A live content watcher holds handles inside the instance directory and
    // prevents Windows from removing it.
    stop_pack_watcher_for(state.inner(), &name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::delete_instance(&instances_dir, &name).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_get_instance(
    state: State<'_, AppState>,
    name: String,
) -> Result<instances::Instance, String> {
    validate_instance_name(&name)?;
    let (instances_dir, data_dir) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (config.instances_dir(), config.data_dir.clone())
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut inst = instances::get_instance(&instances_dir, &name).map_err(|e| e.to_string())?;
        // Migrate every known instance, not only this one: if the first load
        // after an upgrade sees one instance, the remaining legacy records
        // would be frozen as unmatched forever.
        let known =
            instances::list_instances(&instances_dir).unwrap_or_else(|_| vec![inst.clone()]);
        let ledger = playtime::load_playtime_for_instances(&data_dir, &known);
        inst.play_time_seconds = playtime::minutes_for(&ledger, &inst.id) * 60;
        Ok(inst)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_save_instance(
    state: State<'_, AppState>,
    instance: instances::Instance,
    old_name: Option<String>,
) -> Result<(), String> {
    validate_instance_name(&instance.name)?;
    if let Some(old_name) = old_name.as_deref() {
        validate_existing_instance_name(old_name)?;
    }

    // A save can rename the directory, so treat it as a mutation of the
    // source instance. The guard rejects Starting/Running/Editing, which is
    // what prevents the copy+delete fallback from touching a live game.
    let guard_name = old_name.as_deref().unwrap_or(&instance.name);
    let _guard = InstanceMutationGuard::acquire(state.inner(), guard_name)?;

    let (instances_dir, max_memory_mb) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (config.instances_dir(), config.max_memory_mb)
    };
    let total_ram_mb = crate::config::detect_total_ram_mb();
    let memory_ceiling = crate::config::effective_memory_ceiling(max_memory_mb, total_ram_mb);
    let previous_memory_mb = instances::get_instance(
        &instances_dir,
        old_name.as_deref().unwrap_or(&instance.name),
    )
    .ok()
    .and_then(|previous| previous.memory_mb);
    // Backend is the source of truth: a new value above the safe ceiling is
    // rejected, while an unchanged legacy value is preserved (launch applies
    // the effective cap) and is never rewritten by an unrelated save.
    let mut instance = instance;
    instance.memory_mb = instances::Instance::normalize_memory_update(
        instance.memory_mb,
        previous_memory_mb,
        memory_ceiling,
    )?;

    // Renaming moves the instance directory; stop the content watcher first
    // so Windows does not reject the move with "access denied".
    if let Some(old_name) = old_name.as_deref() {
        if old_name != instance.name {
            let old_dir = instances_dir.join(old_name);
            let new_dir = instances_dir.join(&instance.name);
            if !old_dir.exists() {
                return Err(format!("Instance '{}' no longer exists.", old_name));
            }
            // Never overwrite another instance's metadata. A case-only rename
            // resolves to the same Windows directory and is harmless.
            if new_dir.exists() {
                let same_dir = old_dir
                    .canonicalize()
                    .ok()
                    .zip(new_dir.canonicalize().ok())
                    .is_some_and(|(old, new)| old == new);
                if !same_dir {
                    return Err(format!(
                        "An instance named '{}' already exists.",
                        instance.name
                    ));
                }
            }
            stop_pack_watcher_for(state.inner(), old_name)?;
        }
    }

    tauri::async_runtime::spawn_blocking(move || {
        instances::save_instance_existing_preserving_media(
            &instances_dir,
            &instance,
            old_name.as_deref(),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_duplicate_instance(
    state: State<'_, AppState>,
    name: String,
    new_name: String,
    exclude_saves: Option<bool>,
    exclude_screenshots: Option<bool>,
    exclude_logs: Option<bool>,
) -> Result<instances::Instance, String> {
    validate_instance_name(&name)?;
    validate_instance_name(&new_name)?;
    ensure_instance_not_running(state.inner(), &name)?;
    ensure_instance_not_running(state.inner(), &new_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    let exclude = instances::DuplicateExclusions {
        saves: exclude_saves.unwrap_or(false),
        screenshots: exclude_screenshots.unwrap_or(false),
        logs: exclude_logs.unwrap_or(false),
    };
    instances::duplicate_instance(&instances_dir, &name, &new_name, exclude, &state.launches)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_import_prism_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    zip_path: String,
) -> Result<instances::Instance, String> {
    let zip = std::path::PathBuf::from(&zip_path);
    if !zip.exists() || !zip.is_file() {
        return Err("Invalid zip path".to_string());
    }
    if zip.extension().is_none_or(|e| e != "zip") {
        return Err("File must be a .zip archive".to_string());
    }
    // Import + preparation installs the loader and writes shared libraries,
    // assets and version files. Hold the cache read lease for the whole
    // command so a concurrent cache clear either fails here or is refused.
    let _cache_use = crate::cache_gate::try_begin_cache_use(&state.cache_gate)?;
    let config = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.clone()
    };
    // Legacy IPC used to import the archive and immediately publish it as
    // ready. Reuse the exact UI orchestration instead: import, prepare the
    // loader/game/assets, verify, and only then retire the readiness marker.
    let instance_name = instances::prism_pack_default_name(&zip_path).map_err(|e| e.to_string())?;
    validate_instance_name(&instance_name)?;
    let (outcome, mut reservation) = crate::import::import_modpack_reserved(
        &config.instances_dir(),
        &zip_path,
        &instance_name,
        &config.curseforge_api_key,
        &config.libraries_dir(),
        Some(&app),
        &state.launches,
    )
    .await
    .map_err(|e| e.to_string())?;
    let outcome = crate::import::finish_import_for_launch(
        Some(&app),
        &config,
        &instance_name,
        outcome,
        &mut reservation,
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(outcome.instance)
}

#[tauri::command]
pub async fn cmd_export_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<Option<String>, String> {
    validate_instance_name(&name)?;
    ensure_instance_not_running(state.inner(), &name)?;

    // Native destination selection lives in the backend; the renderer only
    // supplies the instance to export. Returns None when the user cancels.
    let suggested = format!("{}.zip", name);
    let Some(chosen) = app
        .dialog()
        .file()
        .set_file_name(suggested)
        .add_filter("Zip archive", &["zip"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let mut path = chosen
        .into_path()
        .map_err(|error| format!("Invalid export destination: {error}"))?;
    if !path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".zip")
    {
        let mut os = path.as_os_str().to_os_string();
        os.push(".zip");
        path = std::path::PathBuf::from(os);
    }
    instances::validate_export_target(&path).map_err(|error| error.to_string())?;

    let _guard = InstanceMutationGuard::acquire(state.inner(), &name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    let output_path = path.to_string_lossy().to_string();
    let exported_path = output_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        instances::export_instance(&instances_dir, &name, &output_path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Some(exported_path))
}

#[tauri::command]
pub async fn cmd_probe_modpack(path: String) -> Result<crate::import::ModpackMetadata, String> {
    if !std::path::PathBuf::from(&path).exists() {
        return Err("File not found".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || {
        crate::import::probe_modpack(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_import_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    instance_name: String,
) -> Result<crate::import::ImportOutcome, String> {
    validate_instance_name(&instance_name)?;
    if !std::path::PathBuf::from(&path).exists() {
        return Err("File not found".to_string());
    }
    // Import + preparation writes shared libraries/assets/version files; keep
    // cache clearing out for the whole command.
    let _cache_use = crate::cache_gate::try_begin_cache_use(&state.cache_gate)?;
    let config = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.clone()
    };
    let (outcome, mut reservation) = crate::import::import_modpack_reserved(
        &config.instances_dir(),
        &path,
        &instance_name,
        &config.curseforge_api_key,
        &config.libraries_dir(),
        Some(&app),
        &state.launches,
    )
    .await
    .map_err(|e| e.to_string())?;

    // Download the loader profile, game files and assets right away, so the
    // first launch does not have to fetch them while the player waits. The
    // import reservation is still held: a rename/delete/parallel import of the
    // same name cannot touch the directory until preparation is finished, and
    // the persistent marker keeps the instance unlaunchable after a crash.
    let outcome = crate::import::finish_import_for_launch(
        Some(&app),
        &config,
        &instance_name,
        outcome,
        &mut reservation,
    )
    .await
    .map_err(|e| e.to_string())?;
    let done = if outcome.report.warnings.is_empty() {
        "Import complete!"
    } else {
        "Import finished, but setup is incomplete. Open the instance to finish setup before launching."
    };
    crate::import::emit_progress(Some(&app), "done", 1, 1, done);
    Ok(outcome)
}

#[tauri::command]
pub async fn cmd_finish_instance_setup(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<(), String> {
    validate_instance_name(&name)?;
    // Finishing an interrupted setup downloads/installs loader, libraries,
    // assets and version files. Hold the cache read lease for its duration.
    let _cache_use = crate::cache_gate::try_begin_cache_use(&state.cache_gate)?;
    let config = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        c.clone()
    };
    let instances_dir = config.instances_dir();
    // Resuming is only valid for an operation that crashed *after* metadata
    // was written. An interrupted import is rejected by `resume` and must be
    // imported again.
    let mut reservation = crate::import::InstanceReservation::resume(
        &instances_dir,
        &name,
        &state.launches,
        "repair",
    )
    .map_err(|e| e.to_string())?;
    let instance = instances::get_instance(&instances_dir, &name).map_err(|e| e.to_string())?;
    let prepare = crate::import::prepare_instance_files(Some(&app), &config, &instance).await;
    for warning in &prepare.warnings {
        events::emit_log(&app, "warn", "launch", warning);
    }
    if !prepare.warnings.is_empty() {
        // Keep the persistent pending marker: the instance is preserved, but
        // it must not become launchable until the remaining files are ready.
        return Err(format!(
            "Setup for '{}' is still incomplete ({} issue(s)); retry when the network or disk \
             problem is resolved.",
            name,
            prepare.warnings.len()
        ));
    }
    crate::import::verify_instance_ready(&instances_dir, &name).map_err(|e| e.to_string())?;
    reservation.commit().map_err(|e| e.to_string())?;
    events::emit_log(
        &app,
        "info",
        "launch",
        &format!("Instance '{}' finished its interrupted setup.", name),
    );
    Ok(())
}

#[tauri::command]
pub fn cmd_set_instance_icon(
    state: State<'_, AppState>,
    instance_name: String,
    icon_data: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    if icon_data.len() > MAX_ICON_DATA_BYTES {
        return Err(format!(
            "Icon is too large ({} KB). Maximum allowed size is 2 MB.",
            icon_data.len() / 1024
        ));
    }
    // The same launch registry guard as editor saves: the read-modify-write
    // below must not overlap a launch or another instance mutation.
    let _guard = InstanceMutationGuard::acquire(state.inner(), &instance_name)?;
    let config = state.config.lock().map_err(|e| e.to_string())?;
    instances::save_instance_icon(&config.instances_dir(), &instance_name, &icon_data)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cmd_set_instance_banner(
    state: State<'_, AppState>,
    instance_name: String,
    banner_data: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    if banner_data.len() > MAX_BANNER_DATA_BYTES {
        return Err(format!(
            "Banner is too large ({} KB). Maximum allowed size is 4 MB.",
            banner_data.len() / 1024
        ));
    }
    let _guard = InstanceMutationGuard::acquire(state.inner(), &instance_name)?;
    let config = state.config.lock().map_err(|e| e.to_string())?;
    instances::save_instance_banner(&config.instances_dir(), &instance_name, &banner_data)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cmd_log_toast(app: AppHandle, level: String, message: String) {
    let log_level = match level.as_str() {
        "error" => "error",
        "warning" => "warn",
        _ => "info",
    };
    events::emit_log(&app, log_level, "toast", &message);
}

#[tauri::command]
pub async fn cmd_list_saves(
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<Vec<instances::SaveEntry>, String> {
    validate_instance_name(&instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::list_saves(&instances_dir, &instance_name).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_rename_world(
    state: State<'_, AppState>,
    instance_name: String,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&old_name)?;
    validate_world_name(&new_name)?;
    let _guard = acquire_world_mutation_guard(state.inner(), &instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::rename_world(&instances_dir, &instance_name, &old_name, &new_name)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_copy_world(
    state: State<'_, AppState>,
    instance_name: String,
    world_name: String,
    new_name: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&world_name)?;
    validate_world_name(&new_name)?;
    let _guard = acquire_world_mutation_guard(state.inner(), &instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::copy_world(&instances_dir, &instance_name, &world_name, &new_name)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_delete_world(
    state: State<'_, AppState>,
    instance_name: String,
    world_name: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&world_name)?;
    let _guard = acquire_world_mutation_guard(state.inner(), &instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::delete_world(&instances_dir, &instance_name, &world_name)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_backup_world(
    state: State<'_, AppState>,
    instance_name: String,
    world_name: String,
) -> Result<instances::BackupInfo, String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&world_name)?;
    let _guard = acquire_world_mutation_guard(state.inner(), &instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::backup_world(&instances_dir, &instance_name, &world_name)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_list_world_backups(
    state: State<'_, AppState>,
    instance_name: String,
    world_name: String,
) -> Result<Vec<instances::BackupInfo>, String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&world_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::list_world_backups(&instances_dir, &instance_name, &world_name)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_restore_world(
    state: State<'_, AppState>,
    instance_name: String,
    world_name: String,
    backup_filename: String,
    mode: String,
    new_name: Option<String>,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&world_name)?;
    let _guard = InstanceMutationGuard::acquire(state.inner(), &instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::restore_world(
            &instances_dir,
            &instance_name,
            &world_name,
            &backup_filename,
            &mode,
            new_name.as_deref(),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_delete_world_backup(
    state: State<'_, AppState>,
    instance_name: String,
    world_name: String,
    backup_filename: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    validate_world_name(&world_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::delete_world_backup(
            &instances_dir,
            &instance_name,
            &world_name,
            &backup_filename,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_backup_instance(
    state: State<'_, AppState>,
    name: String,
) -> Result<instances::BackupInfo, String> {
    validate_instance_name(&name)?;
    ensure_instance_not_running(state.inner(), &name)?;
    // A backup must read one coherent directory: the guard blocks a rename or
    // delete (and a launch) for the whole archive creation.
    let _guard = InstanceMutationGuard::acquire(state.inner(), &name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::backup_instance(&instances_dir, &name).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_list_instance_backups(
    state: State<'_, AppState>,
    name: String,
) -> Result<Vec<instances::BackupInfo>, String> {
    validate_instance_name(&name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::list_instance_backups(&instances_dir, &name).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_restore_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    backup_filename: String,
    mode: String,
    new_name: Option<String>,
) -> Result<(), String> {
    validate_instance_name(&name)?;
    if mode == "as_new" {
        if let Some(new_name) = new_name.as_deref() {
            validate_instance_name(new_name)?;
        }
    }
    let _guard = InstanceMutationGuard::acquire(state.inner(), &name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    // Restore renames the instance directory. The content watcher would keep
    // a handle inside it and make the rename fail on Windows.
    let watch_name = name.clone();
    let watcher_was_active = stop_pack_watcher_for(state.inner(), &name)?;
    let app_handle = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        instances::restore_instance(
            &instances_dir,
            &name,
            &backup_filename,
            &mode,
            new_name.as_deref(),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?;

    // The content manager may still be mounted behind the restore dialog;
    // resume its watcher now that the directory is stable again, including
    // after a failed attempt so external changes keep refreshing the list.
    if watcher_was_active {
        if let Err(e) = arm_pack_watcher(&app_handle, state.inner(), &watch_name) {
            eprintln!("warning: could not resume content watcher for '{watch_name}': {e}");
        }
    }
    result
}

#[tauri::command]
pub async fn cmd_delete_instance_backup(
    state: State<'_, AppState>,
    name: String,
    backup_filename: String,
) -> Result<(), String> {
    validate_instance_name(&name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::delete_instance_backup(&instances_dir, &name, &backup_filename)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_list_screenshots(
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<Vec<instances::ScreenshotEntry>, String> {
    validate_instance_name(&instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::list_screenshots(&instances_dir, &instance_name).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_delete_screenshot(
    state: State<'_, AppState>,
    instance_name: String,
    filename: String,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    let safe_filename = std::path::Path::new(&filename)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid filename")?
        .to_string();
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::delete_screenshot(&instances_dir, &instance_name, &safe_filename)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_read_screenshot(
    state: State<'_, AppState>,
    instance_name: String,
    filename: String,
) -> Result<String, String> {
    validate_instance_name(&instance_name)?;
    let safe_filename = std::path::Path::new(&filename)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid filename")?
        .to_string();
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::read_screenshot(&instances_dir, &instance_name, &safe_filename)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_list_packs(
    state: State<'_, AppState>,
    instance_name: String,
    pack_type: String,
) -> Result<Vec<instances::PackEntry>, String> {
    validate_instance_name(&instance_name)?;
    if !["mods", "resourcepacks", "shaderpacks", "config"].contains(&pack_type.as_str()) {
        return Err("Invalid pack_type".to_string());
    }
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::list_packs(&instances_dir, &instance_name, &pack_type).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// RAII guard that reserves an instance for any content mutation (pack
/// update/repair, backup restore). Uses the same launch registry as launching
/// and server/config edits, so two conflicting operations cannot apply files
/// at the same time.
///
/// The registry is process-local and cannot see another program editing the
/// instance; a game started outside VoidLauncher is only detected through the
/// best-effort running-state scan, which is why an unverifiable record blocks
/// the operation instead of being ignored.
pub(crate) struct InstanceMutationGuard<'a> {
    state: &'a AppState,
    instance_name: String,
    token: crate::launch_state::LaunchToken,
}

impl<'a> InstanceMutationGuard<'a> {
    pub(crate) fn acquire(state: &'a AppState, instance_name: &str) -> Result<Self, String> {
        let data_dir = state
            .config
            .lock()
            .map_err(|e| e.to_string())?
            .data_dir
            .clone();

        // A `Running` entry whose recorded process is gone is stale and must
        // not block edits forever. An identity that cannot be read counts as
        // live (fail closed).
        if state.launches.phase(instance_name) == Some(crate::launch_state::LaunchPhase::Running) {
            if let Some(identity) = state.launches.process_identity(instance_name) {
                if crate::running_state::identity_is_dead(&identity) {
                    state.launches.clear_running(instance_name);
                }
            }
        }

        // A game orphaned by a launcher restart has no in-memory entry.
        let scan = crate::running_state::scan_games(&data_dir);
        if scan
            .unverified
            .iter()
            .any(|game| game.instance == instance_name)
        {
            return Err(format!(
                "Cannot modify instance '{}': the launcher cannot verify the game process recorded for it. Close the game manually, then try again.",
                instance_name
            ));
        }
        for game in &scan.confirmed {
            state
                .launches
                .adopt_running(&game.instance, game.identity());
        }

        let token = state
            .launches
            .begin_edit(instance_name)
            .map_err(|busy| {
                use crate::launch_state::LaunchBusy;
                let reason = match busy {
                    LaunchBusy::Running => "Minecraft is currently running",
                    LaunchBusy::Starting => "Minecraft is still starting",
                    LaunchBusy::Editing => "another operation is already modifying it",
                    LaunchBusy::Preparing => "it is still being installed or prepared",
                };
                format!(
                    "Cannot modify instance '{}': {}. Close the game or wait for the other operation to finish.",
                    instance_name, reason
                )
            })?;
        Ok(Self {
            state,
            instance_name: instance_name.to_string(),
            token,
        })
    }
}

impl Drop for InstanceMutationGuard<'_> {
    fn drop(&mut self) {
        self.state.launches.release(&self.instance_name, self.token);
    }
}

/// Reserve an instance for a world-file mutation.
///
/// `ensure_instance_not_running` produces the friendlier "close the game"
/// message for an already-running instance, but the following registry guard
/// is the atomic part: a launch that starts after the check makes `begin_edit`
/// fail, and a launch cannot start once `begin_edit` has succeeded. The guard
/// is held across the `spawn_blocking` filesystem operation by every caller.
fn acquire_world_mutation_guard<'a>(
    state: &'a AppState,
    instance_name: &str,
) -> Result<InstanceMutationGuard<'a>, String> {
    ensure_instance_not_running(state, instance_name)?;
    InstanceMutationGuard::acquire(state, instance_name)
}

/// RAII guard that reserves an instance for a config/options modification so
/// a game launch cannot start concurrently (and vice versa).
struct InstanceConfigGuard<'a> {
    state: &'a AppState,
    instance_name: String,
    token: crate::launch_state::LaunchToken,
}

impl<'a> InstanceConfigGuard<'a> {
    fn acquire(
        state: &'a AppState,
        data_dir: &std::path::Path,
        instance_name: &str,
    ) -> Result<Self, String> {
        // A game orphaned by a launcher restart has no in-memory entry: adopt
        // it from its pid file first, so the launch registry refuses the edit.
        // Only verified identities are adopted; an unverifiable record blocks
        // the edit instead (its world could be live).
        let scan = crate::running_state::scan_games(data_dir);
        for game in &scan.confirmed {
            state
                .launches
                .adopt_running(&game.instance, game.identity());
        }
        if scan.unverified.iter().any(|g| g.instance == instance_name) {
            return Err(
                "Cannot modify resource packs: the launcher cannot verify the game process recorded for this instance"
                    .to_string(),
            );
        }
        let token = state
            .launches
            .begin_edit(instance_name)
            .map_err(|_| "Cannot modify resource packs while Minecraft is running".to_string())?;
        Ok(Self {
            state,
            instance_name: instance_name.to_string(),
            token,
        })
    }
}

impl Drop for InstanceConfigGuard<'_> {
    fn drop(&mut self) {
        self.state.launches.release(&self.instance_name, self.token);
    }
}

#[tauri::command]
pub async fn cmd_set_resource_pack_enabled(
    state: State<'_, AppState>,
    instance_name: String,
    filename: String,
    enabled: bool,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    let (data_dir, instances_dir) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (config.data_dir.clone(), config.instances_dir())
    };

    let _guard = InstanceConfigGuard::acquire(state.inner(), &data_dir, &instance_name)?;

    tauri::async_runtime::spawn_blocking(move || {
        instances::set_resource_pack_enabled(&instances_dir, &instance_name, &filename, enabled)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_set_resource_packs_order(
    state: State<'_, AppState>,
    instance_name: String,
    filenames: Vec<String>,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    let (data_dir, instances_dir) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (config.data_dir.clone(), config.instances_dir())
    };

    let _guard = InstanceConfigGuard::acquire(state.inner(), &data_dir, &instance_name)?;

    tauri::async_runtime::spawn_blocking(move || {
        instances::set_resource_packs_order(&instances_dir, &instance_name, &filenames)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_get_pack_icon(
    state: State<'_, AppState>,
    instance_name: String,
    pack_type: String,
    filename: String,
) -> Result<Option<String>, String> {
    validate_instance_name(&instance_name)?;
    if !["mods", "resourcepacks", "shaderpacks", "config"].contains(&pack_type.as_str()) {
        return Err("Invalid pack_type".to_string());
    }
    let safe_filename = std::path::Path::new(&filename)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid filename")?
        .to_string();
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        instances::read_pack_icon(&instances_dir, &instance_name, &pack_type, &safe_filename)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Start watching the content folders of `instance_name`, replacing any
/// existing watcher. Shared by the Tauri command and by commands that pause
/// the watcher while moving the instance directory.
fn arm_pack_watcher(app: &AppHandle, state: &AppState, instance_name: &str) -> Result<(), String> {
    validate_instance_name(instance_name)?;
    use notify::RecursiveMode;
    use notify_debouncer_mini::new_debouncer;

    let mc_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        let instance = instances::get_instance(&config.instances_dir(), instance_name)
            .map_err(|e| e.to_string())?;
        instance.minecraft_dir(&config.instances_dir())
    };

    // Watch each content subfolder
    let watch_paths: Vec<std::path::PathBuf> = ["mods", "resourcepacks", "shaderpacks"]
        .iter()
        .map(|s| mc_dir.join(s))
        .filter(|p| p.exists())
        .collect();

    let app_clone = app.clone();
    let instance_for_closure = instance_name.to_string();
    let mut debouncer = new_debouncer(
        std::time::Duration::from_millis(300),
        move |res: Result<Vec<notify_debouncer_mini::DebouncedEvent>, notify::Error>| {
            if let Ok(events) = res {
                if events.is_empty() {
                    return;
                }
                let mut changed: Vec<String> = Vec::new();
                for ev in events {
                    let path_str = ev.path.to_string_lossy().to_string();
                    if path_str.contains("resourcepacks") {
                        changed.push("resourcepacks".to_string());
                    } else if path_str.contains("shaderpacks") {
                        changed.push("shaderpacks".to_string());
                    } else if path_str.contains("mods") {
                        changed.push("mods".to_string());
                    }
                }
                changed.sort();
                changed.dedup();
                for sub in changed {
                    let _ = app_clone.emit(
                        "instance_dir_changed",
                        serde_json::json!({
                            "instance": instance_for_closure.clone(),
                            "subfolder": sub,
                        }),
                    );
                }
            }
        },
    )
    .map_err(|e| e.to_string())?;

    for path in &watch_paths {
        debouncer
            .watcher()
            .watch(path, RecursiveMode::NonRecursive)
            .map_err(|e| e.to_string())?;
    }

    // Replace any existing watcher
    let mut watcher_slot = state.pack_watcher.lock().map_err(|e| e.to_string())?;
    *watcher_slot = Some(crate::PackWatcherHandle {
        instance_name: instance_name.to_string(),
        _debouncer: debouncer,
    });

    Ok(())
}

/// Drop the content watcher if it belongs to `instance_name`, returning
/// whether one was stopped.
///
/// `notify` keeps handles open on the watched `mods`, `resourcepacks` and
/// `shaderpacks` directories. On Windows that blocks renaming or deleting the
/// parent instance directory with `os error 5` (access denied), so every
/// operation that moves an instance directory calls this first.
fn stop_pack_watcher_in_slot(
    slot: &mut Option<crate::PackWatcherHandle>,
    instance_name: &str,
) -> bool {
    let matches = slot
        .as_ref()
        .is_some_and(|handle| handle.instance_name == instance_name);
    if matches {
        *slot = None;
    }
    matches
}

fn stop_pack_watcher_for(state: &AppState, instance_name: &str) -> Result<bool, String> {
    let mut watcher_slot = state.pack_watcher.lock().map_err(|e| e.to_string())?;
    Ok(stop_pack_watcher_in_slot(&mut watcher_slot, instance_name))
}

#[tauri::command]
pub fn cmd_watch_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<(), String> {
    arm_pack_watcher(&app, state.inner(), &instance_name)
}

#[tauri::command]
pub fn cmd_unwatch_instance(state: State<'_, AppState>) -> Result<(), String> {
    let mut watcher_slot = state.pack_watcher.lock().map_err(|e| e.to_string())?;
    *watcher_slot = None; // Drop the debouncer, stopping the watcher
    Ok(())
}

#[tauri::command]
pub fn cmd_open_instance_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_name: String,
    subfolder: Option<String>,
) -> Result<(), String> {
    validate_instance_name(&instance_name)?;
    const ALLOWED: &[&str] = &[
        "mods",
        "resourcepacks",
        "shaderpacks",
        "config",
        "screenshots",
        "saves",
        "logs",
        "",
    ];
    let sub = subfolder
        .as_deref()
        .unwrap_or("")
        .trim_matches('/')
        .trim_matches('\\');
    if !ALLOWED.iter().any(|s| s.eq_ignore_ascii_case(sub)) {
        return Err(format!("Subfolder '{}' is not allowed.", sub));
    }
    if sub.contains("..") || sub.contains('\0') {
        return Err("Subfolder contains invalid characters.".to_string());
    }
    let config = state.config.lock().map_err(|e| e.to_string())?;
    let instance = instances::get_instance(&config.instances_dir(), &instance_name)
        .map_err(|e| e.to_string())?;
    let dir = if sub.is_empty() {
        instance.dir(&config.instances_dir())
    } else {
        instance.minecraft_dir(&config.instances_dir()).join(sub)
    };
    let _ = std::fs::create_dir_all(&dir);
    let path_str = dir.to_string_lossy().to_string();
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(&path_str, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cmd_get_instance_dir(
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<String, String> {
    validate_instance_name(&instance_name)?;
    let instances_dir = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        config.instances_dir()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let instance =
            instances::get_instance(&instances_dir, &instance_name).map_err(|e| e.to_string())?;
        Ok(instance
            .minecraft_dir(&instances_dir)
            .to_string_lossy()
            .to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_check_instance_installed(
    state: State<'_, AppState>,
    instance_name: String,
) -> Result<bool, String> {
    validate_instance_name(&instance_name)?;
    let (instances_dir, versions_dir) = {
        let config = state.config.lock().map_err(|e| e.to_string())?;
        (config.instances_dir(), config.versions_dir())
    };
    tauri::async_runtime::spawn_blocking(move || {
        let instance =
            instances::get_instance(&instances_dir, &instance_name).map_err(|e| e.to_string())?;

        let version_jar = versions_dir.join(&instance.mc_version).join("client.jar");
        // Fallback: check for old {version}.jar
        if !version_jar.exists() {
            let old_jar = versions_dir
                .join(&instance.mc_version)
                .join(format!("{}.jar", instance.mc_version));
            if old_jar.exists() {
                std::fs::rename(&old_jar, &version_jar).ok();
            }
        }

        let version_json = versions_dir
            .join(&instance.mc_version)
            .join(format!("{}.json", instance.mc_version));

        Ok(version_jar.exists() && version_json.exists())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod instance_name_tests {
    use super::stop_pack_watcher_in_slot;
    use super::validate_instance_name;
    use super::validate_world_name;

    fn temp_dir(prefix: &str) -> std::path::PathBuf {
        let unique = format!(
            "voidlauncher-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock before unix epoch")
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn test_app_state(temp: &std::path::Path) -> crate::AppState {
        crate::AppState {
            config: std::sync::Mutex::new(crate::AppConfig {
                data_dir: temp.to_path_buf(),
                ..crate::AppConfig::default()
            }),
            auth_state: std::sync::Mutex::new(crate::auth::AuthState::default()),
            launches: crate::launch_state::LaunchRegistry::new(),
            pack_watcher: std::sync::Mutex::new(None),
            active_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            room_state: std::sync::Arc::new(crate::rooms::room_state::RoomStateManager::new(temp)),
            tailscale: crate::rooms::tailscale::TailscaleManager::new(temp.to_path_buf()),
            cache_gate: crate::cache_gate::new_cache_gate(),
        }
    }

    /// Build a real content watcher on `path`, mirroring what
    /// `arm_pack_watcher` stores in `AppState::pack_watcher`.
    fn test_watcher(path: &std::path::Path, instance_name: &str) -> crate::PackWatcherHandle {
        let mut debouncer = notify_debouncer_mini::new_debouncer(
            std::time::Duration::from_millis(100),
            |_res: Result<Vec<notify_debouncer_mini::DebouncedEvent>, notify::Error>| {},
        )
        .expect("create debouncer");
        debouncer
            .watcher()
            .watch(path, notify::RecursiveMode::NonRecursive)
            .expect("watch test directory");
        crate::PackWatcherHandle {
            instance_name: instance_name.to_string(),
            _debouncer: debouncer,
        }
    }

    #[test]
    fn an_import_in_progress_blocks_launch_delete_and_edit() {
        let temp = temp_dir("prepare_guard_test");
        let config = crate::AppConfig {
            data_dir: temp.clone(),
            ..crate::AppConfig::default()
        };
        let state = crate::AppState {
            config: std::sync::Mutex::new(config),
            auth_state: std::sync::Mutex::new(crate::auth::AuthState::default()),
            launches: crate::launch_state::LaunchRegistry::new(),
            pack_watcher: std::sync::Mutex::new(None),
            active_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            room_state: std::sync::Arc::new(crate::rooms::room_state::RoomStateManager::new(&temp)),
            tailscale: crate::rooms::tailscale::TailscaleManager::new(temp.clone()),
            cache_gate: crate::cache_gate::new_cache_gate(),
        };

        let import = state
            .launches
            .prepare_guard("Pack")
            .expect("an import owns the slot");

        // The UI Play path (cmd_launch_game) uses begin_launch through
        // LaunchReservation; the backend mutation path uses begin_edit.
        assert!(state.launches.begin_launch("pack").is_err());
        let err = match super::InstanceMutationGuard::acquire(&state, "Pack") {
            Ok(_) => panic!("delete/rename must be refused during import"),
            Err(e) => e,
        };
        assert!(err.contains("installed or prepared"), "got: {err}");
        let err = super::ensure_instance_not_running(&state, "Pack")
            .expect_err("the user-facing delete check must explain the setup state");
        assert!(err.contains("installed or prepared"), "got: {err}");

        drop(import);
        assert!(super::InstanceMutationGuard::acquire(&state, "Pack").is_ok());
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn instance_config_guard_mutually_exclusive_with_running_instances() {
        let temp = temp_dir("guard_test");
        let config = crate::AppConfig::default();
        let state = crate::AppState {
            config: std::sync::Mutex::new(config),
            auth_state: std::sync::Mutex::new(crate::auth::AuthState::default()),
            launches: crate::launch_state::LaunchRegistry::new(),
            pack_watcher: std::sync::Mutex::new(None),
            active_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            room_state: std::sync::Arc::new(crate::rooms::room_state::RoomStateManager::new(&temp)),
            tailscale: crate::rooms::tailscale::TailscaleManager::new(temp.clone()),
            cache_gate: crate::cache_gate::new_cache_gate(),
        };
        let instance = "test_guard_inst";

        // 1. Acquire config guard
        let guard = super::InstanceConfigGuard::acquire(&state, &temp, instance)
            .expect("should acquire guard");

        // 2. While guard is held, the instance is reserved (as an edit)
        assert!(state.launches.is_busy(instance));

        // 3. Trying to acquire a second config guard or launch reservation should fail
        let second_guard = super::InstanceConfigGuard::acquire(&state, &temp, instance);
        assert!(
            second_guard.is_err(),
            "Second guard must be rejected while first is held"
        );
        assert!(
            state.launches.begin_launch(instance).is_err(),
            "A launch must not start while the instance is being modified"
        );

        // 4. Drop guard -> slot is released
        drop(guard);
        assert!(!state.launches.is_busy(instance));

        // 5. Now it can be acquired again
        let re_guard = super::InstanceConfigGuard::acquire(&state, &temp, instance);
        assert!(re_guard.is_ok());

        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn world_mutation_guard_is_mutually_exclusive_with_a_launch() {
        let temp = temp_dir("world_guard_test");
        let state = test_app_state(&temp);

        let guard = super::acquire_world_mutation_guard(&state, "Worlds")
            .expect("a free instance must allow the world mutation");
        assert!(
            state.launches.begin_launch("Worlds").is_err(),
            "a launch must not start while a world operation owns the instance"
        );
        drop(guard);

        let token = state
            .launches
            .begin_launch("Worlds")
            .expect("the world guard released its slot");
        let err = match super::acquire_world_mutation_guard(&state, "Worlds") {
            Ok(_) => panic!("a starting launch must block the world operation"),
            Err(e) => e,
        };
        assert!(err.contains("still starting"), "got: {err}");
        state.launches.release("Worlds", token);

        assert!(
            super::acquire_world_mutation_guard(&state, "Worlds").is_ok(),
            "the world operation must be possible after the launch slot is released"
        );
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn concurrent_world_mutation_and_launch_cannot_both_reserve_the_instance() {
        let temp = temp_dir("world_guard_race");
        let state = test_app_state(&temp);
        let barrier = std::sync::Barrier::new(2);
        let reservations_acquired = std::sync::Barrier::new(2);

        let (launch_won, world_won) = std::thread::scope(|scope| {
            let launch = scope.spawn(|| {
                barrier.wait();
                let reservation = state.launches.begin_launch("Worlds");
                let won = reservation.is_ok();
                // Keep a successful reservation until the other operation has
                // attempted its acquisition. Otherwise the world guard is
                // dropped at the end of `.is_ok()` and the test can observe
                // both operations succeeding sequentially.
                reservations_acquired.wait();
                if let Ok(token) = reservation {
                    state.launches.release("Worlds", token);
                }
                won
            });
            let world = scope.spawn(|| {
                barrier.wait();
                let reservation = super::acquire_world_mutation_guard(&state, "Worlds");
                let won = reservation.is_ok();
                reservations_acquired.wait();
                drop(reservation);
                won
            });
            (
                launch.join().expect("launch thread"),
                world.join().expect("world thread"),
            )
        });

        assert_ne!(
            launch_won, world_won,
            "exactly one of the launch and the world operation must reserve the instance"
        );
        assert!(
            !state.launches.is_busy("Worlds"),
            "the winning operation must release its reservation after the test"
        );
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn accepts_valid_names() {
        assert!(validate_instance_name("MyInstance").is_ok());
        assert!(validate_instance_name("survival-2024").is_ok());
        assert!(validate_instance_name("modded_1.20").is_ok());
        assert!(validate_instance_name("My World").is_ok());
    }

    #[test]
    fn accepts_unicode_names() {
        // Cyrillic
        assert!(validate_instance_name("Мой Мир").is_ok());
        assert!(validate_instance_name("Выживание").is_ok());
        // CJK
        assert!(validate_instance_name("我的世界").is_ok());
        // Emoji
        assert!(validate_instance_name("Craft ⛏").is_ok());
    }

    #[test]
    fn rejects_windows_special_chars() {
        assert!(validate_instance_name("foo<bar").is_err());
        assert!(validate_instance_name("foo>bar").is_err());
        assert!(validate_instance_name("foo:bar").is_err());
        assert!(validate_instance_name("foo\"bar").is_err());
        assert!(validate_instance_name("foo|bar").is_err());
        assert!(validate_instance_name("foo?bar").is_err());
        assert!(validate_instance_name("foo*bar").is_err());
    }

    #[test]
    fn rejects_control_chars() {
        assert!(validate_instance_name("foo\nbar").is_err());
        assert!(validate_instance_name("foo\tbar").is_err());
        assert!(validate_instance_name("foo\rbar").is_err());
    }

    #[test]
    fn rejects_path_traversal() {
        assert!(validate_instance_name("..").is_err());
        assert!(validate_instance_name("../etc/passwd").is_err());
        assert!(validate_instance_name("a/..").is_err());
        assert!(validate_instance_name("a\\..").is_err());
        assert!(validate_instance_name("foo/bar").is_err());
        assert!(validate_instance_name("foo\\bar").is_err());
        assert!(validate_instance_name("foo\0bar").is_err());
    }

    #[test]
    fn rejects_dot_prefix() {
        assert!(validate_instance_name(".hidden").is_err());
        assert!(validate_instance_name(".").is_err());
    }

    #[test]
    fn rejects_reserved_windows_names() {
        assert!(validate_instance_name("CON").is_err());
        assert!(validate_instance_name("con").is_err());
        assert!(validate_instance_name("COM1").is_err());
        assert!(validate_instance_name("LPT9").is_err());
    }

    #[test]
    fn rejects_too_long() {
        let long = "a".repeat(65);
        assert!(validate_instance_name(&long).is_err());
    }

    #[test]
    fn rejects_empty() {
        assert!(validate_instance_name("").is_err());
        assert!(validate_instance_name("   ").is_err());
    }

    #[test]
    fn world_names_allow_freeform_but_still_reject_traversal() {
        // World/save names are free-form: a single char and a leading dot are
        // both legitimate (unlike instance names which need 3+ and no dot).
        assert!(validate_world_name("A").is_ok());
        assert!(validate_world_name(".hidden").is_ok());
        assert!(validate_world_name("My World").is_ok());
        assert!(validate_world_name("1").is_ok());
        // Security invariants must still hold: never escape the saves dir.
        assert!(validate_world_name("..").is_err());
        assert!(validate_world_name(".").is_err());
        assert!(validate_world_name("../escape").is_err());
        assert!(validate_world_name("a\\..").is_err());
        assert!(validate_world_name("a/b").is_err());
        assert!(validate_world_name("a\\b").is_err());
        assert!(validate_world_name("a\0b").is_err());
        assert!(validate_world_name("foo:bar").is_err());
        assert!(validate_world_name("CON").is_err());
    }

    #[test]
    fn stopping_watcher_keeps_a_watcher_for_another_instance() {
        let dir = temp_dir("watcher-other");
        let mods = dir.join("mods");
        std::fs::create_dir_all(&mods).expect("create mods dir");
        let mut slot = Some(test_watcher(&mods, "Watched"));

        assert!(!stop_pack_watcher_in_slot(&mut slot, "Other"));
        assert!(slot.is_some(), "a watcher for another instance must stay");
        assert!(stop_pack_watcher_in_slot(&mut slot, "Watched"));
        assert!(slot.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn stopping_watcher_unblocks_instance_directory_rename() {
        let dir = temp_dir("watcher-rename");
        let instances_dir = dir.join("instances");
        let instance_dir = instances_dir.join("Watched");
        let mods = instance_dir.join(".minecraft").join("mods");
        std::fs::create_dir_all(&mods).expect("create instance dirs");
        let renamed = instances_dir.join(".restore-old");
        let mut slot = Some(test_watcher(&mods, "Watched"));

        // The open directory handle inside the instance must block the move;
        // this is the Windows behaviour that broke restore.
        let blocked = std::fs::rename(&instance_dir, &renamed);
        assert!(
            blocked.is_err(),
            "rename unexpectedly succeeded while the watcher was alive"
        );
        assert_eq!(blocked.unwrap_err().raw_os_error(), Some(5));

        assert!(!stop_pack_watcher_in_slot(&mut slot, "Other"));
        let blocked = std::fs::rename(&instance_dir, &renamed);
        assert!(blocked.is_err(), "non-matching watcher must stay active");

        assert!(stop_pack_watcher_in_slot(&mut slot, "Watched"));
        std::fs::rename(&instance_dir, &renamed)
            .expect("rename must succeed after the watcher is stopped");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// In-use protection: an instance that is still *preparing* a launch must be
/// treated like a running one by destructive operations.
#[cfg(test)]
mod instance_use_tests {
    use super::{ensure_instance_not_running, InstanceMutationGuard};

    fn temp_dir(prefix: &str) -> std::path::PathBuf {
        let unique = format!(
            "voidlauncher-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock before unix epoch")
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn test_state(temp: std::path::PathBuf) -> crate::AppState {
        crate::AppState {
            config: std::sync::Mutex::new(crate::AppConfig::default()),
            auth_state: std::sync::Mutex::new(crate::auth::AuthState::default()),
            launches: crate::launch_state::LaunchRegistry::new(),
            pack_watcher: std::sync::Mutex::new(None),
            active_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            room_state: std::sync::Arc::new(crate::rooms::room_state::RoomStateManager::new(&temp)),
            tailscale: crate::rooms::tailscale::TailscaleManager::new(temp),
            cache_gate: crate::cache_gate::new_cache_gate(),
        }
    }

    #[test]
    fn a_starting_launch_blocks_instance_edits() {
        let temp = temp_dir("guard_starting");
        let state = test_state(temp.clone());
        let instance = "test_starting_inst";

        // `cmd_launch_game` reserved the instance and is still preparing it.
        let reservation = state.launches.begin_launch(instance).expect("reserve");

        // Deleting/copying the instance must be refused while preparing.
        let message = ensure_instance_not_running(&state, instance)
            .expect_err("a preparing instance is still in use");
        assert!(message.contains("still starting"), "got: {message}");
        assert!(
            InstanceMutationGuard::acquire(&state, instance).is_err(),
            "the atomic delete/edit guard must also refuse a preparing launch"
        );

        // Once the launch finishes (or fails), the instance is editable again.
        assert!(state.launches.release(instance, reservation));
        assert!(ensure_instance_not_running(&state, instance).is_ok());

        let _ = std::fs::remove_dir_all(&temp);
    }
}

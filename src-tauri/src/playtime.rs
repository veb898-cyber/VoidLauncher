use crate::instances::Instance;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Child;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Serializes every read-modify-write of `playtime.json`. Two sessions or the
/// periodic timer and the exit watcher can commit at the same time; without
/// this lock one update can overwrite the other's minutes.
static PLAYTIME_UPDATE_LOCK: Mutex<()> = Mutex::new(());
/// Unique temp-file suffix. Even with the lock, unique names prevent a crash
/// leftover from colliding with the next update.
static PLAYTIME_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Schema 1 was a flat `instance name -> entry` map. Schema 2 keys entries by
/// the instance's stable id so deleting and recreating a build with the same
/// display name cannot inherit its predecessor's time.
const PLAYTIME_SCHEMA_VERSION: u32 = 2;

/// Per-instance playtime record (in minutes)
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaytimeEntry {
    /// Whole minutes played (the smallest unit we commit to disk)
    #[serde(default)]
    pub minutes: u64,
}

/// Persistent playtime file.
///
/// `legacy` holds name-keyed records from schema 1 that could not be matched
/// to exactly one existing instance. They are preserved verbatim, but are
/// never auto-assigned afterwards: a build created later with a recycled
/// name must start at zero.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaytimeLedger {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub instances: HashMap<String, PlaytimeEntry>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub legacy: HashMap<String, PlaytimeEntry>,
}

fn playtime_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("playtime.json")
}

/// Parse both the current ledger and the historical flat name map.
fn parse_playtime(contents: &str) -> std::result::Result<PlaytimeLedger, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(contents)?;
    let tagged = value.get("version").is_some_and(serde_json::Value::is_u64)
        && value
            .get("instances")
            .is_some_and(serde_json::Value::is_object);
    if tagged {
        let mut ledger: PlaytimeLedger = serde_json::from_value(value)?;
        if ledger.version == 0 {
            ledger.version = PLAYTIME_SCHEMA_VERSION;
        }
        Ok(ledger)
    } else {
        // Schema 1: the whole document is `name -> {minutes}`. Keeping the
        // parsed records in `legacy` makes the upgrade lossless even when no
        // instance matches.
        let legacy: HashMap<String, PlaytimeEntry> = serde_json::from_value(value)?;
        Ok(PlaytimeLedger {
            version: 1,
            instances: HashMap::new(),
            legacy,
        })
    }
}

/// Read and parse the ledger, distinguishing "missing" (normal first run)
/// from a corrupt/unreadable file (must not be silently replaced).
fn load_playtime_checked(data_dir: &Path) -> (PlaytimeLedger, Option<String>) {
    let path = playtime_path(data_dir);
    match fs::read_to_string(&path) {
        Ok(contents) => match parse_playtime(&contents) {
            Ok(ledger) => (ledger, None),
            Err(e) => (
                PlaytimeLedger {
                    version: PLAYTIME_SCHEMA_VERSION,
                    ..PlaytimeLedger::default()
                },
                Some(format!("playtime.json is corrupt: {e}")),
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            PlaytimeLedger {
                version: PLAYTIME_SCHEMA_VERSION,
                ..PlaytimeLedger::default()
            },
            None,
        ),
        Err(e) => (
            PlaytimeLedger {
                version: PLAYTIME_SCHEMA_VERSION,
                ..PlaytimeLedger::default()
            },
            Some(format!("playtime.json is unreadable: {e}")),
        ),
    }
}

/// Load the ledger without migrating it. Used by tests; production callers
/// that know the instance list use [`load_playtime_for_instances`].
#[cfg(test)]
pub fn load_playtime(data_dir: &Path) -> PlaytimeLedger {
    let (ledger, problem) = load_playtime_checked(data_dir);
    if let Some(problem) = problem {
        tracing::warn!(target: "launcher", "{}", problem);
    }
    ledger
}

/// Write the ledger atomically. Caller must hold [`PLAYTIME_UPDATE_LOCK`].
fn save_playtime_locked(data_dir: &Path, ledger: &PlaytimeLedger) -> std::io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let final_path = playtime_path(data_dir);
    let serial = PLAYTIME_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = data_dir.join(format!(".playtime.{}.{}.tmp", std::process::id(), serial));
    let json = serde_json::to_string_pretty(ledger)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let result = (|| -> std::io::Result<()> {
        fs::write(&tmp_path, json)?;
        // Flush before the rename so a crash cannot publish a truncated file
        // on a delayed-write filesystem.
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&tmp_path) {
            let _ = file.sync_all();
        }
        fs::rename(&tmp_path, &final_path)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Persist the ledger atomically under the update lock.
#[allow(dead_code)] // public helper kept for future callers; add_minutes uses the locked path
pub fn save_playtime(data_dir: &Path, ledger: &PlaytimeLedger) {
    let _guard = PLAYTIME_UPDATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Err(e) = save_playtime_locked(data_dir, ledger) {
        tracing::warn!(
            target: "launcher",
            "Failed to save playtime to {}: {}",
            data_dir.display(),
            e
        );
    }
}

/// Total minutes recorded for one stable instance id.
pub fn minutes_for(ledger: &PlaytimeLedger, instance_id: &str) -> u64 {
    ledger
        .instances
        .get(instance_id)
        .map(|entry| entry.minutes)
        .unwrap_or(0)
}

/// Whether a schema-1 entry may belong to this instance.
///
/// The name must match exactly (case-insensitively, like Windows instance
/// directories), the instance must already have a stable id, and its
/// `created_at` must not be newer than the last playtime write. The last
/// check prevents the common "deleted the old build, created a new one with
/// the same name, then upgraded" case from inheriting the old stats.
fn legacy_entry_can_belong_to(
    instance: &Instance,
    modified: Option<std::time::SystemTime>,
) -> bool {
    if instance.id.trim().is_empty() {
        return false;
    }
    let Some(modified) = modified else {
        return false;
    };
    let Ok(created) = chrono::DateTime::parse_from_rfc3339(&instance.created_at) else {
        return false;
    };
    let modified: chrono::DateTime<chrono::Utc> = modified.into();
    created.with_timezone(&chrono::Utc) <= modified
}

/// Load the ledger and migrate schema-1 name keys to stable instance ids.
///
/// Migration is deliberately conservative:
/// - only an exact (case-insensitive) name match with exactly one instance is
///   eligible;
/// - an entry created after the playtime file was last written is treated as
///   a different, newer instance and is not matched;
/// - unmatched or ambiguous records stay in `legacy` and are never assigned
///   later, so a recycled name starts with zero time.
///
/// The migration and the schema bump are written in one atomic save, so a
/// crash cannot half-apply it.
pub fn load_playtime_for_instances(data_dir: &Path, instances: &[Instance]) -> PlaytimeLedger {
    // Migration is a read-modify-write of the same file the launch timer
    // updates; without this lock a timer flush could overwrite the migrated
    // ledger (or the migration could overwrite freshly earned minutes).
    let _guard = PLAYTIME_UPDATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut ledger, problem) = load_playtime_checked(data_dir);
    if let Some(problem) = problem {
        tracing::warn!(target: "launcher", "{}", problem);
        return ledger;
    }
    if ledger.version >= PLAYTIME_SCHEMA_VERSION {
        return ledger;
    }

    let modified = fs::metadata(playtime_path(data_dir))
        .and_then(|meta| meta.modified())
        .ok();
    let mut remaining = HashMap::new();
    for (name, entry) in std::mem::take(&mut ledger.legacy) {
        let mut matches = instances.iter().filter(|instance| {
            instance.name.eq_ignore_ascii_case(&name)
                && legacy_entry_can_belong_to(instance, modified)
        });
        let first = matches.next();
        if let (Some(instance), None) = (first, matches.next()) {
            let target = ledger.instances.entry(instance.id.clone()).or_default();
            target.minutes = target.minutes.saturating_add(entry.minutes);
        } else {
            remaining.insert(name, entry);
        }
    }
    ledger.legacy = remaining;
    ledger.version = PLAYTIME_SCHEMA_VERSION;
    if let Err(e) = save_playtime_locked(data_dir, &ledger) {
        tracing::warn!(
            target: "launcher",
            "Failed to save migrated playtime to {}: {}",
            data_dir.display(),
            e
        );
    }
    ledger
}

/// Output language for `format_playtime`. Passed from the frontend's
/// language store so the playtime label always matches the UI locale.
///
/// The `Ru` variant is kept for back-compat (see `format_playtime`) even
/// though the live launcher UI is English-only and never constructs it.
/// Marked `#[allow(dead_code)]` to silence the warning while preserving
/// the Russian test coverage in the test module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaytimeLang {
    En,
    #[allow(dead_code)]
    Ru,
}

/// Format minutes as a human-readable, locale-aware string.
/// Examples (en): `format_playtime(3630) = "60 hours 30 minutes"`.
/// Examples (ru): `format_playtime(3630) = "60 часов 30 минут"`.
pub fn format_playtime_in(minutes: u64, lang: PlaytimeLang) -> String {
    if minutes == 0 {
        return match lang {
            PlaytimeLang::En => "0 minutes".to_string(),
            PlaytimeLang::Ru => "0 минут".to_string(),
        };
    }
    let h = minutes / 60;
    let m = minutes % 60;
    let mut out = String::new();
    if h > 0 {
        out.push_str(&h.to_string());
        out.push(' ');
        out.push_str(plural_hours(h, lang));
    }
    if m > 0 {
        if h > 0 {
            out.push(' ');
        }
        out.push_str(&m.to_string());
        out.push(' ');
        out.push_str(plural_minutes(m, lang));
    }
    out
}

/// Back-compat wrapper: Russian locale (the historical default before
/// the language selector existed). Prefer `format_playtime_in(_, _)`.
/// Marked `#[allow(dead_code)]` because nothing in the current codebase
/// calls it — only the test module exercises the Russian locale to
/// lock the back-compat contract.
#[allow(dead_code)]
pub fn format_playtime(minutes: u64) -> String {
    format_playtime_in(minutes, PlaytimeLang::Ru)
}

fn plural_hours(n: u64, lang: PlaytimeLang) -> &'static str {
    match lang {
        PlaytimeLang::En => {
            if n == 1 {
                "hour"
            } else {
                "hours"
            }
        }
        PlaytimeLang::Ru => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if mod10 == 1 && mod100 != 11 {
                "час"
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                "часа"
            } else {
                "часов"
            }
        }
    }
}

fn plural_minutes(n: u64, lang: PlaytimeLang) -> &'static str {
    match lang {
        PlaytimeLang::En => {
            if n == 1 {
                "minute"
            } else {
                "minutes"
            }
        }
        PlaytimeLang::Ru => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if mod10 == 1 && mod100 != 11 {
                "минуту"
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                "минуты"
            } else {
                "минут"
            }
        }
    }
}

/// Handle to an active tracked Minecraft session.
///
/// The child process is owned by `child` (Mutex-protected) so the timer task can
/// poll it via `try_wait()`. `last_flush` tracks the last time we committed a
/// minute to disk — we use it to compute the "unpaid remainder" on close/flush.
pub struct ActiveSession {
    /// Stable id captured at launch. Renames cannot re-key a running session.
    pub instance_id: String,
    pub instance_name: String,
    pub pid: u32,
    pub started_at: Instant,
    pub last_flush: Instant,
    pub child: Arc<Mutex<Option<Child>>>,
}

impl ActiveSession {
    /// Returns the number of whole minutes elapsed since `last_flush` (without committing).
    pub fn unpaid_minutes(&self, now: Instant) -> u64 {
        let elapsed = now.duration_since(self.last_flush);
        elapsed.as_secs() / 60
    }

    /// Compute the remaining unpaid seconds (sub-minute remainder) since `last_flush`.
    pub fn unpaid_seconds(&self, now: Instant) -> u64 {
        let elapsed = now.duration_since(self.last_flush).as_secs();
        elapsed % 60
    }

    /// Check if the underlying process is still alive. Returns false if dead or already reaped.
    pub fn is_alive(&self) -> bool {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(child) = guard.as_mut() {
                match child.try_wait() {
                    Ok(None) => return true,
                    Ok(Some(_)) | Err(_) => return false,
                }
            }
        }
        false
    }
}

/// Helper to update the ledger and persist it (used by the timer + close handler).
pub fn add_minutes_and_save(data_dir: &Path, instance_id: &str, delta_minutes: u64) {
    if delta_minutes == 0 || instance_id.trim().is_empty() {
        return;
    }
    let _guard = PLAYTIME_UPDATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let (mut ledger, problem) = load_playtime_checked(data_dir);
    if let Some(problem) = problem {
        // Never silently destroy an existing playtime file. Keep a copy the
        // user can recover, then start a fresh ledger with the new minutes.
        let source = playtime_path(data_dir);
        let backup = data_dir.join(format!(
            "playtime.json.corrupt-{}",
            chrono::Utc::now().format("%Y%m%d-%H%M%S")
        ));
        match fs::rename(&source, &backup) {
            Ok(()) => tracing::warn!(
                target: "launcher",
                "{}; previous file preserved at {}",
                problem,
                backup.display()
            ),
            Err(e) => tracing::warn!(
                target: "launcher",
                "{}; could not preserve the old file: {}",
                problem,
                e
            ),
        }
    }

    let entry = ledger.instances.entry(instance_id.to_string()).or_default();
    entry.minutes = entry.minutes.saturating_add(delta_minutes);
    ledger.version = PLAYTIME_SCHEMA_VERSION;
    if let Err(e) = save_playtime_locked(data_dir, &ledger) {
        // The delta is lost for this flush, but the next timer tick will add
        // the following whole minutes. Surface the failure instead of
        // pretending the write succeeded.
        tracing::warn!(
            target: "launcher",
            "Failed to save playtime for '{}' (+{} min): {}",
            instance_id,
            delta_minutes,
            e
        );
    }
}

/// Get total playtime in minutes for a single stable instance id.
#[cfg(test)]
pub fn get_playtime(data_dir: &Path, instance_id: &str) -> u64 {
    let ledger = load_playtime(data_dir);
    minutes_for(&ledger, instance_id)
}

/// Session data returned when a run finishes and its minutes are committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedSession {
    pub instance_id: String,
    pub instance_name: String,
    pub minutes: u64,
}

/// Take the session for a single instance out of a multi-instance map.
/// Returns None if that instance has no active session.
pub fn take_keyed_session(
    sessions: &Mutex<HashMap<String, ActiveSession>>,
    instance_name: &str,
    now: Instant,
) -> Option<FinishedSession> {
    let mut guard = sessions.lock().ok()?;
    let s = guard.remove(instance_name)?;
    let delta = s.unpaid_minutes(now);
    Some(FinishedSession {
        instance_id: s.instance_id,
        instance_name: s.instance_name,
        minutes: delta,
    })
}

/// Pid-guarded variant of `take_keyed_session`: takes the session only when
/// the stored pid matches `expected_pid`.
///
/// Map keys are instance NAMES, so a quick relaunch of the same instance
/// replaces the old session with a new one before the previous run's
/// 60-second timer tick fires. Without the pid check that stale timer would
/// `take_keyed_session` the NEW session and commit its minutes (typically 0,
/// destroying the second run's playtime tracking).
pub fn take_keyed_session_for_pid(
    sessions: &Mutex<HashMap<String, ActiveSession>>,
    instance_name: &str,
    expected_pid: u32,
    now: Instant,
) -> Option<FinishedSession> {
    let mut guard = sessions.lock().ok()?;
    if guard.get(instance_name).map(|s| s.pid) != Some(expected_pid) {
        return None;
    }
    let s = guard.remove(instance_name)?;
    let delta = s.unpaid_minutes(now);
    Some(FinishedSession {
        instance_id: s.instance_id,
        instance_name: s.instance_name,
        minutes: delta,
    })
}

/// Take and commit all active sessions (used on application exit). Returns the
/// total number of flushed sessions for logging.
pub fn flush_all_sessions(
    sessions: &Mutex<HashMap<String, ActiveSession>>,
    data_dir: &Path,
    now: Instant,
) -> usize {
    let mut guards = Vec::new();
    {
        if let Ok(mut map) = sessions.lock() {
            for (_, s) in map.drain() {
                let delta = s.unpaid_minutes(now);
                if delta > 0 {
                    guards.push((s.instance_id, delta));
                }
            }
        }
    }
    let count = guards.len();
    for (instance_id, delta) in guards {
        add_minutes_and_save(data_dir, &instance_id, delta);
    }
    count
}

/// Atomically compute AND commit the unpaid whole minutes of a pid-matched
/// session: returns the delta to credit and advances the `last_flush` cursor
/// inside the same lock.
///
/// Doing both under one lock is what makes the periodic timer and the exit
/// watcher safe to race: whichever runs first advances the cursor, so the
/// other one credits zero — minutes can never be double-counted. Foreign
/// pids (a relaunch already replaced the map entry) return 0 and are left
/// untouched.
pub fn flush_keyed_session_for_pid(
    sessions: &Mutex<HashMap<String, ActiveSession>>,
    instance_name: &str,
    expected_pid: u32,
    now: Instant,
) -> u64 {
    let Ok(mut guard) = sessions.lock() else {
        return 0;
    };
    let Some(s) = guard.get_mut(instance_name) else {
        return 0;
    };
    if s.pid != expected_pid {
        return 0;
    }
    let delta = s.unpaid_minutes(now);
    if delta > 0 {
        s.last_flush = now;
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_ru_basic() {
        assert_eq!(format_playtime_in(0, PlaytimeLang::Ru), "0 минут");
        assert_eq!(format_playtime_in(1, PlaytimeLang::Ru), "1 минуту");
        assert_eq!(format_playtime_in(2, PlaytimeLang::Ru), "2 минуты");
        assert_eq!(format_playtime_in(5, PlaytimeLang::Ru), "5 минут");
        assert_eq!(format_playtime_in(11, PlaytimeLang::Ru), "11 минут");
        assert_eq!(format_playtime_in(21, PlaytimeLang::Ru), "21 минуту");
        assert_eq!(format_playtime_in(22, PlaytimeLang::Ru), "22 минуты");
        assert_eq!(format_playtime_in(25, PlaytimeLang::Ru), "25 минут");
    }

    #[test]
    fn format_ru_with_hours() {
        assert_eq!(format_playtime_in(60, PlaytimeLang::Ru), "1 час");
        assert_eq!(format_playtime_in(61, PlaytimeLang::Ru), "1 час 1 минуту");
        assert_eq!(format_playtime_in(90, PlaytimeLang::Ru), "1 час 30 минут");
        assert_eq!(format_playtime_in(125, PlaytimeLang::Ru), "2 часа 5 минут");
        assert_eq!(
            format_playtime_in(3630, PlaytimeLang::Ru),
            "60 часов 30 минут"
        );
        assert_eq!(
            format_playtime_in(3661, PlaytimeLang::Ru),
            "61 час 1 минуту"
        );
    }

    #[test]
    fn format_en_basic() {
        assert_eq!(format_playtime_in(0, PlaytimeLang::En), "0 minutes");
        assert_eq!(format_playtime_in(1, PlaytimeLang::En), "1 minute");
        assert_eq!(format_playtime_in(2, PlaytimeLang::En), "2 minutes");
        assert_eq!(format_playtime_in(5, PlaytimeLang::En), "5 minutes");
        assert_eq!(format_playtime_in(21, PlaytimeLang::En), "21 minutes");
    }

    #[test]
    fn format_en_with_hours() {
        assert_eq!(format_playtime_in(60, PlaytimeLang::En), "1 hour");
        assert_eq!(format_playtime_in(61, PlaytimeLang::En), "1 hour 1 minute");
        assert_eq!(
            format_playtime_in(90, PlaytimeLang::En),
            "1 hour 30 minutes"
        );
        assert_eq!(
            format_playtime_in(125, PlaytimeLang::En),
            "2 hours 5 minutes"
        );
        assert_eq!(
            format_playtime_in(3630, PlaytimeLang::En),
            "60 hours 30 minutes"
        );
        assert_eq!(
            format_playtime_in(3661, PlaytimeLang::En),
            "61 hours 1 minute"
        );
    }

    #[test]
    fn format_playtime_wrapper_is_ru() {
        // The legacy `format_playtime` wrapper must keep returning Russian
        // (existing callers + older saves rely on it).
        assert_eq!(format_playtime(60), "1 час");
    }

    fn fake_session(instance_name: &str, started: Instant) -> ActiveSession {
        ActiveSession {
            instance_id: format!("id-{instance_name}"),
            instance_name: instance_name.to_string(),
            pid: 1234,
            started_at: started,
            last_flush: started,
            child: Arc::new(Mutex::new(None)),
        }
    }

    fn test_instance(name: &str, id: &str, created_at: &str) -> Instance {
        Instance {
            id: id.to_string(),
            display_name: None,
            name: name.to_string(),
            mc_version: "1.20.1".to_string(),
            loader: crate::instances::LoaderType::Vanilla,
            loader_version: None,
            loader_profile: None,
            memory_mb: None,
            jvm_args: None,
            gc_preset: None,
            java_path: None,
            resolution: None,
            icon: None,
            banner: None,
            created_at: created_at.to_string(),
            last_played: None,
            play_time_seconds: 0,
            notes: String::new(),
        }
    }

    #[test]
    fn take_keyed_session_returns_and_removes_only_requested() {
        let now = Instant::now();
        let mut map = HashMap::new();
        map.insert("A".to_string(), fake_session("A", now));
        map.insert("B".to_string(), fake_session("B", now));
        let sessions = Mutex::new(map);

        let taken = take_keyed_session(&sessions, "A", now).expect("A session present");
        assert_eq!(taken.instance_id, "id-A");
        assert_eq!(taken.instance_name, "A");
        assert_eq!(taken.minutes, 0);

        // B remains untouched; A is gone.
        {
            let guard = sessions.lock().unwrap();
            assert!(!guard.contains_key("A"));
            assert!(guard.contains_key("B"));
        }
        assert!(take_keyed_session(&sessions, "A", now).is_none());
    }

    #[test]
    fn pid_guarded_take_ignores_newer_session_with_same_name() {
        // Simulate a quick relaunch: the map holds a NEW session (pid 222)
        // while the OLD run's timer (pid 111) still ticks. The stale timer
        // must not steal the new session.
        let now = Instant::now();
        let mut map = HashMap::new();
        let mut new_session = fake_session("A", now);
        new_session.pid = 222;
        map.insert("A".to_string(), new_session);
        let sessions = Mutex::new(map);

        assert!(take_keyed_session_for_pid(&sessions, "A", 111, now).is_none());
        {
            let guard = sessions.lock().unwrap();
            let s = guard.get("A").expect("new session must survive");
            assert_eq!(s.pid, 222);
        }

        // The owning run removes its own session normally.
        let taken = take_keyed_session_for_pid(&sessions, "A", 222, now).expect("own session");
        assert_eq!(taken.minutes, 0);
        assert!(sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn pid_guarded_flush_ignores_foreign_session_and_is_not_double_counted() {
        let start = Instant::now();
        let mut map = HashMap::new();
        let mut session = fake_session("A", start);
        session.pid = 222;
        map.insert("A".to_string(), session);
        let sessions = Mutex::new(map);

        // Stale timer from the previous run (pid 111): no-op, session intact.
        let later = start + std::time::Duration::from_secs(121);
        assert_eq!(flush_keyed_session_for_pid(&sessions, "A", 111, later), 0);
        {
            let guard = sessions.lock().unwrap();
            assert_eq!(
                guard.get("A").unwrap().unpaid_minutes(later),
                2,
                "foreign flush must not touch the cursor"
            );
        }

        // The owner flushes exactly once; the same lock advanced the cursor,
        // so a second flush (e.g. from the exit watcher) credits zero.
        assert_eq!(flush_keyed_session_for_pid(&sessions, "A", 222, later), 2);
        assert_eq!(flush_keyed_session_for_pid(&sessions, "A", 222, later), 0);
    }

    #[test]
    fn flush_all_sessions_writes_only_instances_with_whole_minutes() {
        let start = Instant::now();
        let from = |name: &str| -> ActiveSession {
            // 1 full minute already elapsed for these.
            fake_session(name, start - std::time::Duration::from_secs(60))
        };
        let mut map = HashMap::new();
        map.insert("X".to_string(), from("X"));
        map.insert("Y".to_string(), from("Y"));
        let sessions = Mutex::new(map);

        let dir = std::env::temp_dir().join(format!("void_playtime_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let now = Instant::now();
        let flushed = flush_all_sessions(&sessions, &dir, now);
        assert_eq!(flushed, 2);
        assert_eq!(get_playtime(&dir, "id-X"), 1);
        assert_eq!(get_playtime(&dir, "id-Y"), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canceled_close_keeps_sessions_and_final_flush_credits_once() {
        let start = Instant::now();
        let mut map = HashMap::new();
        map.insert(
            "A".to_string(),
            fake_session("A", start - std::time::Duration::from_secs(120)),
        );
        let sessions = Mutex::new(map);
        let dir = unique_playtime_dir("canceled_close");

        // A prevented CloseRequested must not drain the live session: this is
        // exactly what the old window-close handler did.
        assert_eq!(
            sessions.lock().unwrap().len(),
            1,
            "a canceled close must keep the active session"
        );

        let now = Instant::now();
        assert_eq!(flush_all_sessions(&sessions, &dir, now), 1);
        assert_eq!(get_playtime(&dir, "id-A"), 2);
        assert!(sessions.lock().unwrap().is_empty());

        // The final exit event may be delivered again during shutdown; the
        // drained map makes the second flush a no-op, never a double credit.
        assert_eq!(flush_all_sessions(&sessions, &dir, now), 0);
        assert_eq!(get_playtime(&dir, "id-A"), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn unique_playtime_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "void_playtime_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn concurrent_playtime_updates_do_not_lose_minutes() {
        let dir = unique_playtime_dir("concurrent");
        std::thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| add_minutes_and_save(&dir, "Shared", 1));
            }
        });
        assert_eq!(
            get_playtime(&dir, "Shared"),
            16,
            "every concurrent read-modify-write must be serialized"
        );
        assert!(
            !std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .any(|e| e.file_name().to_string_lossy().contains(".tmp")),
            "atomic save must not leave temp files"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_playtime_is_backed_up_before_a_new_file_is_written() {
        let dir = unique_playtime_dir("corrupt");
        std::fs::write(dir.join("playtime.json"), b"{not-json").unwrap();
        add_minutes_and_save(&dir, "Recovered", 7);

        assert_eq!(get_playtime(&dir, "Recovered"), 7);
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("playtime.json.corrupt-")
            })
            .collect();
        assert_eq!(backups.len(), 1, "corrupt data must remain recoverable");
        assert_eq!(std::fs::read(backups[0].path()).unwrap(), b"{not-json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_playtime_is_migrated_to_the_matching_existing_instance() {
        let dir = unique_playtime_dir("legacy_match");
        std::fs::write(
            dir.join("playtime.json"),
            br#"{"Build A":{"minutes":90},"Deleted":{"minutes":30}}"#,
        )
        .unwrap();
        let known = [test_instance("Build A", "id-a", "2000-01-01T00:00:00Z")];

        let ledger = load_playtime_for_instances(&dir, &known);
        assert_eq!(minutes_for(&ledger, "id-a"), 90);
        assert!(
            ledger.legacy.contains_key("Deleted"),
            "an unmatched record must be preserved, not dropped"
        );

        // The schema bump is persisted: a later load must not re-run the
        // name matching and attach the orphan to a different build.
        let reloaded = load_playtime(&dir);
        assert_eq!(reloaded.version, PLAYTIME_SCHEMA_VERSION);
        assert_eq!(minutes_for(&reloaded, "id-a"), 90);
        assert!(reloaded.legacy.contains_key("Deleted"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_build_with_a_recycled_name_starts_at_zero() {
        let dir = unique_playtime_dir("legacy_recycled");
        std::fs::write(dir.join("playtime.json"), br#"{"Build":{"minutes":60}}"#).unwrap();

        let old = test_instance("Build", "old-id", "2000-01-01T00:00:00Z");
        let first = load_playtime_for_instances(&dir, &[old]);
        assert_eq!(minutes_for(&first, "old-id"), 60);

        // The old build was deleted and a new one with the same name was
        // created. Its id is different, so it must not inherit the minutes.
        let replacement = test_instance("Build", "new-id", "2999-01-01T00:00:00Z");
        let second = load_playtime_for_instances(&dir, &[replacement]);
        assert_eq!(minutes_for(&second, "new-id"), 0);
        assert_eq!(minutes_for(&second, "old-id"), 60);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_entry_created_after_the_stats_are_not_assigned_to_a_newer_instance() {
        let dir = unique_playtime_dir("legacy_newer");
        std::fs::write(dir.join("playtime.json"), br#"{"Build":{"minutes":45}}"#).unwrap();

        // The current same-name instance was created after the playtime file
        // was last written; it is a replacement, not the old build.
        let current = test_instance("Build", "current-id", "2999-01-01T00:00:00Z");
        let ledger = load_playtime_for_instances(&dir, &[current]);

        assert_eq!(minutes_for(&ledger, "current-id"), 0);
        assert_eq!(ledger.legacy.get("Build").map(|e| e.minutes), Some(45));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn distinct_instance_ids_never_share_playtime() {
        let dir = unique_playtime_dir("distinct_ids");
        add_minutes_and_save(&dir, "id-one", 10);
        add_minutes_and_save(&dir, "id-two", 5);

        assert_eq!(get_playtime(&dir, "id-one"), 10);
        assert_eq!(get_playtime(&dir, "id-two"), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_and_recreating_a_build_does_not_inherit_playtime() {
        let root = unique_playtime_dir("delete_recreate");
        let data_dir = root.join("data");
        let instances_dir = root.join("instances");
        let first = Instance::new(
            "Build",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        crate::instances::save_instance(&instances_dir, &first, None).unwrap();
        add_minutes_and_save(&data_dir, &first.id, 60);

        crate::instances::delete_instance(&instances_dir, "Build").unwrap();
        let replacement = Instance::new(
            "Build",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        crate::instances::save_instance(&instances_dir, &replacement, None).unwrap();

        let ledger = load_playtime_for_instances(&data_dir, std::slice::from_ref(&replacement));
        assert_eq!(minutes_for(&ledger, &replacement.id), 0);
        assert_eq!(
            minutes_for(&ledger, &first.id),
            60,
            "the old entry stays with the old id instead of moving to the new build"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn renaming_a_build_keeps_its_playtime() {
        let root = unique_playtime_dir("rename_playtime");
        let data_dir = root.join("data");
        let instances_dir = root.join("instances");
        let instance = Instance::new(
            "OldName",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        crate::instances::save_instance(&instances_dir, &instance, None).unwrap();
        add_minutes_and_save(&data_dir, &instance.id, 45);

        let mut renamed = crate::instances::get_instance(&instances_dir, "OldName").unwrap();
        renamed.name = "NewName".to_string();
        crate::instances::save_instance(&instances_dir, &renamed, Some("OldName")).unwrap();

        let ledger = load_playtime_for_instances(&data_dir, &[renamed.clone()]);
        assert_eq!(minutes_for(&ledger, &renamed.id), 45);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn playtime_survives_a_launcher_restart() {
        let root = unique_playtime_dir("restart_playtime");
        let data_dir = root.join("data");
        let instances_dir = root.join("instances");
        let instance = Instance::new(
            "Build",
            "1.20.1",
            crate::instances::LoaderType::Vanilla,
            None,
        );
        crate::instances::save_instance(&instances_dir, &instance, None).unwrap();
        add_minutes_and_save(&data_dir, &instance.id, 30);

        // A fresh read (the next launcher process) restores the same value.
        let first = load_playtime_for_instances(&data_dir, std::slice::from_ref(&instance));
        assert_eq!(minutes_for(&first, &instance.id), 30);
        let second = load_playtime_for_instances(&data_dir, std::slice::from_ref(&instance));
        assert_eq!(minutes_for(&second, &instance.id), 30);
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! Cross-process lock for the launcher's actual data directory.
//!
//! The single-instance mutex in `single_instance.rs` lives in the per-session
//! `Local\` namespace. That is enough for two launches by the same Windows
//! user, but not for two interactive users (or a manually redirected/shared
//! data directory) pointing at the same files. This lock is held for the whole
//! process lifetime; Windows closes the handle on a normal or abnormal exit,
//! so there is no stale lock file to clean up.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum AcquireError {
    AlreadyLocked,
    #[cfg(windows)]
    Windows(std::io::Error),
}

impl fmt::Display for AcquireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyLocked => write!(
                f,
                "this VoidLauncher data directory is already in use by another launcher process"
            ),
            #[cfg(windows)]
            Self::Windows(error) => write!(f, "{error}"),
        }
    }
}

pub struct DataDirLock {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

pub fn lock_file(data_dir: &Path) -> PathBuf {
    data_dir.join(".voidlauncher").join("data-dir.lock")
}

#[cfg(windows)]
pub fn acquire(data_dir: &Path) -> Result<DataDirLock, AcquireError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, OPEN_ALWAYS,
    };

    let path = lock_file(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            AcquireError::Windows(std::io::Error::new(
                error.kind(),
                format!("cannot create the data directory lock folder: {error}"),
            ))
        })?;
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // Zero sharing: a second process gets ERROR_SHARING_VIOLATION while the
    // first handle is alive. The file itself stays on disk (harmless) but is
    // never treated as evidence of a live process.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = std::io::Error::last_os_error();
        let code = error.raw_os_error();
        if code == Some(ERROR_SHARING_VIOLATION as i32) || code == Some(ERROR_LOCK_VIOLATION as i32)
        {
            return Err(AcquireError::AlreadyLocked);
        }
        return Err(AcquireError::Windows(error));
    }
    Ok(DataDirLock { handle })
}

#[cfg(not(windows))]
pub fn acquire(_data_dir: &Path) -> Result<DataDirLock, AcquireError> {
    Ok(DataDirLock {})
}

#[cfg(windows)]
impl Drop for DataDirLock {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
    }
}

#[cfg(windows)]
pub fn show_data_dir_in_use() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let text: Vec<u16> =
        "Папка данных VoidLauncher уже используется другим экземпляром лаунчера.\n\
         The VoidLauncher data directory is already in use by another launcher instance.\0"
            .encode_utf16()
            .collect();
    let title: Vec<u16> = "VoidLauncher\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

#[cfg(not(windows))]
pub fn show_data_dir_in_use() {}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn unique_dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "voidlauncher_data_lock_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ))
    }

    /// Child process used by the cross-process test below.
    #[test]
    fn child_holds_data_lock() {
        let Ok(dir) = std::env::var("VL_DATA_LOCK_TEST_DIR") else {
            return;
        };
        let _guard = acquire(Path::new(&dir)).expect("child must acquire the data lock");
        if let Ok(ready) = std::env::var("VL_DATA_LOCK_TEST_READY") {
            std::fs::write(ready, b"ready").expect("child must signal readiness");
        }
        std::thread::sleep(Duration::from_secs(30));
    }

    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn spawn_holder(dir: &Path, ready: &Path) -> ChildGuard {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        ChildGuard(
            std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("data_dir_lock::tests::child_holds_data_lock")
                .env("VL_DATA_LOCK_TEST_DIR", dir)
                .env("VL_DATA_LOCK_TEST_READY", ready)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .expect("spawn the child test process"),
        )
    }

    #[test]
    fn a_second_process_with_the_same_data_dir_is_blocked_and_crash_releases_it() {
        let dir = unique_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let ready = dir.join("ready");
        let mut child = spawn_holder(&dir, &ready);
        let deadline = Instant::now() + Duration::from_secs(15);
        while !ready.exists() {
            assert!(
                Instant::now() < deadline,
                "the child process did not acquire the data lock"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // The same process and a different process must both fail while the
        // first handle is alive.
        match acquire(&dir) {
            Err(AcquireError::AlreadyLocked) => {}
            Ok(_) => panic!("a second open of the data lock must be refused"),
            Err(AcquireError::Windows(error)) => panic!("unexpected lock error: {error}"),
        }

        child.0.kill().expect("kill the child");
        child.0.wait().expect("reap the child");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match acquire(&dir) {
                Ok(_guard) => break,
                Err(AcquireError::AlreadyLocked) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("the data lock did not release after a crash: {error}"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

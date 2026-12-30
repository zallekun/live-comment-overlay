//! Single-instance guard.
//!
//! Windows uses a named kernel mutex (`Local\...`) and an info message (mirroring the original Electron dialog).
//! Unix uses an advisory `flock` on a file in the data directory. Other platforms run without a guard.

use crate::single_instance::imp::Lock;

pub struct SingleInstance {
    _lock: Option<Lock>,
}

impl SingleInstance {
    /// Returns `None` when another instance using the same data directory is already running.
    pub fn acquire() -> Option<Self> {
        let dir = crate::settings::data_dir();
        match imp::try_acquire(&dir) {
            Ok(Some(lock)) => Some(Self { _lock: Some(lock) }),
            Ok(None) => {
                imp::notify();
                None
            }
            Err(e) => {
                // Never lock the user out because the lock file could not be created.
                eprintln!("[single-instance] gagal memasang kunci: {e}");
                Some(Self { _lock: None })
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::path::Path;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};

    pub struct Lock {
        handle: HANDLE,
    }

    impl Drop for Lock {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// FNV-1a so different data directories (e.g. `LCO_DATA_DIR` test runs) can run side by side.
    fn fnv1a(s: &str) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in s.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        h
    }

    pub fn try_acquire(dir: &Path) -> std::io::Result<Option<Lock>> {
        let key = dir.to_string_lossy().to_lowercase();
        let name = wide(&format!("Local\\LiveCommentOverlay-{:016x}", fnv1a(&key)));
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if !handle.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(handle);
            }
            return Ok(None);
        }
        // A null handle means the mutex could not be created; keep running without a guard.
        Ok(Some(Lock { handle }))
    }

    pub fn notify() {
        let text = wide(
            "Live Comment Overlay sudah berjalan.\n\nCari ikon di tray (dekat jam), atau tekan Ctrl+Shift+O untuk menampilkan overlay.",
        );
        let caption = wide("Live Comment Overlay");
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
            );
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::fs::{self, File, OpenOptions};
    use std::os::unix::io::AsRawFd;
    use std::path::Path;

    pub struct Lock {
        _file: File,
    }

    pub fn try_acquire(dir: &Path) -> std::io::Result<Option<Lock>> {
        fs::create_dir_all(dir)?;
        let file = OpenOptions::new().create(true).read(true).write(true).open(dir.join("single-instance.lock"))?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(Some(Lock { _file: file }));
        }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(err)
        }
    }

    pub fn notify() {
        eprintln!("Live Comment Overlay sudah berjalan. Tekan Ctrl+Shift+O untuk menampilkan overlay.");
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use std::path::Path;

    pub struct Lock;

    pub fn try_acquire(_dir: &Path) -> std::io::Result<Option<Lock>> {
        Ok(Some(Lock))
    }

    pub fn notify() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_for_same_dir_is_refused() {
        let dir = std::env::temp_dir().join(format!("lco-single-instance-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = imp::try_acquire(&dir).expect("acquire first");
        assert!(first.is_some());
        assert!(imp::try_acquire(&dir).expect("acquire second").is_none(), "second instance must not start");
        drop(first);
        let again = imp::try_acquire(&dir).expect("acquire after release");
        assert!(again.is_some(), "lock must be released when the first instance exits");
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Per-user process guard. Acquired before SQLite, browser capture, tray or workers.
#[cfg(windows)]
use sha2::{Digest, Sha256};
use std::path::Path;
#[cfg(not(windows))]
use std::path::PathBuf;

pub struct InstanceGuard {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    lock_path: PathBuf,
}

impl InstanceGuard {
    pub fn acquire(data_dir: &Path) -> std::io::Result<Option<Self>> {
        #[cfg(windows)]
        {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS};
            use windows::Win32::System::Threading::CreateMutexW;
            let user = std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_else(|_| "unknown".into())
                .to_ascii_lowercase();
            let name = format!("Local\\SecondMemory-{}", hex::encode(Sha256::digest(user.as_bytes())));
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(None, true, PCWSTR(wide.as_ptr()))? };
            if unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Ok(None);
            }
            let _ = data_dir;
            Ok(Some(Self { handle }))
        }
        #[cfg(not(windows))]
        {
            std::fs::create_dir_all(data_dir)?;
            let lock_path = data_dir.join("instance.lock");
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut file) => {
                    use std::io::Write;
                    writeln!(file, "{}", std::process::id())?;
                    Ok(Some(Self { lock_path }))
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
                Err(error) => Err(error),
            }
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
        #[cfg(not(windows))]
        {
            let _ = std::fs::remove_file(&self.lock_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_guard_rejects_a_second_process_and_releases_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let first = InstanceGuard::acquire(dir.path()).unwrap();
        assert!(first.is_some());
        assert!(InstanceGuard::acquire(dir.path()).unwrap().is_none());
        drop(first);
        assert!(InstanceGuard::acquire(dir.path()).unwrap().is_some());
    }
}

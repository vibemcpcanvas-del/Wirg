//! Phase 18 (T3): TOCTOU-Free Protected DACL Atomic File Replacement.
//!
//! On Windows, dynamically queries the current process token User SID via `windows-sys 0.61`,
//! builds a Protected DACL `D:P(A;;FA;;;{user_sid})(A;;FA;;;SY)` (no `OW` self-lockout, no
//! inherited ACEs), creates a unique `CREATE_NEW` temp file with `TempFileGuard`, flushes,
//! closes, and atomically replaces the target via `MoveFileExW` with sharing-violation retries.
//! On non-Windows targets, uses atomic temp-file write + `0600` permissions + rename.

use std::io;
use std::path::Path;

#[cfg(target_os = "windows")]
mod win_impl {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER,
        ERROR_SHARING_VIOLATION, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DeleteFileW, FlushFileBuffers, MoveFileExW, WriteFile, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    static TMP_NONCE_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct LocalMemGuard(*mut core::ffi::c_void);
    impl Drop for LocalMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { LocalFree(self.0 as HLOCAL) };
            }
        }
    }

    struct TempFileGuard {
        wide_path: Vec<u16>,
        armed: bool,
    }

    impl TempFileGuard {
        fn new(wide_path: Vec<u16>) -> Self {
            Self {
                wide_path,
                armed: true,
            }
        }
        fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            if self.armed {
                unsafe { DeleteFileW(self.wide_path.as_ptr()) };
            }
        }
    }

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn wide_ptr_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0;
        unsafe {
            while *ptr.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
        }
    }

    fn next_unique_tmp_path(parent: &Path, file_name: &OsStr) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let seq = TMP_NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nonce = ts ^ seq.rotate_left(17);
        parent.join(format!(
            "{}.tmp.{}.{:016x}",
            file_name.to_string_lossy(),
            std::process::id(),
            nonce
        ))
    }

    pub fn get_current_user_protected_sddl() -> io::Result<String> {
        let mut token: HANDLE = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _token_guard = HandleGuard(token);

        let mut needed_len: u32 = 0;
        unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed_len) };
        let err = unsafe { GetLastError() };
        if err != ERROR_INSUFFICIENT_BUFFER || needed_len == 0 {
            return Err(io::Error::from_raw_os_error(err as i32));
        }

        let u64_len = (needed_len as usize).div_ceil(std::mem::size_of::<u64>());
        let mut buffer = vec![0u64; u64_len];
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr() as *mut _,
                needed_len,
                &mut needed_len,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }

        let token_user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
        let mut sid_str_ptr: *mut u16 = null_mut();
        if unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_str_ptr) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _sid_guard = LocalMemGuard(sid_str_ptr as *mut _);
        let user_sid = wide_ptr_to_string(sid_str_ptr);
        Ok(format!("D:P(A;;FA;;;{user_sid})(A;;FA;;;SY)"))
    }

    pub fn write_secure_atomic(target_path: &Path, data: &[u8]) -> io::Result<()> {
        let parent = target_path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "target path must have a parent")
        })?;
        let file_name = target_path.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "target path must have a file name")
        })?;
        std::fs::create_dir_all(parent)?;

        let sddl = get_current_user_protected_sddl()?;
        let sddl_wide = to_wide_null(OsStr::new(&sddl));
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_wide.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _sd_guard = LocalMemGuard(sd);

        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };

        let tmp_path = next_unique_tmp_path(parent, file_name);
        let tmp_wide = to_wide_null(tmp_path.as_os_str());
        let h_file = unsafe {
            CreateFileW(
                tmp_wide.as_ptr(),
                FILE_GENERIC_WRITE | FILE_GENERIC_READ,
                0,
                &sa,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if h_file == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut tmp_guard = TempFileGuard::new(tmp_wide.clone());

        {
            let _file_guard = HandleGuard(h_file);
            let mut total = 0usize;
            while total < data.len() {
                let mut written: u32 = 0;
                let chunk = &data[total..];
                let chunk_len = chunk.len().min(u32::MAX as usize) as u32;
                if unsafe { WriteFile(h_file, chunk.as_ptr(), chunk_len, &mut written, null_mut()) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                if written == 0 {
                    return Err(io::Error::new(io::ErrorKind::WriteZero, "WriteFile wrote 0 bytes"));
                }
                total += written as usize;
            }
            if unsafe { FlushFileBuffers(h_file) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }

        let target_wide = to_wide_null(target_path.as_os_str());
        const BACKOFF_MS: [u64; 6] = [5, 10, 20, 40, 80, 160];
        for (attempt, &delay_ms) in BACKOFF_MS.iter().enumerate() {
            let ok = unsafe {
                MoveFileExW(
                    tmp_wide.as_ptr(),
                    target_wide.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok != 0 {
                tmp_guard.disarm();
                return Ok(());
            }
            let err = unsafe { GetLastError() };
            let retryable = err == ERROR_ACCESS_DENIED || err == ERROR_SHARING_VIOLATION;
            if retryable && attempt + 1 < BACKOFF_MS.len() {
                std::thread::sleep(Duration::from_millis(delay_ms));
                continue;
            }
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        unreachable!()
    }
}

/// Writes `data` atomically with strict owner-only permissions (Protected DACL on Windows, `0600` on Unix).
pub fn write_secure_atomic(target_path: &Path, data: &[u8]) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        win_impl::write_secure_atomic(target_path, data)
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::io::Write;
        let parent = target_path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "target path must have a parent")
        })?;
        std::fs::create_dir_all(parent)?;
        static UNIX_TMP_NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = UNIX_TMP_NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file_name = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let tmp = parent.join(format!(".{file_name}.tmp.{}.{nonce}", std::process::id()));
        let write_res = (|| -> io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
            }
            file.write_all(data)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, target_path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn secure_atomic_write_creates_and_replaces_without_leaking_temp_files() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("runtime.json");
        write_secure_atomic(&target, br#"{"v":1}"#).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"v":1}"#);

        write_secure_atomic(&target, br#"{"v":2}"#).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"v":2}"#);

        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);
    }
}

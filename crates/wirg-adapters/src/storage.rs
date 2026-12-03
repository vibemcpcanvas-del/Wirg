//! Atomic filesystem-backed `SecureStoragePort` with strict path-safety checks.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use wirg_abi::{SecureStoragePort, StorageError, StorageKey};

/// Atomic file store writing each `StorageKey` as `<key>.json` inside a dedicated root dir.
#[derive(Debug, Clone)]
pub struct AtomicFileSecureStore {
    root_dir: PathBuf,
}

impl AtomicFileSecureStore {
    /// Creates or opens a secure storage directory.
    ///
    /// # Errors
    /// Returns [`StorageError::IoFailure`] if directory creation fails.
    pub fn open(root_dir: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = root_dir.as_ref().to_path_buf();
        fs::create_dir_all(&path).map_err(|e| StorageError::IoFailure(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o700);
            fs::set_permissions(&path, perms)
                .map_err(|e| StorageError::PermissionDenied(e.to_string()))?;
        }
        Ok(Self { root_dir: path })
    }

    fn resolve_path(&self, key: &StorageKey) -> Result<PathBuf, StorageError> {
        let name = key.as_str();
        if name.is_empty()
            || name.contains("..")
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
        {
            return Err(StorageError::InvalidKey(
                "unsafe storage key characters".to_string(),
            ));
        }
        Ok(self.root_dir.join(format!("{name}.dat")))
    }
}

impl SecureStoragePort for AtomicFileSecureStore {
    fn read_bytes(&self, key: &StorageKey) -> Result<Vec<u8>, StorageError> {
        let path = self.resolve_path(key)?;
        match fs::read(&path) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StorageError::NotFound),
            Err(e) => Err(StorageError::IoFailure(e.to_string())),
        }
    }

    fn write_bytes_atomic(&mut self, key: &StorageKey, bytes: &[u8]) -> Result<(), StorageError> {
        let target = self.resolve_path(key)?;
        let tmp = self.root_dir.join(format!(".{}.tmp", key.as_str()));

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)
            .map_err(|e| StorageError::IoFailure(e.to_string()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o600);
            file.set_permissions(perms)
                .map_err(|e| StorageError::PermissionDenied(e.to_string()))?;
        }

        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| StorageError::IoFailure(e.to_string()))?;

        fs::rename(&tmp, &target).map_err(|e| StorageError::IoFailure(e.to_string()))
    }

    fn delete(&mut self, key: &StorageKey) -> Result<(), StorageError> {
        let target = self.resolve_path(key)?;
        match fs::remove_file(&target) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StorageError::NotFound),
            Err(e) => Err(StorageError::IoFailure(e.to_string())),
        }
    }
}

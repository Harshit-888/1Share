use std::fs::File;
use std::io::{self, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::{is_valid_name, FileEntry, OpenRead, OpenWrite, StorageError};

pub struct VolumeBackend {
    root: PathBuf,
    writable: bool,
}

impl VolumeBackend {
    pub fn new(root: impl AsRef<Path>, writable: bool) -> io::Result<Self> {
        let canonical = std::fs::canonicalize(root)?;
        Ok(Self {
            root: canonical,
            writable,
        })
    }

    pub fn verify_access(&self) -> Result<(), StorageError> {
        let meta = std::fs::symlink_metadata(&self.root)?;
        if !meta.is_dir() {
            return Err(StorageError::NotADirectory);
        }
        Ok(())
    }

    fn is_protected_android_subpath(path: &[String]) -> bool {
        path.len() >= 2
            && path[0].eq_ignore_ascii_case("Android")
            && (path[1].eq_ignore_ascii_case("data") || path[1].eq_ignore_ascii_case("obb"))
    }

    fn can_modify_path(&self, path: &[String]) -> bool {
        self.writable
            && !path.is_empty()
            && !(path.len() == 1 && path[0].eq_ignore_ascii_case("Android"))
            && !Self::is_protected_android_subpath(path)
    }

    #[cfg(unix)]
    fn open_dir_chain(&self, dirs: &[String]) -> Result<std::os::fd::OwnedFd, StorageError> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;

        let root_c = CString::new(self.root.as_os_str().as_bytes())
            .map_err(|_| StorageError::InvalidName)?;
        let mut cur = unsafe {
            let fd = libc::open(
                root_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error().into());
            }
            OwnedFd::from_raw_fd(fd)
        };

        for part in dirs {
            if !is_valid_name(part) {
                return Err(StorageError::InvalidName);
            }
            let c_name = CString::new(part.as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let next_fd = unsafe {
                libc::openat(
                    cur.as_raw_fd(),
                    c_name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if next_fd < 0 {
                let err = io::Error::last_os_error();
                return Err(if err.raw_os_error() == Some(libc::ELOOP) {
                    StorageError::NotFound
                } else {
                    err.into()
                });
            }
            cur = unsafe { OwnedFd::from_raw_fd(next_fd) };
        }
        Ok(cur)
    }

    #[cfg(unix)]
    fn fstat_entry(
        &self,
        dir_fd: std::os::fd::BorrowedFd<'_>,
        name: &str,
        can_modify: bool,
    ) -> Result<FileEntry, StorageError> {
        use std::ffi::CString;
        use std::os::fd::AsRawFd;

        let c_name = CString::new(name.as_bytes()).map_err(|_| StorageError::InvalidName)?;
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::fstatat(
                dir_fd.as_raw_fd(),
                c_name.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let file_type = (st.st_mode as u32) & (libc::S_IFMT as u32);
        if file_type == (libc::S_IFLNK as u32)
            || (file_type != (libc::S_IFDIR as u32) && file_type != (libc::S_IFREG as u32))
        {
            return Err(StorageError::NotFound);
        }
        let is_dir = file_type == (libc::S_IFDIR as u32);
        let size = if is_dir { 0 } else { st.st_size.max(0) as u64 };
        let modified_ms = (st.st_mtime as i64) * 1000;
        let mode_write = (st.st_mode as u32 & 0o200) != 0;
        Ok(FileEntry {
            name: name.to_string(),
            is_dir,
            size,
            modified_ms,
            writable: can_modify && mode_write,
            removable: can_modify,
        })
    }

    pub fn stat(&self, path: &[String]) -> Result<FileEntry, StorageError> {
        if Self::is_protected_android_subpath(path) {
            return Err(StorageError::NotFound);
        }
        #[cfg(unix)]
        {
            use std::os::fd::AsFd;
            if path.is_empty() {
                let fd = self.open_dir_chain(&[])?;
                return self.fstat_entry(fd.as_fd(), ".", false);
            }
            let (parent, name) = path.split_at(path.len() - 1);
            let dir = self.open_dir_chain(parent)?;
            let mut entry = self.fstat_entry(dir.as_fd(), &name[0], self.can_modify_path(path))?;
            entry.name = name[0].clone();
            Ok(entry)
        }
        #[cfg(not(unix))]
        {
            let target = self.resolve_fallback(path)?;
            let meta = std::fs::symlink_metadata(&target)?;
            if meta.file_type().is_symlink() {
                return Err(StorageError::NotFound);
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(FileEntry {
                name: path.last().cloned().unwrap_or_else(|| "/".into()),
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
                modified_ms: mtime,
                writable: self.can_modify_path(path) && !meta.permissions().readonly(),
                removable: self.can_modify_path(path),
            })
        }
    }

    pub fn list(&self, path: &[String]) -> Result<Vec<FileEntry>, StorageError> {
        if Self::is_protected_android_subpath(path) {
            return Err(StorageError::NotFound);
        }
        #[cfg(unix)]
        {
            use std::ffi::CStr;
            use std::os::fd::{AsFd, AsRawFd};

            let dir_fd = self.open_dir_chain(path)?;
            let dir_ptr = unsafe { libc::fdopendir(libc::dup(dir_fd.as_raw_fd())) };
            if dir_ptr.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let mut entries = Vec::new();
            let is_android_root = path.len() == 1 && path[0].eq_ignore_ascii_case("Android");
            loop {
                let ent = unsafe { libc::readdir(dir_ptr) };
                if ent.is_null() {
                    break;
                }
                let name_bytes = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
                let Ok(name) = name_bytes.to_str() else {
                    continue;
                };
                if !is_valid_name(name) {
                    continue;
                }
                if is_android_root
                    && (name.eq_ignore_ascii_case("data") || name.eq_ignore_ascii_case("obb"))
                {
                    continue;
                }
                let child_writable = self.writable
                    && !(path.is_empty() && name.eq_ignore_ascii_case("Android"));
                if let Ok(entry) = self.fstat_entry(dir_fd.as_fd(), name, child_writable) {
                    entries.push(entry);
                }
            }
            unsafe {
                libc::closedir(dir_ptr);
            }
            Ok(entries)
        }
        #[cfg(not(unix))]
        {
            let target = self.resolve_fallback(path)?;
            let mut entries = Vec::new();
            let is_android_root = path.len() == 1 && path[0].eq_ignore_ascii_case("Android");
            for item in std::fs::read_dir(target)? {
                let Ok(item) = item else { continue };
                let Some(name) = item.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if !is_valid_name(&name) {
                    continue;
                }
                if is_android_root
                    && (name.eq_ignore_ascii_case("data") || name.eq_ignore_ascii_case("obb"))
                {
                    continue;
                }
                let Ok(meta) = item.metadata() else { continue };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                let child_writable = self.writable
                    && !(path.is_empty() && name.eq_ignore_ascii_case("Android"));
                entries.push(FileEntry {
                    name,
                    is_dir: meta.is_dir(),
                    size: if meta.is_dir() { 0 } else { meta.len() },
                    modified_ms: mtime,
                    writable: child_writable && !meta.permissions().readonly(),
                    removable: child_writable,
                });
            }
            Ok(entries)
        }
    }

    pub fn mkdir(&self, path: &[String]) -> Result<(), StorageError> {
        if !self.can_modify_path(path) {
            return Err(StorageError::PermissionDenied);
        }
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::fd::AsRawFd;

            let (parent, name) = path.split_at(path.len() - 1);
            let dir = self.open_dir_chain(parent)?;
            let c_name = CString::new(name[0].as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let rc = unsafe { libc::mkdirat(dir.as_raw_fd(), c_name.as_ptr(), 0o775) };
            if rc < 0 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir(self.resolve_fallback(path)?)?;
            Ok(())
        }
    }

    pub fn delete(&self, path: &[String]) -> Result<(), StorageError> {
        if !self.can_modify_path(path) {
            return Err(StorageError::PermissionDenied);
        }
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::fd::{AsFd, AsRawFd};

            let (parent, name) = path.split_at(path.len() - 1);
            let dir = self.open_dir_chain(parent)?;
            let entry = self.fstat_entry(dir.as_fd(), &name[0], true)?;
            let c_name = CString::new(name[0].as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let flags = if entry.is_dir { libc::AT_REMOVEDIR } else { 0 };
            let rc = unsafe { libc::unlinkat(dir.as_raw_fd(), c_name.as_ptr(), flags) };
            if rc < 0 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let entry = self.stat(path)?;
            let target = self.resolve_fallback(path)?;
            if entry.is_dir {
                std::fs::remove_dir(target)?;
            } else {
                std::fs::remove_file(target)?;
            }
            Ok(())
        }
    }

    pub fn rename(&self, from: &[String], to: &[String]) -> Result<(), StorageError> {
        if !self.can_modify_path(from) || !self.can_modify_path(to) {
            return Err(StorageError::PermissionDenied);
        }
        if self.stat(to).is_ok() {
            return Err(StorageError::AlreadyExists);
        }
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::fd::AsRawFd;

            let (from_parent, from_name) = from.split_at(from.len() - 1);
            let (to_parent, to_name) = to.split_at(to.len() - 1);
            let from_dir = self.open_dir_chain(from_parent)?;
            let to_dir = self.open_dir_chain(to_parent)?;
            let c_from =
                CString::new(from_name[0].as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let c_to = CString::new(to_name[0].as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let rc = unsafe {
                libc::renameat(
                    from_dir.as_raw_fd(),
                    c_from.as_ptr(),
                    to_dir.as_raw_fd(),
                    c_to.as_ptr(),
                )
            };
            if rc < 0 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            std::fs::rename(self.resolve_fallback(from)?, self.resolve_fallback(to)?)?;
            Ok(())
        }
    }

    pub fn open_read(&self, path: &[String], offset: u64) -> Result<OpenRead, StorageError> {
        if path.is_empty() || Self::is_protected_android_subpath(path) {
            return Err(StorageError::NotFound);
        }
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

            let (parent, name) = path.split_at(path.len() - 1);
            let dir = self.open_dir_chain(parent)?;
            let c_name = CString::new(name[0].as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let fd = unsafe {
                let raw = libc::openat(
                    dir.as_raw_fd(),
                    c_name.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                );
                if raw < 0 {
                    return Err(io::Error::last_os_error().into());
                }
                OwnedFd::from_raw_fd(raw)
            };
            let mut file = File::from(fd);
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err(StorageError::IsADirectory);
            }
            let size = meta.len();
            if offset > size {
                return Err(StorageError::Unavailable("Offset exceeds file size".into()));
            }
            if offset > 0 {
                file.seek(SeekFrom::Start(offset))?;
            }
            Ok(OpenRead::File { file, size })
        }
        #[cfg(not(unix))]
        {
            let mut file = File::open(self.resolve_fallback(path)?)?;
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err(StorageError::IsADirectory);
            }
            let size = meta.len();
            if offset > size {
                return Err(StorageError::Unavailable("Offset exceeds file size".into()));
            }
            if offset > 0 {
                file.seek(SeekFrom::Start(offset))?;
            }
            Ok(OpenRead::File { file, size })
        }
    }

    pub fn open_write(
        &self,
        path: &[String],
        offset: u64,
        append: bool,
    ) -> Result<OpenWrite, StorageError> {
        if !self.can_modify_path(path) {
            return Err(StorageError::PermissionDenied);
        }
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

            let (parent, name) = path.split_at(path.len() - 1);
            let dir = self.open_dir_chain(parent)?;
            let c_name = CString::new(name[0].as_bytes()).map_err(|_| StorageError::InvalidName)?;
            let mut flags = libc::O_WRONLY | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            if append {
                flags |= libc::O_APPEND;
            } else if offset == 0 {
                flags |= libc::O_TRUNC;
            }
            let fd = unsafe {
                let raw = libc::openat(dir.as_raw_fd(), c_name.as_ptr(), flags, 0o664);
                if raw < 0 {
                    return Err(io::Error::last_os_error().into());
                }
                OwnedFd::from_raw_fd(raw)
            };
            let mut file = File::from(fd);
            if !append && offset > 0 {
                let len = file.metadata()?.len();
                if offset > len {
                    return Err(StorageError::Unavailable("Offset exceeds file length".into()));
                }
                file.seek(SeekFrom::Start(offset))?;
            }
            Ok(OpenWrite::File { file })
        }
        #[cfg(not(unix))]
        {
            let target = self.resolve_fallback(path)?;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true);
            if append {
                opts.append(true);
            } else if offset == 0 {
                opts.truncate(true);
            }
            let mut file = opts.open(target)?;
            if !append && offset > 0 {
                file.seek(SeekFrom::Start(offset))?;
            }
            Ok(OpenWrite::File { file })
        }
    }

    #[cfg(not(unix))]
    fn resolve_fallback(&self, path: &[String]) -> Result<PathBuf, StorageError> {
        let mut p = self.root.clone();
        for seg in path {
            if !is_valid_name(seg) {
                return Err(StorageError::InvalidName);
            }
            p.push(seg);
        }
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_android_data_and_obb() {
        let dir = std::env::temp_dir().join("narzo_vol_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Android/data/pkg")).unwrap();
        std::fs::create_dir_all(dir.join("Android/obb/pkg")).unwrap();
        std::fs::create_dir_all(dir.join("Android/media")).unwrap();
        std::fs::write(dir.join("hello.txt"), b"Narzo").unwrap();

        let backend = VolumeBackend::new(&dir, true).unwrap();
        assert!(matches!(
            backend.stat(&["Android".into(), "data".into()]),
            Err(StorageError::NotFound)
        ));
        assert!(matches!(
            backend.stat(&["Android".into(), "obb".into()]),
            Err(StorageError::NotFound)
        ));
        assert!(backend.stat(&["Android".into(), "media".into()]).is_ok());

        let android_children = backend.list(&["Android".into()]).unwrap();
        assert_eq!(android_children.len(), 1);
        assert_eq!(android_children[0].name, "media");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

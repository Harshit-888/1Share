pub mod saf;
pub mod volume;

use std::fs::File;
use std::io;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
    pub writable: bool,
    pub removable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    NotFound,
    PermissionDenied,
    AlreadyExists,
    NotADirectory,
    IsADirectory,
    InvalidName,
    Unavailable(String),
}

impl From<io::Error> for StorageError {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::AlreadyExists => Self::AlreadyExists,
            _ => Self::Unavailable(err.to_string()),
        }
    }
}

pub enum OpenRead {
    File { file: File, size: u64 },
}

pub enum OpenWrite {
    File { file: File },
}

pub fn normalize_path(cwd: &[String], input: &str) -> Result<Vec<String>, StorageError> {
    let mut parts = if input.starts_with('/') {
        Vec::new()
    } else {
        cwd.to_vec()
    };
    for segment in input.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => {
                if !is_valid_name(name) {
                    return Err(StorageError::InvalidName);
                }
                parts.push(name.to_string());
            }
        }
    }
    Ok(parts)
}

pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

pub fn format_path(parts: &[String]) -> String {
    if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", parts.join("/"))
    }
}

#[derive(Clone)]
pub enum StorageBackend {
    Volume(Arc<volume::VolumeBackend>),
    Saf(Arc<saf::SafBackend>),
}

impl StorageBackend {
    pub fn verify_access(&self) -> Result<(), StorageError> {
        match self {
            Self::Volume(v) => v.verify_access(),
            Self::Saf(s) => s.verify_access(),
        }
    }

    pub fn stat(&self, path: &[String]) -> Result<FileEntry, StorageError> {
        match self {
            Self::Volume(v) => v.stat(path),
            Self::Saf(s) => s.stat(path),
        }
    }

    pub fn list(&self, path: &[String]) -> Result<Vec<FileEntry>, StorageError> {
        match self {
            Self::Volume(v) => v.list(path),
            Self::Saf(s) => s.list(path),
        }
    }

    pub fn mkdir(&self, path: &[String]) -> Result<(), StorageError> {
        match self {
            Self::Volume(v) => v.mkdir(path),
            Self::Saf(s) => s.mkdir(path),
        }
    }

    pub fn delete(&self, path: &[String]) -> Result<(), StorageError> {
        match self {
            Self::Volume(v) => v.delete(path),
            Self::Saf(s) => s.delete(path),
        }
    }

    pub fn rename(&self, from: &[String], to: &[String]) -> Result<(), StorageError> {
        match self {
            Self::Volume(v) => v.rename(from, to),
            Self::Saf(s) => s.rename(from, to),
        }
    }

    pub fn open_read(&self, path: &[String], offset: u64) -> Result<OpenRead, StorageError> {
        match self {
            Self::Volume(v) => v.open_read(path, offset),
            Self::Saf(s) => s.open_read(path, offset),
        }
    }

    pub fn open_write(&self, path: &[String], offset: u64, append: bool) -> Result<OpenWrite, StorageError> {
        match self {
            Self::Volume(v) => v.open_write(path, offset, append),
            Self::Saf(s) => s.open_write(path, offset, append),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_parent_traversal_at_root() {
        let cwd = vec!["Music".into(), "Rock".into()];
        assert_eq!(normalize_path(&cwd, "/../../").unwrap(), Vec::<String>::new());
        assert_eq!(normalize_path(&cwd, "../../../../etc").unwrap(), vec!["etc"]);
        assert_eq!(format_path(&[]), "/");
        assert_eq!(format_path(&["a".into(), "b".into()]), "/a/b");
    }

    #[test]
    fn rejects_invalid_names() {
        assert!(!is_valid_name(""));
        assert!(!is_valid_name("."));
        assert!(!is_valid_name(".."));
        assert!(!is_valid_name("a\\b"));
        assert!(!is_valid_name("a\0b"));
    }
}

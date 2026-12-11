use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use super::{is_valid_name, FileEntry, OpenRead, OpenWrite, StorageError};
use crate::platform;

/// DocumentsProvider SAF flags (matching android.provider.DocumentsContract.Document)
const FLAG_SUPPORTS_WRITE: i32 = 1 << 1;
const FLAG_SUPPORTS_DELETE: i32 = 1 << 2;
const FLAG_DIR_SUPPORTS_CREATE: i32 = 1 << 3;
const FLAG_SUPPORTS_RENAME: i32 = 1 << 6;

const DIR_CACHE_TTL: Duration = Duration::from_secs(3);
const MAX_CACHED_DIRS: usize = 8;
const MAX_CACHED_CHILDREN: usize = 512;

#[derive(Clone, Debug)]
pub struct SafDoc {
    pub doc_id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
    pub flags: i32,
}

#[derive(Clone)]
struct CachedDir {
    expires_at: Instant,
    doc: SafDoc,
    children: HashMap<String, SafDoc>,
}

pub struct SafBackend {
    tree_uri: String,
    writable: bool,
    cache: RwLock<HashMap<Vec<String>, CachedDir>>,
}

impl SafBackend {
    pub fn new(tree_uri: String, writable: bool) -> Self {
        Self {
            tree_uri,
            writable,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn verify_access(&self) -> Result<(), StorageError> {
        let root = self.resolve_doc(&[])?;
        if !root.is_dir {
            return Err(StorageError::NotADirectory);
        }
        Ok(())
    }

    pub fn invalidate_all(&self) {
        if let Ok(mut guard) = self.cache.write() {
            guard.clear();
        }
    }

    fn invalidate_parent(&self, path: &[String]) {
        if let Ok(mut guard) = self.cache.write() {
            if let Some((_, parent)) = path.split_last() {
                guard.remove(parent);
            }
            guard.remove(path);
        }
    }

    fn resolve_doc(&self, path: &[String]) -> Result<SafDoc, StorageError> {
        if path.is_empty() {
            if let Ok(guard) = self.cache.read() {
                if let Some(entry) = guard.get(&Vec::<String>::new()) {
                    if Instant::now() < entry.expires_at {
                        return Ok(entry.doc.clone());
                    }
                }
            }
            return platform::saf_stat_root(&self.tree_uri);
        }

        let (name, parent_path) = path.split_last().unwrap();
        let (_, children) = self.load_dir(parent_path)?;
        children.get(name).cloned().ok_or(StorageError::NotFound)
    }

    fn load_dir(&self, path: &[String]) -> Result<(SafDoc, HashMap<String, SafDoc>), StorageError> {
        if let Ok(guard) = self.cache.read() {
            if let Some(entry) = guard.get(path) {
                if Instant::now() < entry.expires_at {
                    return Ok((entry.doc.clone(), entry.children.clone()));
                }
            }
        }

        let dir_doc = if path.is_empty() {
            platform::saf_stat_root(&self.tree_uri)?
        } else {
            self.resolve_doc(path)?
        };
        if !dir_doc.is_dir {
            return Err(StorageError::NotADirectory);
        }

        let raw_children = platform::saf_list_children(&self.tree_uri, &dir_doc.doc_id)?;
        // Match TreeFileSystem.kt: drop invalid names and duplicate/ambiguous display names.
        let mut counts: HashMap<String, usize> = HashMap::new();
        for child in &raw_children {
            if is_valid_name(&child.name) {
                *counts.entry(child.name.clone()).or_insert(0) += 1;
            }
        }
        let mut map = HashMap::with_capacity(raw_children.len());
        for child in raw_children {
            if counts.get(&child.name).copied() == Some(1) {
                map.insert(child.name.clone(), child);
            }
        }

        if let Ok(mut guard) = self.cache.write() {
            let now = Instant::now();
            guard.retain(|_, entry| entry.expires_at > now);
            if map.len() <= MAX_CACHED_CHILDREN && guard.len() < MAX_CACHED_DIRS {
                guard.insert(
                    path.to_vec(),
                    CachedDir {
                        expires_at: now + DIR_CACHE_TTL,
                        doc: dir_doc.clone(),
                        children: map.clone(),
                    },
                );
            }
        }
        Ok((dir_doc, map))
    }

    fn to_entry(&self, doc: &SafDoc, at_root: bool, parent_flags: i32) -> FileEntry {
        let can_write = self.writable
            && !at_root
            && is_valid_name(&doc.name)
            && ((doc.flags & FLAG_SUPPORTS_WRITE) != 0 || (parent_flags & FLAG_DIR_SUPPORTS_CREATE) != 0);
        let can_delete = self.writable && !at_root && (doc.flags & FLAG_SUPPORTS_DELETE) != 0;
        FileEntry {
            name: doc.name.clone(),
            is_dir: doc.is_dir,
            size: if doc.is_dir { 0 } else { doc.size },
            modified_ms: doc.modified_ms,
            writable: can_write,
            removable: can_delete,
        }
    }

    pub fn stat(&self, path: &[String]) -> Result<FileEntry, StorageError> {
        if path.is_empty() {
            let root = self.resolve_doc(&[])?;
            return Ok(self.to_entry(&root, true, 0));
        }
        let (name, parent) = path.split_last().unwrap();
        let (parent_doc, children) = self.load_dir(parent)?;
        let doc = children.get(name).ok_or(StorageError::NotFound)?;
        Ok(self.to_entry(doc, false, parent_doc.flags))
    }

    pub fn list(&self, path: &[String]) -> Result<Vec<FileEntry>, StorageError> {
        let (parent_doc, children) = self.load_dir(path)?;
        Ok(children
            .values()
            .map(|doc| self.to_entry(doc, false, parent_doc.flags))
            .collect())
    }

    pub fn mkdir(&self, path: &[String]) -> Result<(), StorageError> {
        if !self.writable || path.is_empty() {
            return Err(StorageError::PermissionDenied);
        }
        let (name, parent) = path.split_last().unwrap();
        if !is_valid_name(name) {
            return Err(StorageError::InvalidName);
        }
        let (parent_doc, children) = self.load_dir(parent)?;
        if children.contains_key(name) {
            return Err(StorageError::AlreadyExists);
        }
        if (parent_doc.flags & FLAG_DIR_SUPPORTS_CREATE) == 0 {
            return Err(StorageError::PermissionDenied);
        }
        platform::saf_create_document(
            &self.tree_uri,
            &parent_doc.doc_id,
            "vnd.android.document/directory",
            name,
        )?;
        self.invalidate_parent(path);
        Ok(())
    }

    pub fn delete(&self, path: &[String]) -> Result<(), StorageError> {
        if !self.writable || path.is_empty() {
            return Err(StorageError::PermissionDenied);
        }
        let doc = self.resolve_doc(path)?;
        if (doc.flags & FLAG_SUPPORTS_DELETE) == 0 {
            return Err(StorageError::PermissionDenied);
        }
        if doc.is_dir {
            let (_, children) = self.load_dir(path)?;
            if !children.is_empty() {
                return Err(StorageError::PermissionDenied);
            }
        }
        platform::saf_delete_document(&self.tree_uri, &doc.doc_id)?;
        self.invalidate_parent(path);
        Ok(())
    }

    pub fn rename(&self, from: &[String], to: &[String]) -> Result<(), StorageError> {
        if !self.writable || from.is_empty() || to.is_empty() {
            return Err(StorageError::PermissionDenied);
        }
        let (from_name, from_parent) = from.split_last().unwrap();
        let (to_name, to_parent) = to.split_last().unwrap();
        if from_parent != to_parent || !is_valid_name(to_name) {
            return Err(StorageError::PermissionDenied);
        }
        let (parent_doc, children) = self.load_dir(from_parent)?;
        if (parent_doc.flags & FLAG_DIR_SUPPORTS_CREATE) == 0 {
            return Err(StorageError::PermissionDenied);
        }
        if children.contains_key(to_name) {
            return Err(StorageError::AlreadyExists);
        }
        let source = children.get(from_name).ok_or(StorageError::NotFound)?;
        if (source.flags & FLAG_SUPPORTS_RENAME) == 0 {
            return Err(StorageError::PermissionDenied);
        }
        platform::saf_rename_document(&self.tree_uri, &source.doc_id, to_name)?;
        self.invalidate_all();
        Ok(())
    }

    pub fn open_read(&self, path: &[String], offset: u64) -> Result<OpenRead, StorageError> {
        if path.is_empty() {
            return Err(StorageError::IsADirectory);
        }
        let doc = self.resolve_doc(path)?;
        if doc.is_dir {
            return Err(StorageError::IsADirectory);
        }
        let mut file = platform::saf_open_file(&self.tree_uri, &doc.doc_id, "r")?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(doc.size);
        if offset > size {
            return Err(StorageError::Unavailable("Offset exceeds file size".into()));
        }
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))?;
        }
        Ok(OpenRead::File { file, size })
    }

    pub fn open_write(
        &self,
        path: &[String],
        offset: u64,
        append: bool,
    ) -> Result<OpenWrite, StorageError> {
        if !self.writable || path.is_empty() || append || offset != 0 {
            return Err(StorageError::PermissionDenied);
        }
        let (name, parent) = path.split_last().unwrap();
        if !is_valid_name(name) {
            return Err(StorageError::InvalidName);
        }
        let (parent_doc, children) = self.load_dir(parent)?;
        let doc_id = if let Some(existing) = children.get(name) {
            if existing.is_dir || (existing.flags & FLAG_SUPPORTS_WRITE) == 0 {
                return Err(StorageError::PermissionDenied);
            }
            existing.doc_id.clone()
        } else {
            if (parent_doc.flags & FLAG_DIR_SUPPORTS_CREATE) == 0 {
                return Err(StorageError::PermissionDenied);
            }
            let mime = mime_from_name(name);
            platform::saf_create_document(&self.tree_uri, &parent_doc.doc_id, mime, name)?
        };
        let file: File = platform::saf_open_file(&self.tree_uri, &doc_id, "wt")?;
        self.invalidate_parent(path);
        Ok(OpenWrite::File { file })
    }
}

fn mime_from_name(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("");
    if ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("log") {
        "text/plain"
    } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        "image/jpeg"
    } else if ext.eq_ignore_ascii_case("png") {
        "image/png"
    } else if ext.eq_ignore_ascii_case("mp4") {
        "video/mp4"
    } else if ext.eq_ignore_ascii_case("mp3") {
        "audio/mpeg"
    } else if ext.eq_ignore_ascii_case("pdf") {
        "application/pdf"
    } else if ext.eq_ignore_ascii_case("zip") {
        "application/zip"
    } else {
        "application/octet-stream"
    }
}

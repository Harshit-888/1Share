use std::fs;
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

pub const HOST: &str = "narzo";
pub const PORT: u16 = 2121;
pub const USERNAME: &str = "narzo";
pub const ADDRESS: &str = "ftp://narzo.local:2121/";
pub const SIGN_IN_ADDRESS: &str = "ftp://narzo@narzo.local:2121/";

pub fn direct_address(ip: Ipv4Addr, anonymous: bool) -> String {
    if anonymous {
        format!("ftp://{ip}:{PORT}/")
    } else {
        format!("ftp://{USERNAME}@{ip}:{PORT}/")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ServerStatus {
    #[default]
    Off,
    Starting,
    Waiting,
    Publishing,
    Ready,
    AddressError,
    FolderError,
    ServerError,
}

impl ServerStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Sharing off",
            Self::Starting => "Starting up",
            Self::Waiting => "Waiting for Wi-Fi",
            Self::Publishing => "Restoring local name",
            Self::Ready => "Ready to connect",
            Self::AddressError => "Local name unavailable",
            Self::FolderError => "Storage unavailable",
            Self::ServerError => "Server unavailable",
        }
    }

    pub const fn detail(self) -> &'static str {
        match self {
            Self::Off => "Start sharing to access your files from Windows.",
            Self::Starting => "Preparing the FTP server and local address.",
            Self::Waiting => "Connect to Wi-Fi or turn on your phone’s hotspot.",
            Self::Publishing => "FTP is listening while the local name reconnects.",
            Self::Ready => "Paste the address below into Windows File Explorer.",
            Self::AddressError => "FTP is listening. Try the direct IP address below.",
            Self::FolderError => "Check the selected storage and its Android permission, then try again.",
            Self::ServerError => "Could not start FTP on port 2121. The server will retry.",
        }
    }

    pub const fn is_running(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn is_listening(self) -> bool {
        matches!(self, Self::Ready | Self::Publishing | Self::AddressError)
    }

    pub const fn is_error(self) -> bool {
        matches!(self, Self::AddressError | Self::FolderError | Self::ServerError)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ShareState {
    pub status: ServerStatus,
    pub ip: Option<Ipv4Addr>,
    pub hotspot: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageLocation {
    None,
    Tree { uri: String, name: String },
    Volume { id: String, name: String, root_path: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareSettings {
    pub location: StorageLocation,
    pub password: String,
    pub writable: bool,
    pub anonymous: bool,
    pub sharing_wanted: bool,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self {
            location: StorageLocation::None,
            password: generate_password(),
            writable: false,
            anonymous: false,
            sharing_wanted: false,
        }
    }
}

impl ShareSettings {
    pub fn has_storage(&self) -> bool {
        !matches!(self.location, StorageLocation::None)
    }

    pub fn folder_name(&self) -> &str {
        match &self.location {
            StorageLocation::None => "",
            StorageLocation::Tree { name, .. } | StorageLocation::Volume { name, .. } => name,
        }
    }

    pub fn tree_uri(&self) -> Option<&str> {
        match &self.location {
            StorageLocation::Tree { uri, .. } => Some(uri.as_str()),
            _ => None,
        }
    }

    pub fn volume_id(&self) -> Option<&str> {
        match &self.location {
            StorageLocation::Volume { id, .. } => Some(id.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareVolume {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SafeInsets {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

pub fn generate_password() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut random = [0u8; 14];
    if getrandom::getrandom(&mut random).is_err() {
        // Fallback entropy using process address + monotonic time if getrandom is unavailable.
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0x5A17_C0DE);
        for (idx, slot) in random.iter_mut().enumerate() {
            *slot = ((seed >> ((idx % 8) * 8)) as u8).wrapping_add(idx as u8 * 31);
        }
    }
    random
        .iter()
        .map(|byte| ALPHABET[(*byte as usize) % ALPHABET.len()] as char)
        .collect()
}

/// Persists settings atomically in app-private storage using a tiny key=value file
/// (no JSON/serde dependency overhead).
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        Self {
            path: dir.as_ref().join("narzo_share.conf"),
        }
    }

    pub fn load(&self) -> ShareSettings {
        let mut settings = ShareSettings::default();
        let Ok(raw) = fs::read_to_string(&self.path) else {
            let _ = self.save(&settings);
            return settings;
        };

        let mut kind = String::new();
        let mut uri = String::new();
        let mut id = String::new();
        let mut name = String::new();
        let mut root_path = String::new();
        let mut has_password = false;

        for line in raw.lines() {
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let val = unescape_val(val);
            match key {
                "kind" => kind = val,
                "uri" => uri = val,
                "volume_id" => id = val,
                "name" => name = val,
                "root_path" => root_path = val,
                "password" if !val.is_empty() => {
                    settings.password = val;
                    has_password = true;
                }
                "writable" => settings.writable = val == "1" || val == "true",
                "anonymous" => settings.anonymous = val == "1" || val == "true",
                "sharing_wanted" => settings.sharing_wanted = val == "1" || val == "true",
                _ => {}
            }
        }

        settings.location = match kind.as_str() {
            "tree" if !uri.is_empty() => StorageLocation::Tree { uri, name },
            "volume" if !id.is_empty() => StorageLocation::Volume { id, name, root_path },
            _ => StorageLocation::None,
        };

        if !has_password {
            let _ = self.save(&settings);
        }
        settings
    }

    pub fn save(&self, settings: &ShareSettings) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut buf = String::with_capacity(256);
        match &settings.location {
            StorageLocation::None => buf.push_str("kind=none\n"),
            StorageLocation::Tree { uri, name } => {
                buf.push_str("kind=tree\n");
                buf.push_str("uri=");
                buf.push_str(&escape_val(uri));
                buf.push('\n');
                buf.push_str("name=");
                buf.push_str(&escape_val(name));
                buf.push('\n');
            }
            StorageLocation::Volume { id, name, root_path } => {
                buf.push_str("kind=volume\n");
                buf.push_str("volume_id=");
                buf.push_str(&escape_val(id));
                buf.push('\n');
                buf.push_str("name=");
                buf.push_str(&escape_val(name));
                buf.push('\n');
                buf.push_str("root_path=");
                buf.push_str(&escape_val(root_path));
                buf.push('\n');
            }
        }
        buf.push_str("password=");
        buf.push_str(&escape_val(&settings.password));
        buf.push('\n');
        buf.push_str("writable=");
        buf.push_str(if settings.writable { "1\n" } else { "0\n" });
        buf.push_str("anonymous=");
        buf.push_str(if settings.anonymous { "1\n" } else { "0\n" });
        buf.push_str("sharing_wanted=");
        buf.push_str(if settings.sharing_wanted { "1\n" } else { "0\n" });

        let tmp = self.path.with_extension("conf.tmp");
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(buf.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }
}

fn escape_val(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_val(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_settings_store() {
        let dir = std::env::temp_dir().join("narzo_state_test");
        let _ = fs::remove_dir_all(&dir);
        let store = SettingsStore::new(&dir);
        let settings = ShareSettings {
            location: StorageLocation::Tree {
                uri: "content://com.android.externalstorage.documents/tree/primary%3ADocuments".into(),
                name: "My=Folder\nLine".into(),
            },
            password: "AbCdEf12345678".into(),
            writable: true,
            anonymous: true,
            sharing_wanted: true,
        };
        store.save(&settings).unwrap();
        let loaded = store.load();
        assert_eq!(loaded, settings);
        let _ = fs::remove_dir_all(&dir);
    }
}

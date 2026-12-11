use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::state::{ShareSettings, USERNAME};
use crate::storage::{format_path, normalize_path, FileEntry, OpenRead, OpenWrite, StorageBackend, StorageError};

use super::transfer::{recv_file_from_socket, send_file_to_socket};

const DATA_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const CONTROL_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_CONTROL_LINE: u64 = 8192;
const MAX_LOGIN_FAILURES: u8 = 3;

enum DataTarget {
    Passive(TcpListener),
    Active(SocketAddr),
}

pub struct SessionContext {
    pub stream: TcpStream,
    pub local_ip: Ipv4Addr,
    pub peer_ip: IpAddr,
    pub settings: ShareSettings,
    pub storage: StorageBackend,
    pub cancel: Arc<AtomicBool>,
    pub on_feedback: Arc<dyn Fn(&'static str) + Send + Sync>,
}

pub async fn run_session(ctx: SessionContext) {
    let local_ip = ctx.local_ip;
    let peer_ip = ctx.peer_ip;
    let settings = ctx.settings;
    let storage = ctx.storage;
    let cancel = ctx.cancel;
    let on_feedback = ctx.on_feedback;

    let (read_half, mut writer) = ctx.stream.into_split();
    let mut reader = BufReader::with_capacity(8192, read_half);

    if send_reply(&mut writer, "220 1Share FTP ready\r\n").await.is_err() {
        return;
    }

    let mut pending_user: Option<String> = None;
    let mut authenticated = false;
    let mut login_failures: u8 = 0;
    let mut cwd: Vec<String> = Vec::new();
    let mut data_target: Option<DataTarget> = None;
    let mut rest_offset: u64 = 0;
    let mut rename_from: Option<Vec<String>> = None;

    let mut raw_line = Vec::with_capacity(512);
    loop {
        raw_line.clear();
        let read_res = tokio::time::timeout(CONTROL_IDLE_TIMEOUT, read_crlf_line(&mut reader, &mut raw_line)).await;
        let Ok(Ok(n)) = read_res else {
            break;
        };
        if n == 0 {
            break;
        }

        let line = String::from_utf8_lossy(&raw_line);
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            continue;
        }
        let (raw_cmd, raw_arg) = match trimmed.split_once(' ') {
            Some((c, a)) => (c, a),
            None => (trimmed, ""),
        };
        let cmd = raw_cmd.to_ascii_uppercase();
        let arg = raw_arg.trim_start_matches(' ');

        match cmd.as_str() {
            "USER" => {
                authenticated = false;
                pending_user = None;
                cwd.clear();
                data_target = None;
                rest_offset = 0;
                rename_from = None;
                if arg.eq_ignore_ascii_case("anonymous") || arg.eq_ignore_ascii_case("ftp") {
                    if settings.anonymous {
                        pending_user = Some("anonymous".to_string());
                        if send_reply(&mut writer, "331 Guest login ok\r\n").await.is_err() {
                            break;
                        }
                    } else {
                        on_feedback("FTP sign-in rejected (530). Use the narzo login.");
                        if send_reply(&mut writer, "530 Anonymous login is disabled\r\n").await.is_err() {
                            break;
                        }
                    }
                } else if arg == USERNAME {
                    pending_user = Some(USERNAME.to_string());
                    if send_reply(&mut writer, "331 Password required\r\n").await.is_err() {
                        break;
                    }
                } else {
                    on_feedback("FTP sign-in rejected (530). Use the narzo login.");
                    if send_reply(&mut writer, "530 Invalid username\r\n").await.is_err() {
                        break;
                    }
                }
            }

            "PASS" => {
                authenticated = false;
                let ok = match pending_user.take().as_deref() {
                    Some("anonymous") => settings.anonymous,
                    Some(u) if u == USERNAME => constant_time_eq(arg.as_bytes(), settings.password.as_bytes()),
                    _ => false,
                };
                if ok {
                    authenticated = true;
                    login_failures = 0;
                    on_feedback("FTP signed in. Waiting for the folder listing.");
                    if send_reply(&mut writer, "230 Logged in\r\n").await.is_err() {
                        break;
                    }
                } else {
                    login_failures += 1;
                    on_feedback("FTP sign-in rejected (530). Use the narzo login.");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    if login_failures >= MAX_LOGIN_FAILURES {
                        let _ = send_reply(&mut writer, "421 Too many failed logins\r\n").await;
                        break;
                    }
                    if send_reply(&mut writer, "530 Authentication failed\r\n").await.is_err() {
                        break;
                    }
                }
            }

            "QUIT" => {
                let _ = send_reply(&mut writer, "221 Goodbye\r\n").await;
                break;
            }

            "SYST" => {
                if send_reply(&mut writer, "215 UNIX Type: L8\r\n").await.is_err() {
                    break;
                }
            }

            "FEAT" => {
                let feat = "211-Features:\r\n UTF8\r\n SIZE\r\n MDTM\r\n REST STREAM\r\n MLST type*;size*;modify*;perm*;\r\n TVFS\r\n PASV\r\n EPSV\r\n211 End\r\n";
                if send_reply(&mut writer, feat).await.is_err() {
                    break;
                }
            }

            "OPTS" => {
                if send_reply(&mut writer, "200 Always in UTF-8 mode\r\n").await.is_err() {
                    break;
                }
            }

            "NOOP" => {
                if send_reply(&mut writer, "200 NOOP ok\r\n").await.is_err() {
                    break;
                }
            }

            _ if !authenticated => {
                if send_reply(&mut writer, "530 Please login with USER and PASS\r\n").await.is_err() {
                    break;
                }
            }

            "TYPE" => {
                let code = if arg.starts_with('I') || arg.starts_with('i') || arg.starts_with('A') || arg.starts_with('a') || arg.starts_with("L 8") {
                    "200 Type set\r\n"
                } else {
                    "504 Unsupported type\r\n"
                };
                if send_reply(&mut writer, code).await.is_err() {
                    break;
                }
            }

            "MODE" => {
                let reply = if arg.eq_ignore_ascii_case("S") { "200 Mode S\r\n" } else { "504 Unsupported mode\r\n" };
                if send_reply(&mut writer, reply).await.is_err() {
                    break;
                }
            }

            "STRU" => {
                let reply = if arg.eq_ignore_ascii_case("F") { "200 Structure F\r\n" } else { "504 Unsupported structure\r\n" };
                if send_reply(&mut writer, reply).await.is_err() {
                    break;
                }
            }

            "PWD" | "XPWD" => {
                let path_str = format_path(&cwd).replace('"', "\"\"");
                let reply = format!("257 \"{path_str}\" is current directory\r\n");
                if send_reply(&mut writer, &reply).await.is_err() {
                    break;
                }
            }

            "CWD" | "XCWD" => {
                let target = if arg.is_empty() { "/" } else { arg };
                match normalize_path(&cwd, target) {
                    Ok(next) => match storage.stat(&next) {
                        Ok(entry) if entry.is_dir => {
                            cwd = next;
                            if send_reply(&mut writer, "250 Directory changed\r\n").await.is_err() {
                                break;
                            }
                        }
                        _ => {
                            if send_reply(&mut writer, "550 Directory unavailable\r\n").await.is_err() {
                                break;
                            }
                        }
                    },
                    Err(_) => {
                        if send_reply(&mut writer, "550 Invalid directory\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "CDUP" | "XCUP" => {
                cwd.pop();
                if send_reply(&mut writer, "250 Directory changed\r\n").await.is_err() {
                    break;
                }
            }

            "PASV" => {
                match bind_passive_listener(local_ip).await {
                    Ok((listener, port)) => {
                        let [a, b, c, d] = local_ip.octets();
                        let p1 = port >> 8;
                        let p2 = port & 0xFF;
                        data_target = Some(DataTarget::Passive(listener));
                        let msg = format!("227 Entering Passive Mode ({a},{b},{c},{d},{p1},{p2})\r\n");
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        if send_reply(&mut writer, "425 Cannot open passive socket\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "EPSV" => {
                match bind_passive_listener(local_ip).await {
                    Ok((listener, port)) => {
                        data_target = Some(DataTarget::Passive(listener));
                        let msg = format!("229 Entering Extended Passive Mode (|||{port}|)\r\n");
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        if send_reply(&mut writer, "425 Cannot open passive socket\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "PORT" => {
                match parse_port_arg(arg, peer_ip) {
                    Some(addr) => {
                        data_target = Some(DataTarget::Active(addr));
                        if send_reply(&mut writer, "200 PORT command successful\r\n").await.is_err() {
                            break;
                        }
                    }
                    None => {
                        if send_reply(&mut writer, "501 Invalid PORT argument\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "REST" => {
                match arg.parse::<u64>() {
                    Ok(off) => {
                        rest_offset = off;
                        let msg = format!("350 Restart position accepted ({off})\r\n");
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        if send_reply(&mut writer, "501 Invalid REST offset\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "SIZE" => {
                let res = normalize_path(&cwd, arg).and_then(|p| storage.stat(&p));
                match res {
                    Ok(entry) if !entry.is_dir => {
                        let msg = format!("213 {}\r\n", entry.size);
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    _ => {
                        if send_reply(&mut writer, "550 File unavailable\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "MDTM" => {
                let res = normalize_path(&cwd, arg).and_then(|p| storage.stat(&p));
                match res {
                    Ok(entry) => {
                        let msg = format!("213 {}\r\n", format_mlsd_time(entry.modified_ms));
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        if send_reply(&mut writer, "550 File unavailable\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "MLST" => {
                let target_path = if arg.is_empty() {
                    Ok(cwd.clone())
                } else {
                    normalize_path(&cwd, arg)
                };
                match target_path.and_then(|p| storage.stat(&p).map(|e| (p, e))) {
                    Ok((p, entry)) => {
                        let line = format_mlsd_entry(&entry, Some(&format_path(&p)));
                        let msg = format!("250-Listing {}\r\n {line}250 End\r\n", format_path(&p));
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        if send_reply(&mut writer, "550 Path unavailable\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "LIST" | "NLST" | "MLSD" => {
                let clean_arg = strip_list_flags(arg);
                let target_res = if clean_arg.is_empty() {
                    Ok(cwd.clone())
                } else {
                    normalize_path(&cwd, clean_arg)
                };
                let Some(target) = data_target.take() else {
                    if send_reply(&mut writer, "425 Use PASV or EPSV first\r\n").await.is_err() {
                        break;
                    }
                    continue;
                };
                let listing_res = target_res.and_then(|p| {
                    let st = storage.stat(&p)?;
                    if st.is_dir {
                        storage.list(&p)
                    } else {
                        Ok(vec![st])
                    }
                });
                match listing_res {
                    Ok(entries) => {
                        if send_reply(&mut writer, "150 Opening data connection\r\n").await.is_err() {
                            break;
                        }
                        match open_data_stream(target, peer_ip).await {
                            Ok(mut data_stream) => {
                                let payload = format_listing(&cmd, &entries);
                                if data_stream.write_all(payload.as_bytes()).await.is_ok()
                                    && data_stream.shutdown().await.is_ok()
                                {
                                    on_feedback("The PC received the folder listing.");
                                    if send_reply(&mut writer, "226 Transfer complete\r\n").await.is_err() {
                                        break;
                                    }
                                } else {
                                    on_feedback("FTP could not list the folder (426).");
                                    if send_reply(&mut writer, "426 Data connection failed\r\n").await.is_err() {
                                        break;
                                    }
                                }
                            }
                            Err(_) => {
                                on_feedback("FTP could not list the folder (425).");
                                if send_reply(&mut writer, "425 Can't open data connection\r\n").await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Err(_) => {
                        on_feedback("FTP could not list the folder (550).");
                        if send_reply(&mut writer, "550 Path unavailable\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }

            "RETR" => {
                let offset = std::mem::take(&mut rest_offset);
                let Some(target) = data_target.take() else {
                    if send_reply(&mut writer, "425 Use PASV or EPSV first\r\n").await.is_err() {
                        break;
                    }
                    continue;
                };
                let open_res = normalize_path(&cwd, arg).and_then(|p| storage.open_read(&p, offset));
                match open_res {
                    Ok(OpenRead::File { file, size }) => {
                        if send_reply(&mut writer, "150 Opening binary data connection\r\n").await.is_err() {
                            break;
                        }
                        match open_data_stream(target, peer_ip).await {
                            Ok(data_stream) => {
                                match send_file_to_socket(file, size, offset, data_stream, cancel.clone()).await {
                                    Ok(_) => {
                                        if send_reply(&mut writer, "226 Transfer complete\r\n").await.is_err() {
                                            break;
                                        }
                                    }
                                    Err(_) => {
                                        if send_reply(&mut writer, "426 Transfer aborted\r\n").await.is_err() {
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                if send_reply(&mut writer, "425 Can't open data connection\r\n").await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Err(err) => {
                        let reply = error_reply(err, "550 File unavailable\r\n");
                        if send_reply(&mut writer, reply).await.is_err() {
                            break;
                        }
                    }
                }
            }

            "STOR" | "APPE" => {
                let append = cmd == "APPE";
                let offset = std::mem::take(&mut rest_offset);
                let Some(target) = data_target.take() else {
                    if send_reply(&mut writer, "425 Use PASV or EPSV first\r\n").await.is_err() {
                        break;
                    }
                    continue;
                };
                let path = match normalize_path(&cwd, arg) {
                    Ok(path) => path,
                    Err(err) => {
                        if send_reply(&mut writer, error_reply(err, "550 Invalid path\r\n")).await.is_err() {
                            break;
                        }
                        continue;
                    }
                };
                if !settings.writable {
                    if send_reply(&mut writer, "550 Shared storage is read-only\r\n").await.is_err() {
                        break;
                    }
                    continue;
                }
                if send_reply(&mut writer, "150 Opening binary data connection\r\n").await.is_err() {
                    break;
                }
                let reply = match open_data_stream(target, peer_ip).await {
                    Ok(data_stream) => match storage.open_write(&path, offset, append) {
                        Ok(OpenWrite::File { file }) => {
                            match recv_file_from_socket(file, data_stream, cancel.clone()).await {
                                Ok(_) => "226 Transfer complete\r\n",
                                Err(_) => "426 Transfer aborted\r\n",
                            }
                        }
                        Err(err) => error_reply(err, "450 File cannot be written\r\n"),
                    },
                    Err(_) => "425 Can't open data connection\r\n",
                };
                if send_reply(&mut writer, reply).await.is_err() {
                    break;
                }
            }

            "MKD" | "XMKD" => {
                let res = normalize_path(&cwd, arg).and_then(|p| {
                    storage.mkdir(&p)?;
                    Ok(format_path(&p))
                });
                match res {
                    Ok(path_str) => {
                        let msg = format!("257 \"{}\" created\r\n", path_str.replace('"', "\"\""));
                        if send_reply(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        if send_reply(&mut writer, error_reply(err, "550 Could not create folder\r\n")).await.is_err() {
                            break;
                        }
                    }
                }
            }

            "DELE" | "RMD" | "XRMD" => {
                let res = normalize_path(&cwd, arg).and_then(|p| storage.delete(&p));
                match res {
                    Ok(()) => {
                        if send_reply(&mut writer, "250 Deleted\r\n").await.is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        if send_reply(&mut writer, error_reply(err, "450 Could not delete\r\n")).await.is_err() {
                            break;
                        }
                    }
                }
            }

            "RNFR" => {
                let res = normalize_path(&cwd, arg).and_then(|p| {
                    let st = storage.stat(&p)?;
                    if !st.removable {
                        return Err(StorageError::PermissionDenied);
                    }
                    Ok(p)
                });
                match res {
                    Ok(p) => {
                        rename_from = Some(p);
                        if send_reply(&mut writer, "350 Ready for destination name\r\n").await.is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        rename_from = None;
                        if send_reply(&mut writer, error_reply(err, "550 File unavailable\r\n")).await.is_err() {
                            break;
                        }
                    }
                }
            }

            "RNTO" => {
                let Some(from) = rename_from.take() else {
                    if send_reply(&mut writer, "503 Send RNFR first\r\n").await.is_err() {
                        break;
                    }
                    continue;
                };
                let res = normalize_path(&cwd, arg).and_then(|to| storage.rename(&from, &to));
                match res {
                    Ok(()) => {
                        if send_reply(&mut writer, "250 Renamed\r\n").await.is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        if send_reply(&mut writer, error_reply(err, "550 Could not rename\r\n")).await.is_err() {
                            break;
                        }
                    }
                }
            }

            "ABOR" => {
                data_target = None;
                if send_reply(&mut writer, "226 Abort successful\r\n").await.is_err() {
                    break;
                }
            }

            _ => {
                if send_reply(&mut writer, "502 Command not implemented\r\n").await.is_err() {
                    break;
                }
            }
        }
    }
}

fn error_reply(err: StorageError, default: &'static str) -> &'static str {
    match err {
        StorageError::PermissionDenied => "450 Permission denied\r\n",
        StorageError::NotFound | StorageError::InvalidName | StorageError::NotADirectory => {
            "550 Path unavailable\r\n"
        }
        StorageError::AlreadyExists => "550 Already exists\r\n",
        StorageError::IsADirectory => "550 Is a directory\r\n",
        StorageError::Unavailable(_) => default,
    }
}

async fn read_crlf_line<R: AsyncBufReadExt + Unpin>(reader: &mut R, out: &mut Vec<u8>) -> std::io::Result<usize> {
    let n = reader.take(MAX_CONTROL_LINE).read_until(b'\n', out).await?;
    if n != 0 && !out.ends_with(b"\n") {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Incomplete or oversized FTP command"));
    }
    Ok(n)
}

async fn send_reply(writer: &mut tokio::net::tcp::OwnedWriteHalf, msg: &str) -> std::io::Result<()> {
    writer.write_all(msg.as_bytes()).await?;
    writer.flush().await
}

async fn bind_passive_listener(ip: Ipv4Addr) -> std::io::Result<(TcpListener, u16)> {
    let listener = TcpListener::bind(SocketAddr::from((ip, 0))).await?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

async fn open_data_stream(target: DataTarget, expected_peer: IpAddr) -> std::io::Result<TcpStream> {
    match target {
        DataTarget::Passive(listener) => {
            let fut = async {
                loop {
                    let (stream, remote) = listener.accept().await?;
                    if remote.ip() == expected_peer {
                        return Ok::<TcpStream, std::io::Error>(stream);
                    }
                }
            };
            tokio::time::timeout(DATA_CONNECT_TIMEOUT, fut)
                .await
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Data timeout"))?
        }
        DataTarget::Active(addr) => {
            tokio::time::timeout(DATA_CONNECT_TIMEOUT, TcpStream::connect(addr))
                .await
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Active timeout"))?
        }
    }
}

fn parse_port_arg(arg: &str, expected_peer: IpAddr) -> Option<SocketAddr> {
    let mut nums = arg.split(',').map(|s| s.trim().parse::<u8>().ok());
    let a = nums.next()??;
    let b = nums.next()??;
    let c = nums.next()??;
    let d = nums.next()??;
    let p1 = nums.next()?? as u16;
    let p2 = nums.next()?? as u16;
    if nums.next().is_some() {
        return None;
    }
    let ip = Ipv4Addr::new(a, b, c, d);
    if IpAddr::V4(ip) != expected_peer {
        return None;
    }
    let port = (p1 << 8) | p2;
    if port == 0 {
        return None;
    }
    Some(SocketAddr::from((ip, port)))
}

fn strip_list_flags(arg: &str) -> &str {
    let trimmed = arg.trim();
    if let Some(first) = trimmed.split_whitespace().next() {
        if first.starts_with('-') && first.len() <= 5 && first[1..].bytes().all(|b| b.is_ascii_alphabetic()) {
            return trimmed[first.len()..].trim_start();
        }
    }
    trimmed
}

fn format_listing(cmd: &str, entries: &[FileEntry]) -> String {
    let mut sorted: Vec<&FileEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut out = String::with_capacity(sorted.len() * 64);
    match cmd {
        "NLST" => {
            for e in sorted {
                out.push_str(&e.name);
                out.push_str("\r\n");
            }
        }
        "MLSD" => {
            for e in sorted {
                out.push_str(&format_mlsd_entry(e, None));
            }
        }
        _ => {
            // Unix `ls -l` format expected by Windows File Explorer WinINet.
            for e in sorted {
                let kind = if e.is_dir { 'd' } else { '-' };
                let perm = if e.is_dir {
                    if e.writable { "rwxr-xr-x" } else { "r-xr-xr-x" }
                } else if e.writable {
                    "rw-r--r--"
                } else {
                    "r--r--r--"
                };
                let date_str = format_unix_list_time(e.modified_ms, now_secs);
                let _ = write!(
                    out,
                    "{kind}{perm} 1 {USERNAME} {USERNAME} {:>12} {date_str} {}\r\n",
                    e.size, e.name
                );
            }
        }
    }
    out
}

fn format_mlsd_entry(entry: &FileEntry, override_name: Option<&str>) -> String {
    let kind = if entry.is_dir { "dir" } else { "file" };
    let perm = if entry.is_dir {
        if entry.writable { "elcmpd" } else { "el" }
    } else if entry.writable {
        "adfrw"
    } else {
        "r"
    };
    let modify = format_mlsd_time(entry.modified_ms);
    let name = override_name.unwrap_or(&entry.name);
    if entry.is_dir {
        format!("type={kind};modify={modify};perm={perm}; {name}\r\n")
    } else {
        format!("type={kind};size={};modify={modify};perm={perm}; {name}\r\n", entry.size)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff: u8 = if a.len() == b.len() { 0 } else { 1 };
    for i in 0..max_len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0
}

fn format_mlsd_time(ms: i64) -> String {
    let (y, m, d, hh, mm, ss) = civil_from_unix_secs(ms.div_euclid(1000));
    format!("{y:04}{m:02}{d:02}{hh:02}{mm:02}{ss:02}")
}

fn format_unix_list_time(ms: i64, now_secs: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let secs = ms.div_euclid(1000);
    let (y, m, d, hh, mm, _) = civil_from_unix_secs(secs);
    let mon = MONTHS.get((m.saturating_sub(1)) as usize).copied().unwrap_or("Jan");
    if (now_secs - secs).abs() < 15_552_000 {
        format!("{mon} {d:2} {hh:02}:{mm:02}")
    } else {
        format!("{mon} {d:2}  {y:04}")
    }
}

/// Howard Hinnant's civil-from-days algorithm (UTC, zero heap allocation).
fn civil_from_unix_secs(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    (y, m as u32, d as u32, hh, mm, ss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_unix_list_and_strips_flags() {
        assert_eq!(strip_list_flags("-la"), "");
        assert_eq!(strip_list_flags("-l /Music"), "/Music");
        assert_eq!(strip_list_flags("my-file.txt"), "my-file.txt");

        let entries = vec![FileEntry {
            name: "narzo-fixture.txt".into(),
            is_dir: false,
            size: 24,
            modified_ms: 1_765_047_420_000,
            writable: false,
            removable: false,
        }];
        let out = format_listing("LIST", &entries);
        assert!(out.starts_with("-r--r--r-- 1 narzo narzo           24 "));
        assert!(out.ends_with("narzo-fixture.txt\r\n"));
    }

    #[test]
    fn constant_time_compare_works() {
        assert!(constant_time_eq(b"secret123", b"secret123"));
        assert!(!constant_time_eq(b"secret123", b"secret124"));
        assert!(!constant_time_eq(b"secret123", b"secret"));
    }
}

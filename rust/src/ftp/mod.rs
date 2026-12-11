pub mod commands;
pub mod transfer;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, SockRef, Socket, TcpKeepalive, Type};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::state::{ShareSettings, PORT};
use crate::storage::StorageBackend;

use commands::{run_session, SessionContext};

const MAX_SESSIONS: usize = 16;

#[derive(Clone)]
pub struct FtpConfig {
    pub active_ip: Option<Ipv4Addr>,
    pub settings: ShareSettings,
    pub storage: Option<StorageBackend>,
}

pub struct FtpController {
    config_tx: watch::Sender<Option<FtpConfig>>,
}

impl FtpController {
    pub fn spawn(
        rt: &tokio::runtime::Handle,
        on_listen_state: impl Fn(bool) + Send + Sync + 'static,
        on_feedback: impl Fn(&'static str) + Send + Sync + 'static,
    ) -> Self {
        let (config_tx, config_rx) = watch::channel(None);
        rt.spawn(run_ftp_server(
            config_rx,
            PORT,
            Arc::new(on_listen_state),
            Arc::new(on_feedback),
        ));
        Self { config_tx }
    }

    pub fn update(&self, cfg: Option<FtpConfig>) {
        let _ = self.config_tx.send(cfg);
    }
}

async fn run_ftp_server(
    mut config_rx: watch::Receiver<Option<FtpConfig>>,
    port: u16,
    on_listen_state: Arc<dyn Fn(bool) + Send + Sync>,
    on_feedback: Arc<dyn Fn(&'static str) + Send + Sync>,
) {
    let mut listener: Option<TcpListener> = None;
    let mut sessions = JoinSet::new();
    let mut cfg = config_rx.borrow_and_update().clone();

    loop {
        let should_listen = cfg
            .as_ref()
            .is_some_and(|c| c.active_ip.is_some() && c.storage.is_some());

        if !should_listen {
            if listener.take().is_some() {
                on_listen_state(false);
            }
            if config_rx.changed().await.is_err() {
                break;
            }
            cfg = config_rx.borrow_and_update().clone();
            continue;
        }

        // Keep the wildcard listener when switching directly between LAN interfaces.
        if listener.is_none() {
            match bind_control_listener(port) {
                Ok(l) => {
                    listener = Some(l);
                    on_listen_state(true);
                }
                Err(err) => {
                    log::warn!("FTP bind on port {port} failed: {err}");
                    on_listen_state(false);
                    tokio::select! {
                        res = config_rx.changed() => {
                            if res.is_err() { break; }
                            cfg = config_rx.borrow_and_update().clone();
                        }
                        _ = tokio::time::sleep(Duration::from_millis(800)) => {}
                    }
                    continue;
                }
            }
        }

        let Some(bound) = listener.as_ref() else {
            continue;
        };

        tokio::select! {
            biased;
            res = config_rx.changed() => {
                if res.is_err() { break; }
                cfg = config_rx.borrow_and_update().clone();
                sessions.shutdown().await;
                if cfg.as_ref().is_some_and(|c| c.active_ip.is_some() && c.storage.is_some()) {
                    on_listen_state(true);
                }
            }
            _ = sessions.join_next(), if !sessions.is_empty() => {}
            accept_res = bound.accept() => {
                match accept_res {
                    Ok((stream, remote)) => {
                        let Some(current_cfg) = cfg.clone() else {
                            continue;
                        };
                        let Some(storage) = current_cfg.storage else {
                            continue;
                        };
                        let Ok(local_addr) = stream.local_addr() else {
                            continue;
                        };
                        let std::net::IpAddr::V4(local_ip) = local_addr.ip() else {
                            continue;
                        };
                        if current_cfg.active_ip != Some(local_ip) {
                            // Reject connections arriving on a non-selected interface (e.g. cellular or stale).
                            continue;
                        }
                        if sessions.len() >= MAX_SESSIONS {
                            continue;
                        }
                        tune_control_socket(&stream);
                        on_feedback("The PC reached FTP. Waiting for sign-in.");

                        let fb = on_feedback.clone();
                        sessions.spawn(async move {
                            let cancel = CancelTransfer(Arc::new(AtomicBool::new(false)));
                            run_session(SessionContext {
                                stream,
                                local_ip,
                                peer_ip: remote.ip(),
                                settings: current_cfg.settings,
                                storage,
                                cancel: cancel.0.clone(),
                                on_feedback: fb,
                            })
                            .await;
                        });
                    }
                    Err(err) => {
                        log::warn!("FTP accept error: {err}");
                        listener = None;
                        on_listen_state(false);
                    }
                }
            }
        }
    }
}

// Blocking file transfers observe cancellation when their session task is dropped.
struct CancelTransfer(Arc<AtomicBool>);

impl Drop for CancelTransfer {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn bind_control_listener(port: u16) -> std::io::Result<TcpListener> {
    let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    #[cfg(not(windows))]
    sock.set_reuse_address(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
    sock.listen(64)?;
    let std_listener: std::net::TcpListener = sock.into();
    TcpListener::from_std(std_listener)
}

fn tune_control_socket(stream: &tokio::net::TcpStream) {
    let sock = SockRef::from(stream);
    // Eliminate Nagle + Delayed-ACK 40-200ms stalls on Windows Explorer's chatty control commands.
    let _ = sock.set_nodelay(true);
    let keepalive = TcpKeepalive::new()
        .with_time(Duration::from_secs(30))
        .with_interval(Duration::from_secs(5));
    #[cfg(not(windows))]
    let keepalive = keepalive.with_retries(3);
    let _ = sock.set_tcp_keepalive(&keepalive);
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        use std::os::fd::AsRawFd;
        let timeout_ms: libc::c_uint = 8_000;
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::IPPROTO_TCP,
                libc::TCP_USER_TIMEOUT,
                &timeout_ms as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::c_uint>() as libc::socklen_t,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::volume::VolumeBackend;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;

    struct Client(BufReader<TcpStream>);

    impl Client {
        async fn connect(port: u16) -> Self {
            let mut client = Self(BufReader::new(
                TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap(),
            ));
            client.reply("220").await;
            client
        }

        async fn reply(&mut self, expected: &str) -> String {
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(2), self.0.read_line(&mut line))
                .await.unwrap().unwrap();
            assert!(line.starts_with(expected), "Expected {expected}, got {line:?}");
            line
        }

        async fn command(&mut self, command: &str, expected: &str) -> String {
            self.0.get_mut().write_all(format!("{command}\r\n").as_bytes()).await.unwrap();
            self.reply(expected).await
        }

        async fn data(&mut self) -> TcpStream {
            let reply = self.command("EPSV", "229").await;
            let port = reply.split('|').nth(3).unwrap().parse::<u16>().unwrap();
            TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap()
        }

        async fn download(&mut self, command: &str) -> Vec<u8> {
            let mut data = self.data().await;
            self.command(command, "150").await;
            let mut bytes = Vec::new();
            tokio::time::timeout(Duration::from_secs(2), data.read_to_end(&mut bytes))
                .await.unwrap().unwrap();
            self.reply("226").await;
            bytes
        }
    }

    #[tokio::test]
    async fn ftp_round_trip_and_same_address_restart() {
        let root = std::env::temp_dir().join(format!("narzo-ftp-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _fixture = Fixture(root.clone());
        std::fs::write(root.join("fixture.txt"), b"original bytes").unwrap();

        let occupied = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = occupied.local_addr().unwrap().port();
        let (tx, rx) = watch::channel(None);
        let (status_tx, mut status_rx) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(run_ftp_server(rx, port, Arc::new(move |ready| {
            let _ = status_tx.send(ready);
        }), Arc::new(|_| {})));
        let config = FtpConfig {
            active_ip: Some(Ipv4Addr::LOCALHOST),
            settings: ShareSettings { anonymous: true, writable: true, ..ShareSettings::default() },
            storage: Some(StorageBackend::Volume(Arc::new(VolumeBackend::new(&root, true).unwrap()))),
        };
        tx.send(Some(config.clone())).unwrap();
        assert_eq!(status_rx.recv().await, Some(false));
        drop(occupied);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), status_rx.recv())
                .await.unwrap(),
            Some(true)
        );

        let mut client = Client::connect(port).await;
        client.command("USER anonymous", "331").await;
        client.command("PASS", "230").await;
        client.command("TYPE I", "200").await;
        assert!(String::from_utf8(client.download("LIST").await).unwrap().contains("fixture.txt"));
        client.command("REST 9", "350").await;
        assert_eq!(client.download("RETR fixture.txt").await, b"bytes");

        let mut data = client.data().await;
        client.command("STOR upload.txt", "150").await;
        data.write_all(b"uploaded bytes").await.unwrap();
        data.shutdown().await.unwrap();
        client.reply("226").await;
        assert_eq!(client.download("RETR upload.txt").await, b"uploaded bytes");
        client.command("RNFR upload.txt", "350").await;
        client.command("RNTO renamed.txt", "250").await;
        client.command("DELE renamed.txt", "250").await;

        // A failed data connection must leave an existing file intact.
        let unused = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let unused_port = unused.local_addr().unwrap().port();
        drop(unused);
        client.command(&format!("PORT 127,0,0,1,{},{}", unused_port / 256, unused_port % 256), "200").await;
        client.command("STOR fixture.txt", "150").await;
        client.reply("425").await;
        assert_eq!(client.download("RETR fixture.txt").await, b"original bytes");

        // A full set of idle sessions must not consume slots on reconnect.
        let mut old_clients = vec![client];
        for _ in 1..MAX_SESSIONS {
            old_clients.push(Client::connect(port).await);
        }
        for _ in 0..3 {
            tx.send(None).unwrap();
            assert_eq!(status_rx.recv().await, Some(false));
            tx.send(Some(config.clone())).unwrap();
            assert_eq!(status_rx.recv().await, Some(true));
            let mut fresh = Client::connect(port).await;
            fresh.command("USER anonymous", "331").await;
            fresh.command("PASS", "230").await;
            fresh.command("QUIT", "221").await;
        }
        for mut old in old_clients {
            let mut line = String::new();
            assert_eq!(tokio::time::timeout(Duration::from_secs(2), old.0.read_line(&mut line))
                .await.unwrap().unwrap(), 0);
        }
        drop(tx);
        server.await.unwrap();
    }
}

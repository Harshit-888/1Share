use std::fs::File;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpStream;

use crate::platform;

const BUFFER_BYTES: usize = 64 * 1024;
const DATA_IO_TIMEOUT: Duration = Duration::from_secs(15);

struct TransferWakeGuard;

impl TransferWakeGuard {
    fn acquire() -> Self {
        platform::acquire_transfer_wakelock();
        Self
    }
}

impl Drop for TransferWakeGuard {
    fn drop(&mut self) {
        platform::release_transfer_wakelock();
    }
}

/// Transfers a file to an FTP data connection using kernel-space zero-copy `sendfile(2)`
/// on Linux/Android when supported by the descriptor, falling back seamlessly to a 64 KiB
/// reusable buffer if a virtual SAF provider fd rejects `sendfile`.
pub async fn send_file_to_socket(
    file: File,
    total_size: u64,
    start_offset: u64,
    stream: TcpStream,
    cancel: Arc<AtomicBool>,
) -> io::Result<u64> {
    let std_stream = stream.into_std()?;
    tokio::task::spawn_blocking(move || {
        let _wake = TransferWakeGuard::acquire();
        std_stream.set_nonblocking(false)?;
        let _ = std_stream.set_write_timeout(Some(DATA_IO_TIMEOUT));
        send_file_blocking(file, total_size, start_offset, std_stream, &cancel)
    })
    .await
    .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?
}

fn send_file_blocking(
    mut file: File,
    total_size: u64,
    start_offset: u64,
    mut std_stream: std::net::TcpStream,
    cancel: &AtomicBool,
) -> io::Result<u64> {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        use std::os::fd::AsRawFd;
        let out_fd = std_stream.as_raw_fd();
        let in_fd = file.as_raw_fd();
        let Ok(mut offset) = start_offset.try_into() else {
            return copy_buffered_read(&mut file, &mut std_stream, cancel);
        };
        let mut remaining = total_size.saturating_sub(start_offset);
        if total_size == 0 {
            // A SAF provider can return a pipe whose stat size is zero.
            return copy_buffered_read(&mut file, &mut std_stream, cancel);
        }
        let mut sent_total: u64 = 0;

        while remaining > 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Aborted"));
            }
            let chunk = remaining.min(4 * 1024 * 1024) as libc::size_t;
            #[cfg(target_os = "android")]
            let n = unsafe { libc::sendfile64(out_fd, in_fd, &mut offset, chunk) };
            #[cfg(target_os = "linux")]
            let n = unsafe { libc::sendfile(out_fd, in_fd, &mut offset, chunk) };
            if n > 0 {
                let wrote = n as u64;
                remaining = remaining.saturating_sub(wrote);
                sent_total += wrote;
            } else if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "File changed while it was being transferred",
                ));
            } else {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if sent_total == 0
                    && matches!(
                        err.raw_os_error(),
                        Some(libc::EINVAL) | Some(libc::ESPIPE) | Some(libc::ENOSYS)
                    )
                {
                    // Fall through to buffered copy for virtual/non-page-cache SAF fds.
                    return copy_buffered_read(&mut file, &mut std_stream, cancel);
                }
                return Err(err);
            }
        }
        let _ = std_stream.shutdown(std::net::Shutdown::Write);
        return Ok(sent_total);
    }

    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        let _ = (total_size, start_offset);
        copy_buffered_read(&mut file, &mut std_stream, cancel)
    }
}

fn copy_buffered_read(
    file: &mut File,
    stream: &mut std::net::TcpStream,
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let mut buf = vec![0u8; BUFFER_BYTES];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Aborted"));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        total += n as u64;
    }
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(total)
}

/// Streams incoming upload bytes from the FTP data connection into `file`
/// with a 64 KiB buffer. Socket buffers use the OS defaults.
pub async fn recv_file_from_socket(
    mut file: File,
    stream: TcpStream,
    cancel: Arc<AtomicBool>,
) -> io::Result<u64> {
    let mut std_stream = stream.into_std()?;
    tokio::task::spawn_blocking(move || {
        let _wake = TransferWakeGuard::acquire();
        std_stream.set_nonblocking(false)?;
        let _ = std_stream.set_read_timeout(Some(DATA_IO_TIMEOUT));
        let mut buf = vec![0u8; BUFFER_BYTES];
        let mut total = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Aborted"));
            }
            let n = std_stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Aborted"));
            }
            file.write_all(&buf[..n])?;
            total += n as u64;
        }
        file.flush()?;
        Ok(total)
    })
    .await
    .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?
}

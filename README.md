# 1Share

1Share is a high-performance Android FTP server built with a **pure-Rust UI (`egui` + `eframe` + OpenGL ES `glow` + AccessKit)** and a **pure-Rust networking/storage core (`Tokio` + Linux `sendfile` + Netlink + custom RFC 6762 mDNS)** wrapped by a minimal Android shell (`NativeActivity` + `connectedDevice` Foreground `Service`).

## Architecture & Optimizations

- **Pure-Rust UI (`rust/src/ui.rs`)**: Event-driven `egui` + `glow` renderer with short sheet and button transitions, styled with 1Share's Material 3 Expressive palette and AccessKit semantics.
- **High-Throughput Windows Explorer FTP (`rust/src/ftp/`)**:
  - A single wildcard listener on port 2121, with automatic bind retry if the port is occupied. FTP sessions on a disconnected network are closed so they do not consume the next connection's slots.
  - `TCP_NODELAY` on control sockets to eliminate 40–200 ms Nagle/Delayed-ACK stalls during Windows File Explorer's rapid `CWD`/`SIZE`/`MDTM`/`LIST` bursts.
  - Kernel-space zero-copy `sendfile(2)` for `RETR` downloads (on whole-volume `openat` descriptors and seekable SAF `ParcelFileDescriptor`s) with a 64 KiB buffered fallback and OS-managed socket buffers.
  - TCP keepalive starts after 30 seconds of inactivity as a fallback. Network changes close stale sessions promptly, and transfers hold a partial wake lock only while copying file data.
  - Dynamic per-connection `PASV`/`EPSV` IP matching `control_socket.local_addr().ip()`, `SYST` (`UNIX Type: L8`), `FEAT` (`UTF8`, `SIZE`, `MDTM`, `REST STREAM`, `MLST`, `PASV`, `EPSV`), `LIST` flag stripping (`-la`), and Unix `ls -l` output.
- **Instant Hotspot Reconnect & mDNS (`rust/src/net_monitor.rs`, `rust/src/mdns.rs`)**:
  - Android network callbacks and Linux Netlink react to hotspot and Wi-Fi changes. A 30-second fallback checks healthy shares for missed events, with faster retries while waiting for the network or storage. Reconciliation has no periodic timer when sharing is off.
  - Custom RFC 6762 UDP mDNS responder bound per active interface (`socket2`) sending `TTL=0` goodbye packets on teardown, unsolicited Cache-Flush (`0x8000`) announcement bursts with a short 15 s TTL on reconnect, and `NSEC` negative `AAAA` replies with inline `A` records so Windows 11 resolves `narzo.local` without IPv6 timeout stalls.
- **Storage Backends (`rust/src/storage/`)**:
  - Whole-volume mode uses `openat(..., O_NOFOLLOW)` and `fstatat(..., AT_SYMLINK_NOFOLLOW)` (blocks symlinks and `Android/data` + `Android/obb` without JVM path allocations).
  - SAF folder mode uses a bounded directory cache (3 s TTL, invalidated on writes) and detaches raw `ParcelFileDescriptor` handles directly into Rust.

## Open in VS Code

Open this folder with **File → Open Folder**, or run `code .` from the project root. The Android app is in `app/` and the Rust implementation is in `rust/`.

## Build Requirements

1. **Android SDK**: Platform 37, Build Tools 37.0.0, Android NDK and a Gradle-compatible JDK. The Windows build was verified with NDK 28.2.13676358 and JDK 25.
2. **Rust Toolchain**:
   ```sh
   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
   cargo install cargo-ndk
   ```
3. **Build APK** (from this directory, with `ANDROID_HOME` and `ANDROID_NDK_HOME` set):
   ```sh
   ./gradlew :app:assembleDebug
   ```
   For a single-ABI build, add `"-Pnarzo.abis=arm64-v8a"`. Run `cargo test --locked` inside `rust/` to exercise settings, path boundaries, FTP transfers and reconnects, endpoint selection, and mDNS wire packets. The same suite can run on an Android emulator using `cargo ndk -t x86_64 --platform 26 test --locked --no-run`, then pushing the generated test executable to `/data/local/tmp` and running it with `TMPDIR=/data/local/tmp`.

On Windows, use `.\gradlew.bat :app:assembleDebug` from PowerShell. Set `JAVA_HOME` to a compatible JDK and set the Android SDK and NDK paths for your machine. The debug APK is written to `app/build/outputs/apk/debug/app-debug.apk`.

Cargo uses the patched copies under `rust/vendor/`. The egui_glow patch enables high-precision Android shader rendering, and the winit patch lets the Android activity recreate its event loop. Local SDK settings, signing keys, build output, and installed dependencies belong outside the repository. See the notices in `rust/vendor/` and `rust/assets/fonts/` for third-party terms.

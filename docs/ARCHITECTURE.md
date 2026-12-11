# 1Share Architecture & Internals

This document details the runtime model, networking design, FTP compatibility layer, RFC 6762 mDNS behavior, storage security boundaries, and vendored UI patches inside **1Share**.

---

## 1. System Overview & Threading Model

1Share is structured around a **single-engine Rust core** (`ShareEngine` in [`rust/src/lib.rs`](../rust/src/lib.rs)) driven simultaneously by two Android entry points through a small JNI layer ([`NativeBridge.kt`](../app/src/main/java/app/narzoshare/NativeBridge.kt)):

```text
+-----------------------------------------------------------------------+
| Android Process (app.narzoshare)                                      |
|                                                                       |
|  MainActivity (NativeActivity)         ShareService (Foreground)      |
|  - Edge-to-edge WindowInsets           - connectedDevice FGS type     |
|  - SAF ACTION_OPEN_DOCUMENT_TREE       - WifiManager.MulticastLock    |
|  - MANAGE_EXTERNAL_STORAGE prompt      - Transfer PARTIAL_WAKE_LOCK   |
|  - Clipboard & POST_NOTIFICATIONS      - NarzoShare-NetHints thread   |
+-------------------+-------------------------------+-------------------+
                    | JNI (NativeBridge)            | JNI (NativeBridge)
                    v                               v
+-----------------------------------------------------------------------+
| libnarzo_share.so (OnceLock<Arc<ShareEngine>>)                        |
|                                                                       |
|  UI Thread (winit + eframe + egui_glow)                               |
|  - Reads immutable UiSnapshot from RwLock<EngineInner>                |
|  - Renders Material 3 Expressive UI + AccessKit tree via OpenGL ES    |
|                                                                       |
|  Tokio Runtime ("narzo-net", 2 worker threads)                        |
|  ├─ run_netlink_watcher()      (NETLINK_ROUTE RTMGRP_LINK | IPV4)     |
|  ├─ run_reconcile_loop()       (60 ms coalesce + adaptive watchdog)   |
|  ├─ run_ftp_server()           (TCP :2121 + up to 16 session tasks)   |
|  ├─ run_mdns_loop()            (UDP 224.0.0.251:5353 per-iface)       |
|  └─ spawn_blocking(...)        (sendfile64 / 64 KiB socket I/O)       |
+-----------------------------------------------------------------------+
```

### Key Runtime Guarantees

- **Zero third-party Kotlin/Java dependencies:** [`app/build.gradle.kts`](../app/build.gradle.kts) declares an empty `dependencies {}` block, keeping APK size minimal and eliminating AndroidX/Jetpack initialization overhead.
- **Process-wide engine initialization:** `ShareEngine` lives in a `OnceLock` so the foreground `ShareService` continues serving even when `MainActivity` is destroyed or backgrounded, and re-attaching `MainActivity` immediately reflects live status.
- **Wake-lock discipline:** `WifiManager.MulticastLock` (`NarzoShare:mDNS`) is held only while `ShareService` is active; `PowerManager.PARTIAL_WAKE_LOCK` (`NarzoShare:transfer`) is acquired via an RAII guard (`TransferWakeGuard`) strictly for the duration of active data transfers (with a 60-minute safety cap).

---

## 2. State Machine & Adaptive Reconciliation

All server state transitions flow through [`ShareEngine::reconcile_once`](../rust/src/lib.rs) and derive a clean `ServerStatus` ([`rust/src/state.rs`](../rust/src/state.rs)):

```mermaid
stateDiagram-v2
    [*] --> Off
    Off --> Starting: User taps Start sharing
    Starting --> Waiting: Service active, no Wi-Fi/SoftAP IP
    Waiting --> Publishing: Active IP selected & storage verified
    Waiting --> FolderError: Selected storage inaccessible
    Publishing --> Ready: mDNS burst sent on active IP
    Publishing --> AddressError: mDNS socket bind/send failed
    Publishing --> ServerError: FTP port 2121 bind failed
    Ready --> Waiting: Network lost (Netlink / callback)
    Ready --> Off: User taps Stop sharing or notification Stop
```

### Reconciliation Triggers & Coalescing

1. **Event-driven signals:** Android `ConnectivityManager.NetworkCallback`, `WIFI_AP_STATE_CHANGED`, API 36+ `TetheringManager.TetheringEventCallback`, and Linux `NETLINK_ROUTE` (`RTMGRP_LINK | RTMGRP_IPV4_IFADDR`) push wakeups into an unbounded channel.
2. **60 ms burst coalescing:** `run_reconcile_loop` waits `60 ms` after the first wakeup and drains duplicate signals before inspecting interfaces—preventing redundant socket churn during multi-interface transitions.
3. **Adaptive watchdog:**
   - **Sharing stopped:** No background timer (`std::future::pending()`).
   - **Waiting for IP or storage recovery:** Polls every `2 s` to catch OEM hotspot quirks or permission grants.
   - **Healthy active share:** Low-overhead `30 s` safety check.
4. **Generation fencing:** A monotonic `sharing_generation` counter ensures in-flight reconciles cannot overwrite a newer user stop/restart action.

---

## 3. Endpoint Selection Priority

[`select_endpoint`](../rust/src/net_monitor.rs) evaluates current IPv4 interfaces (`getifaddrs` on Android/Linux) alongside `AndroidNetworkHints` in strict priority order:

1. **Confirmed hotspot / tethered interfaces** reported by `TetheringManager` (API 36+) or `WIFI_AP_STATE_CHANGED` with a site-local IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`).
2. **Unconfirmed SoftAP heuristic:** If Android has not reported a tethered interface name yet, matches typical Wi-Fi/AP interface prefixes (`wlan`, `swlan`, `ap`, `softap`, `wifi`, `wigig`, `wl`, `mlan`, `tiwlan`, `br-wlan`, `brwifi`) whose site-local IP differs from known station Wi-Fi IPs.
3. **Active Wi-Fi station interfaces** reported by `ConnectivityManager` (`TRANSPORT_WIFI`, excluding link-local and loopback).
4. **Station IP fallback** if interface names were not yet populated.

---

## 4. FTP Server & Windows File Explorer Optimizations

Located in [`rust/src/ftp/`](../rust/src/ftp/mod.rs):

- **Control socket tuning:**
  - Single wildcard listener (`0.0.0.0:2121`) preserved across direct LAN interface switches, with automatic `800 ms` bind retry if port `2121` is temporarily occupied.
  - `TCP_NODELAY` enabled on every accepted control stream to eliminate 40–200 ms Nagle / Delayed-ACK stalls during rapid `CWD` / `SIZE` / `MDTM` / `LIST` bursts from Windows File Explorer (WinINet).
  - `SO_KEEPALIVE` configured with `30 s` idle, `10 s` interval, `3` probes (`300 s` application control idle timeout).
  - Concurrent session cap `MAX_SESSIONS = 16`. When network configuration changes or sharing stops, `sessions.shutdown()` and an atomic `cancel` flag immediately terminate stale connections.
- **Passive & Active Data Sockets:**
  - `PASV` and `EPSV` dynamically inspect `control_socket.local_addr()` so passive replies always advertise the exact interface IP the client connected to.
  - Accepted passive data peers and `PORT` targets are validated against the control socket's `peer_ip` (`15 s` timeout).
- **Listings & Timestamps:**
  - Strips leading flags such as `-la` from `LIST` arguments.
  - Emits Unix `ls -l` lines (`LIST`), machine-readable `MLSD`/`MLST` facts (`type`, `size`, `modify`, `perm`), and UTC timestamps computed via Howard Hinnant's zero-allocation civil-calendar algorithm.
- **Zero-Copy Data Plane (`transfer.rs`):**
  - `RETR` invokes `libc::sendfile64` (Android) / `libc::sendfile` (Linux) in up to `4 MiB` chunks inside `spawn_blocking`.
  - If a virtual/pipe SAF provider rejects `sendfile` (`EINVAL`, `ESPIPE`, `ENOSYS`, or `0`-byte stat size), it falls back transparently to a `64 KiB` buffered copy loop.
  - `STOR` / `APPE` stream uploads with `64 KiB` buffers and `sync_all()` on completion.

---

## 5. Custom RFC 6762 mDNS Responder

Implemented in [`rust/src/mdns.rs`](../rust/src/mdns.rs) without external mDNS crates:

- **Per-interface multicast sockets:** Binds `0.0.0.0:5353` via `socket2` with `SO_REUSEADDR`, `SO_REUSEPORT` (Unix), `IP_MULTICAST_IF(ip)`, `IP_MULTICAST_TTL(255)`, and joins `224.0.0.251` on the selected interface IP.
- **Windows 11 `AAAA` stall prevention:** When Windows resolves `narzo.local` over dual-stack DNS, waiting for an unanswered `AAAA` query can cause multi-second delays. 1Share responds immediately with an `NSEC` record declaring only type `A` (`0x40` bitmap) and attaches the `A` record in the Additional section.
- **Cache hygiene & rapid recovery:**
  - Unique records (`A`, `NSEC`, `SRV`, `TXT`) use `UNIQUE_TTL_SECS = 15` with the Cache-Flush bit (`0x8000`); shared `PTR` records use `SHARED_TTL_SECS = 45`.
  - On interface startup or re-announce, sends an exponential burst at `0 ms`, `120 ms`, `350 ms`, `900 ms`, then refreshes every `10 s`.
  - On teardown or IP change, emits `TTL = 0` goodbye packets so peer DNS caches purge stale SoftAP addresses immediately.

---

## 6. Storage Backends & Security Boundaries

All FTP paths are normalized into clean segment vectors by [`normalize_path`](../rust/src/storage/mod.rs), clamping `..` at `/` and rejecting empty names, `.`, `..`, `/`, `\`, and control characters.

| Mode | Implementation | Symlink & Boundary Handling | Caching & Performance |
| :--- | :--- | :--- | :--- |
| **Whole-Volume** | [`rust/src/storage/volume.rs`](../rust/src/storage/volume.rs) | Opens root & subdirectories step-by-step via `openat(..., O_RDONLY \| O_DIRECTORY \| O_NOFOLLOW \| O_CLOEXEC)` and `fstatat(..., AT_SYMLINK_NOFOLLOW)`. Blocks symlinks (`ELOOP`) and hides `Android/data` and `Android/obb`. | Zero JVM calls during directory traversal or `sendfile64`. |
| **SAF Document Tree** | [`rust/src/storage/saf.rs`](../rust/src/storage/saf.rs) | Queries `DocumentsContract` via JNI, filters invalid/duplicate display names, and honors provider `Document.COLUMN_FLAGS` (`SUPPORTS_WRITE`, `SUPPORTS_DELETE`, `DIR_SUPPORTS_CREATE`, `SUPPORTS_RENAME`). | Bounded in-memory cache (`3 s` TTL, max `8` directories, max `512` children/dir), invalidated on writes; detaches raw `ParcelFileDescriptor` handles into Rust `File`. |

---

## 7. Pure-Rust UI, Vendored Patches & Build Pipeline

- **UI Rendering (`rust/src/ui.rs`):** Built on `egui` `0.31.1`, `eframe` `0.31.1`, and `AccessKit` (`0.17.1`), embedding Roboto Regular/Medium/Bold TTFs directly into the binary.
- **Vendored Patches (`rust/vendor/`):**
  - `egui_glow-0.31.1`: Overrides `#ifdef GL_ES` fragment shader precision to `precision highp float` ([`fragment.glsl`](../rust/vendor/egui_glow-0.31.1/src/shader/fragment.glsl)) to prevent banding/precision artifacts on mobile GPUs.
  - `winit-0.30.13`: Allows the Android `NativeActivity` event loop to recreate cleanly across activity lifecycle transitions.
- **Binary & Build Configuration:**
  - [`rust/.cargo/config.toml`](../rust/.cargo/config.toml) passes `-Wl,-z,max-page-size=16384` for all Android targets (`aarch64`, `armv7`, `x86_64`) to ensure **16 KiB ELF page alignment**.
  - [`app/build.gradle.kts`](../app/build.gradle.kts) registers `CargoNdkTask` (`cargoNdkDebug` / `cargoNdkRelease`) directly on Android Gradle Plugin variants, including a Windows `llvm-dlltool.exe` → `dlltool.exe` shim when cross-compiling from Windows hosts.
  - Release profile optimizes aggressively for size (`opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`, plus R8 minification and resource shrinking).
  - Settings persist atomically in `filesDir/narzo_share.conf` via temp-file + `sync_all()` + rename (`SettingsStore`), avoiding JSON/serde dependencies.

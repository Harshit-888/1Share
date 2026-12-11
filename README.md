<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <img alt="1Share — Pure-Rust Android FTP Server & Instant LAN Sharing" src="docs/assets/banner-light.svg" width="100%">
</picture>

<br/>
<br/>

[![Android API 26+](https://img.shields.io/badge/Android-API%2026%2B%20%28Target%2036%29-3DDC84?style=for-the-badge&logo=android&logoColor=white)](app/build.gradle.kts)
[![Rust 2021](https://img.shields.io/badge/Rust-Edition%202021-E43717?style=for-the-badge&logo=rust&logoColor=white)](rust/Cargo.toml)
[![Pure-Rust UI](https://img.shields.io/badge/UI-egui%20%2B%20OpenGL%20ES-5144A9?style=for-the-badge)](rust/src/ui.rs)
[![ABIs](https://img.shields.io/badge/ABI-arm64%20%C2%B7%20armv7%20%C2%B7%20x86__64-1F2328?style=for-the-badge)](app/build.gradle.kts)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=for-the-badge)](LICENSE)

<p align="center">
  <strong>A high-performance Android FTP server built with a pure-Rust <code>egui</code> UI, kernel zero-copy transfers, and a custom RFC 6762 mDNS responder tuned for Windows File Explorer.</strong>
</p>

<p align="center">
  <a href="#why-1share">Why 1Share</a> &nbsp;·&nbsp;
  <a href="#key-highlights">Highlights</a> &nbsp;·&nbsp;
  <a href="#ui--workflow-preview">UI Preview</a> &nbsp;·&nbsp;
  <a href="#quick-start">Quick Start</a> &nbsp;·&nbsp;
  <a href="#architecture">Architecture</a> &nbsp;·&nbsp;
  <a href="#build--test">Build &amp; Test</a> &nbsp;·&nbsp;
  <a href="docs/ARCHITECTURE.md">Deep Dive</a>
</p>

</div>

---

## Why 1Share?

Moving files between an Android phone and a PC should be as fast as opening a folder—without USB cables, cloud round-trips, or bloated companion apps. Most mobile FTP apps stall on Windows 11 due to IPv6 mDNS timeouts, Nagle/Delayed-ACK latency, user-space copy loops, or dropped SoftAP interfaces when toggling a hotspot.

**1Share** solves these at the OS and wire level:

- **Zero-stall Windows 11 name resolution:** Publishes `narzo.local` with `NSEC` negative `AAAA` replies + inline `A` records so Windows connects immediately without waiting for IPv6 timeouts.
- **Zero-copy downloads:** Streams files directly from storage descriptors to TCP sockets in kernel space via `sendfile64(2)` / `sendfile(2)` (with automatic 64 KiB buffered fallback for virtual SAF pipes).
- **Sub-second network transitions:** Combines Android `ConnectivityManager` / `TetheringManager` hints with a Linux `NETLINK_ROUTE` watcher to rebind FTP and refresh mDNS bursts automatically on hotspot or Wi-Fi switches.
- **Minimal Android footprint:** Only four Kotlin files wrapping `NativeActivity` and a `connectedDevice` Foreground `Service`—with **zero third-party Java/Kotlin dependencies**.

---

## Key Highlights

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>Pure-Rust Material 3 UI</h3>
      Event-driven <code>egui</code> + <code>eframe</code> + OpenGL ES <code>glow</code> interface with adaptive Light &amp; Dark palettes, embedded Roboto typography, animated sheets, edge-to-edge safe-area insets, and <strong>AccessKit</strong> screen-reader semantics.
    </td>
    <td width="50%" valign="top">
      <h3>High-Throughput FTP Engine</h3>
      Single wildcard listener on port <code>2121</code> (up to 16 concurrent sessions), <code>TCP_NODELAY</code> control sockets to eliminate 40–200 ms WinINet bursts, dynamic per-connection <code>PASV</code>/<code>EPSV</code> IPs, and kernel <code>sendfile(2)</code> data transfers.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Instant mDNS &amp; Hotspot Recovery</h3>
      Per-interface UDP multicast responder (<code>224.0.0.251:5353</code>) sending <code>TTL=0</code> goodbye packets on teardown, short 15 s TTL Cache-Flush bursts on reconnect, and DNS-SD service discovery (<code>1Share._ftp._tcp.local.</code>).
    </td>
    <td width="50%" valign="top">
      <h3>Hardened Dual Storage Backends</h3>
      Choose between scoped <strong>SAF folders</strong> (raw detached <code>ParcelFileDescriptor</code>s + bounded 3 s metadata cache) or <strong>whole-drive roots</strong> traversed via <code>openat(O_NOFOLLOW)</code> / <code>fstatat(AT_SYMLINK_NOFOLLOW)</code> with <code>Android/data</code> and <code>Android/obb</code> shielded.
    </td>
  </tr>
</table>

---

## UI & Workflow Preview

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/ui-showcase-dark.svg">
  <img alt="1Share Light & Dark Material 3 Expressive UI Preview" src="docs/assets/ui-showcase-light.svg" width="100%">
</picture>
</div>

---

## Quick Start

1. **Select storage:** Tap the **Shared storage** card in 1Share to pick either a specific folder via Android's folder picker (SAF) or, after granting **All files access**, an entire internal/SD volume.
2. **Start sharing:** Tap **Start sharing**. Ensure both devices are on the same Wi-Fi network or connected to your phone's hotspot.
3. **Connect from your PC:** Paste **`ftp://narzo.local:2121/`** into the Windows File Explorer address bar (or any FTP client) and sign in with username **`narzo`** and the generated password shown in **Sharing settings**.

<details>
<summary><strong>Connection options, credentials, and fallback tips</strong></summary>

| Option | Behavior | Details |
| :--- | :--- | :--- |
| **Authenticated login** | Default | Username is `narzo`; 14-character CSPRNG password is persisted locally in `narzo_share.conf`. Quick sign-in URL: `ftp://narzo@narzo.local:2121/`. |
| **Anonymous login** | Opt-in toggle | Accepts `anonymous` / `ftp` without a password. Useful on private home LANs or dedicated hotspot links. |
| **Read-only mode** | Default | Blocks `STOR`, `APPE`, `MKD`, `DELE`, `RMD`, `RNFR`, and `RNTO` (`550` / `450`). |
| **Allow changes** | Opt-in toggle | Enables uploads, folder creation, renaming, and deletion when the selected SAF tree or volume is writable. |
| **Direct IP fallback** | Always available | If a network blocks multicast mDNS, tap **Copy IP** in the main card to copy `ftp://<device-ip>:2121/`. |

> [!WARNING]
> Standard FTP transmits credentials and file data unencrypted over the network. Only enable sharing—and especially **Anonymous login** or **Allow changes**—on trusted Wi-Fi networks or your personal mobile hotspot.

</details>

---

## Architecture

1Share cleanly separates platform integration (Kotlin/JNI) from UI rendering, state reconciliation, networking, and storage traversal (Rust).

```mermaid
flowchart LR
    PC["Windows File Explorer / FTP Client"]
    subgraph Android["Minimal Kotlin Shell (Zero Third-Party Deps)"]
        ACT["MainActivity<br/>(NativeActivity · Insets · Pickers)"]
        SVC["ShareService<br/>(Foreground connectedDevice · SAF · Hints)"]
        JNI["NativeBridge (JNI)"]
        ACT <--> JNI
        SVC <--> JNI
    end
    subgraph Rust["Pure-Rust Core (libnarzo_share.so)"]
        UI["egui + glow UI<br/>(Material 3 + AccessKit)"]
        ENG["ShareEngine<br/>(Tokio + Reconciler + Netlink)"]
        FTP["FTP Server :2121<br/>(TCP_NODELAY + sendfile64)"]
        MDNS["RFC 6762 mDNS :5353<br/>(narzo.local + NSEC)"]
        STOR["StorageBackend<br/>(Volume openat / SAF FD)"]
        UI <--> ENG
        ENG --> FTP
        ENG --> MDNS
        FTP --> STOR
    end
    JNI <--> ENG
    PC <-->|"FTP Control & Data (:2121)"| FTP
    PC <-->|"mDNS / DNS-SD (:5353 UDP)"| MDNS
```

| Component | Path | Responsibility |
| :--- | :--- | :--- |
| **Engine & JNI** | [`rust/src/lib.rs`](rust/src/lib.rs), [`rust/src/platform.rs`](rust/src/platform.rs) | `ShareEngine` lifecycle, Tokio runtime (`narzo-net`), adaptive reconciliation, JNI bindings |
| **Pure-Rust UI** | [`rust/src/ui.rs`](rust/src/ui.rs) | Material 3 Expressive cards, bottom sheets, snackbars, vector icons, AccessKit labels |
| **FTP Server** | [`rust/src/ftp/`](rust/src/ftp/mod.rs) | Control loop (`commands.rs`), listener/keepalive (`mod.rs`), zero-copy `sendfile` (`transfer.rs`) |
| **mDNS Responder** | [`rust/src/mdns.rs`](rust/src/mdns.rs) | Per-interface UDP socket, packet parser/encoder, `NSEC` `AAAA` suppression, burst announcements |
| **Network Monitor** | [`rust/src/net_monitor.rs`](rust/src/net_monitor.rs) | Linux `NETLINK_ROUTE` watcher and 4-tier hotspot/Wi-Fi endpoint selection |
| **Storage Backends** | [`rust/src/storage/`](rust/src/storage/mod.rs) | Path normalization, `openat`/`fstatat` whole-volume I/O (`volume.rs`), cached SAF bridge (`saf.rs`) |
| **State & Config** | [`rust/src/state.rs`](rust/src/state.rs) | Server state machine, CSPRNG password generator, atomic `narzo_share.conf` persistence |
| **Android Shell** | [`app/src/main/java/app/narzoshare/`](app/src/main/java/app/narzoshare/MainActivity.kt) | `MainActivity`, `ShareService`, `NativeBridge`, `StorageVolumes` |

For detailed threading, protocol, caching, and vendor patch notes, see **[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)**.

---

## Protocol & Security Reference

<details>
<summary><strong>Supported FTP commands &amp; mDNS records</strong></summary>

- **Authentication & session:** `USER` (`narzo`, `anonymous`, `ftp`), `PASS` (constant-time comparison, 3-strike `421` lockout with 500 ms backoff), `QUIT`, `NOOP`, `ABOR`
- **Discovery & negotiation:** `SYST` (`UNIX Type: L8`), `FEAT` (`UTF8`, `SIZE`, `MDTM`, `REST STREAM`, `MLST type*;size*;modify*;perm*;`, `TVFS`, `PASV`, `EPSV`), `OPTS`, `TYPE` (`I`, `A`, `L 8`), `MODE S`, `STRU F`
- **Navigation & metadata:** `PWD`/`XPWD`, `CWD`/`XCWD`, `CDUP`/`XCUP`, `SIZE`, `MDTM`, `MLST`, `LIST` (with flag stripping such as `-la` and Unix `ls -l` output), `NLST`, `MLSD`
- **Data transfer & file ops:** `PASV`, `EPSV`, `PORT` (peer-IP validated), `REST`, `RETR`, `STOR`, `APPE`, `MKD`/`XMKD`, `DELE`, `RMD`/`XRMD`, `RNFR`, `RNTO`
- **mDNS & DNS-SD records:**
  - `narzo.local.` → `A` (`15 s` TTL, Cache-Flush `0x8000`) + `NSEC` (`A`-only bitmap for `AAAA` queries, with `A` included in Additional section)
  - `1Share._ftp._tcp.local.` → `SRV` (port `2121`, target `narzo.local.`) & `TXT` (`path=/`)
  - `_ftp._tcp.local.` → `PTR` (`1Share._ftp._tcp.local.`, `45 s` TTL)
  - `_services._dns-sd._udp.local.` → `PTR` (`_ftp._tcp.local.`)

</details>

<details>
<summary><strong>Android manifest permissions &amp; rationale</strong></summary>

| Permission | Why it is needed |
| :--- | :--- |
| `INTERNET`, `ACCESS_NETWORK_STATE` | Bind FTP TCP control/data sockets and react to Wi-Fi / hotspot state callbacks. |
| `CHANGE_WIFI_MULTICAST_STATE` | Hold a `WifiManager.MulticastLock` while sharing so the device receives mDNS queries (`224.0.0.251`). |
| `WAKE_LOCK` | Hold a `PARTIAL_WAKE_LOCK` strictly during active file transfers (`TransferWakeGuard`). |
| `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_CONNECTED_DEVICE` | Keep sharing alive reliably in the background with a persistent notification and one-tap **Stop sharing** action. |
| `POST_NOTIFICATIONS` | Display the active sharing notification on Android 13+ (API 33+). |
| `MANAGE_EXTERNAL_STORAGE` | Optional—requested only if you choose **Share all of Internal storage / SD card** instead of a scoped SAF folder. |

</details>

---

## Build & Test

### Prerequisites

| Tool | Requirement | Notes |
| :--- | :--- | :--- |
| **JDK** | JDK 17+ | Compiled targeting Java 17; verified with JDK 25 |
| **Android SDK** | Platform `37`, Build Tools `37.0.0` | `minSdk 26`, `targetSdk 36` |
| **Android NDK** | NDK `28.x` (e.g., `28.2.13676358`) | Set `ANDROID_NDK_HOME` or `ndk.dir` in `local.properties` |
| **Rust** | Stable toolchain + `cargo-ndk` | Targets: `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android` |

Install the required Rust cross-compilation targets and `cargo-ndk`:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
```

### Build the Android APK

<details open>
<summary><strong>Linux / macOS (Bash)</strong></summary>

```sh
# Full multi-ABI debug build (arm64-v8a, armeabi-v7a, x86_64)
./gradlew :app:assembleDebug

# Fast single-ABI debug build for local device testing
./gradlew :app:assembleDebug -Pnarzo.abis=arm64-v8a

# Minified & stripped release build (configure your signing outside git)
./gradlew :app:assembleRelease
```

</details>

<details>
<summary><strong>Windows (PowerShell)</strong></summary>

```powershell
# Full multi-ABI debug build
.\gradlew.bat :app:assembleDebug

# Fast single-ABI debug build
.\gradlew.bat :app:assembleDebug "-Pnarzo.abis=arm64-v8a"
```

</details>

> [!NOTE]
> Output APKs are written to `app/build/outputs/apk/debug/app-debug.apk`. Both [`rust/.cargo/config.toml`](rust/.cargo/config.toml) (16 KiB ELF page alignment via `-Wl,-z,max-page-size=16384`) and the vendored crates under [`rust/vendor/`](rust/vendor/) are wired into the Gradle `cargoNdk*` tasks automatically.

### Run the Test Suite

Run the Rust unit & integration tests (covering settings persistence, path boundary sanitization, Unix listing & constant-time auth, endpoint selection priority, and mDNS wire packets):

```sh
cargo test --locked --manifest-path rust/Cargo.toml
```

To execute the same suite directly on an Android `x86_64` emulator:

```sh
cd rust
cargo ndk -t x86_64 --platform 26 test --locked --no-run
# Push the compiled test binary to /data/local/tmp and run with TMPDIR=/data/local/tmp
```

---

## Project Structure

```text
1Share/
├── app/
│   ├── build.gradle.kts                 # AGP 9.4.1 build + CargoNdkTask integration
│   ├── proguard-rules.pro               # JNI & NativeBridge R8 keep rules
│   └── src/main/
│       ├── AndroidManifest.xml          # NativeActivity & connectedDevice service
│       ├── java/app/narzoshare/         # Minimal 4-file Kotlin shell
│       └── res/                         # Adaptive icon vectors & Material theme
├── rust/
│   ├── .cargo/config.toml               # 16 KiB max-page-size linker flags
│   ├── Cargo.toml & Cargo.lock          # Pure-Rust core & release size profile
│   ├── assets/fonts/                    # Embedded Roboto TTFs + Apache 2.0 notice
│   ├── vendor/                          # Patched egui_glow (0.31.1) & winit (0.30.13)
│   └── src/                             # UI, FTP server, mDNS, Netlink, SAF/Volume I/O
├── docs/
│   ├── ARCHITECTURE.md                  # Deep technical architecture guide
│   └── assets/                          # Light/Dark SVG banners & UI showcase
├── .github/                             # CI workflow, issue/PR templates, Dependabot
├── CONTRIBUTING.md
├── SECURITY.md
├── CODE_OF_CONDUCT.md
├── CHANGELOG.md
├── LICENSE
└── NOTICE
```

---

## Contributing & Community

Contributions, bug reports, and performance benchmarks are welcome!

- Read **[`CONTRIBUTING.md`](CONTRIBUTING.md)** for setup, formatting (`rustfmt`, Kotlin official style), and PR guidelines.
- Review **[`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)** to help keep the community welcoming.
- Check **[`SECURITY.md`](SECURITY.md)** before reporting any security concern or vulnerability.
- See **[`CHANGELOG.md`](CHANGELOG.md)** for release notes.

## License & Acknowledgments

1Share is released under the **[MIT License](LICENSE)**.

Third-party fonts and vendored crate patches under [`rust/assets/fonts/`](rust/assets/fonts/) and [`rust/vendor/`](rust/vendor/) remain under their respective upstream licenses; see **[`NOTICE`](NOTICE)** for details.

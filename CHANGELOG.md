# Changelog

All notable changes to **1Share** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [2.0.6] - 2026-12-11

### Added
- Pure-Rust Material 3 Expressive UI powered by `egui`, `eframe`, OpenGL ES (`glow`), embedded Roboto typography, adaptive Light & Dark themes, edge-to-edge safe insets, and `AccessKit` accessibility semantics.
- High-throughput Tokio FTP server on port `2121` featuring `TCP_NODELAY`, `SO_KEEPALIVE`, dynamic `PASV`/`EPSV` address binding, Unix `ls -l` & `MLSD`/`MLST` listings, and kernel-space zero-copy `sendfile64(2)`/`sendfile(2)` downloads with 64 KiB SAF pipe fallback.
- Custom RFC 6762 UDP mDNS responder (`narzo.local.` and `1Share._ftp._tcp.local.`) with `NSEC` negative `AAAA` responses + inline `A` records to eliminate Windows 11 IPv6 resolution stalls, Cache-Flush bursts on reconnect, and `TTL=0` goodbye packets on teardown.
- Event-driven network reconciliation combining Android `ConnectivityManager`, hotspot broadcasts, API 36+ `TetheringManager`, and Linux `NETLINK_ROUTE` with 60 ms coalescing and adaptive fallback timing.
- Dual storage backends: scoped SAF `DocumentsContract` tree sharing (with 3 s bounded directory cache and detached `ParcelFileDescriptor` I/O) and hardened whole-volume sharing (`openat`/`fstatat` with `O_NOFOLLOW` and `Android/data` + `Android/obb` protection).
- Minimal 4-file Kotlin shell (`NativeActivity`, `connectedDevice` foreground `ShareService`, `NativeBridge`, `StorageVolumes`) with zero third-party Gradle dependencies and 16 KiB ELF page alignment (`-Wl,-z,max-page-size=16384`).
- Repository documentation, SVG brand & UI showcase assets, MIT license, security policy, contributor guidelines, issue/PR templates, Dependabot config, and GitHub Actions CI workflow.

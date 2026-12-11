# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `2.0.x` | Yes (current release series) |
| `< 2.0` | No |

---

## Security Model & Scope

1Share is engineered for **local area network (LAN) and personal mobile hotspot** file sharing with Windows File Explorer and standard FTP clients:

- **Unencrypted Transport (Intentional Scope):** Standard FTP (`RFC 959`) transmits credentials and file payloads in cleartext so native OS clients like Windows File Explorer work out of the box without installing custom software. **Only share on trusted Wi-Fi networks or your personal mobile hotspot.**
- **Safe Defaults:**
  - Sharing starts **off** until explicitly enabled by the user.
  - Shares default to **read-only** (`writable = false`) and **authenticated** (`anonymous = false`) with a randomly generated 14-character password (`getrandom`).
  - Failed login attempts incur a `500 ms` delay and disconnect after 3 failures (`421 Too many failed logins`), using constant-time byte comparison for passwords.
- **Filesystem & Path Isolation:**
  - All FTP paths are normalized and clamped at the share root (`normalize_path` rejects control characters, slashes in filenames, and traversal outside `/`).
  - **Whole-Volume Mode** uses `openat(..., O_NOFOLLOW)` and `fstatat(..., AT_SYMLINK_NOFOLLOW)` to prevent symlink escapes and explicitly blocks access to `Android/data` and `Android/obb`.
  - **Data Socket Validation:** Passive (`PASV`/`EPSV`) data connections and active `PORT` destinations are checked against the authenticated control peer's IP address.

---

## Reporting a Vulnerability

Please **do not open public GitHub issues** for security vulnerabilities—especially path traversal bypasses, authentication flaws, mDNS packet parsing panics, or privilege escalation bugs.

Instead, report vulnerabilities privately:

1. Open the repository's **Security** tab on GitHub and click **Report a vulnerability** (GitHub Private Vulnerability Reporting).
2. Include as much detail as possible:
   - Affected component (`rust/src/ftp/`, `rust/src/storage/`, `rust/src/mdns.rs`, `app/...`)
   - Android OS version, storage mode (SAF vs. Whole-Volume), and reproduction steps or proof-of-concept packet/command sequence
   - Impact assessment and suggested remediation (if known)

You can expect an acknowledgment within a few days, followed by coordinated diagnosis, a patch, and credit in the advisory/changelog if desired.

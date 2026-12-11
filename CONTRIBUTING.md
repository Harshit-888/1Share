# Contributing to 1Share

Thank you for your interest in contributing to **1Share**! Whether you are fixing an edge-case FTP command for a client, improving Android OEM hotspot detection, refining accessibility semantics, or sharpening documentation, your help is welcome.

---

## Development Setup

### 1. Prerequisites

- **JDK 17+** (Gradle builds target Java 17; verified up to JDK 25)
- **Android SDK** Platform `37`, Build Tools `37.0.0`, and **Android NDK** (e.g., `28.2.13676358`)
- **Rust toolchain** with Android targets and `cargo-ndk`:
  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  cargo install cargo-ndk
  ```

### 2. Configure Local Paths (Never Commit)

Set `ANDROID_HOME` and `ANDROID_NDK_HOME` in your shell, or configure `sdk.dir` / `ndk.dir` inside a git-ignored `local.properties` file at the repository root. Never commit keystores, `.apk`/`.aab` binaries, or `local.properties`.

### 3. Build & Run Checks

- **Rust unit & integration tests** (required before opening a PR):
  ```sh
  cargo test --locked --manifest-path rust/Cargo.toml
  ```
- **Rust formatting & linting:**
  ```sh
  cargo fmt --manifest-path rust/Cargo.toml --check
  cargo clippy --manifest-path rust/Cargo.toml --locked --all-targets
  ```
- **Fast single-ABI Android debug build:**
  ```sh
  ./gradlew :app:assembleDebug -Pnarzo.abis=arm64-v8a
  ```
  (On Windows PowerShell: `.\gradlew.bat :app:assembleDebug "-Pnarzo.abis=arm64-v8a"`)

---

## Engineering Principles & Style

1. **Keep the Android shell minimal:** Avoid adding third-party Java/Kotlin or AndroidX dependencies to [`app/build.gradle.kts`](app/build.gradle.kts). Platform hooks belong in `MainActivity`, `ShareService`, `StorageVolumes`, and `NativeBridge`.
2. **Respect formatting rules:** Follow [`.editorconfig`](.editorconfig), official Kotlin formatting (`kotlin.code.style=official`), and `rustfmt`.
3. **Preserve safety & protocol guarantees:**
   - Do not weaken `VolumeBackend` symlink protections (`O_NOFOLLOW`, `AT_SYMLINK_NOFOLLOW`) or `Android/data` + `Android/obb` shielding.
   - Keep `ShareEngine` wake locks scoped strictly to active transfers and multicast discovery.
   - Preserve `AccessKit` widget metadata for every interactive UI element in [`rust/src/ui.rs`](rust/src/ui.rs).
   - Maintain 16 KiB ELF alignment (`rust/.cargo/config.toml`).
4. **Update vendored crates sparingly:** Document any changes inside [`rust/vendor/`](rust/vendor/) in [`NOTICE`](NOTICE) and [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).
5. **Write targeted tests:** Add `#[test]` coverage for any new FTP command parsing, path normalization, mDNS packet encoding, or endpoint selection behavior.

---

## Pull Request Workflow

1. Fork the repository and create a descriptive branch from `main` (e.g., `fix/mdns-softap-reannounce` or `docs/windows-mount-tips`).
2. Keep pull requests focused—split unrelated refactors from bug fixes or features.
3. Use clear, concise commit messages (Conventional Commits such as `feat:`, `fix:`, `perf:`, `docs:`, `chore:` are encouraged).
4. Complete the checklist in [`.github/PULL_REQUEST_TEMPLATE.md`](.github/PULL_REQUEST_TEMPLATE.md), noting what you tested and on which Android version/device or emulator.

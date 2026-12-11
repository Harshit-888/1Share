## Summary

<!-- Briefly describe what this PR changes and why. -->

## Type of Change

- [ ] Bug fix (non-breaking change addressing an issue)
- [ ] New feature (non-breaking change adding capability)
- [ ] Performance / protocol optimization
- [ ] Documentation / repository maintenance
- [ ] Breaking change

## Testing & Verification

Describe the tests or device checks you ran:

- [ ] `cargo test --locked --manifest-path rust/Cargo.toml`
- [ ] `cargo clippy --manifest-path rust/Cargo.toml --locked --all-targets`
- [ ] `./gradlew :app:assembleDebug` (or `-Pnarzo.abis=arm64-v8a`)
- [ ] Tested on physical device / emulator (specify Android version & FTP client):

## Checklist

- [ ] My changes follow `.editorconfig` and existing code conventions.
- [ ] I did not commit `local.properties`, `.apk`/`.aab` artifacts, or signing material.
- [ ] Security boundaries (`O_NOFOLLOW`, `Android/data` & `Android/obb` shielding, path normalization) and `AccessKit` widget metadata remain intact.
- [ ] Documentation (`README.md`, `docs/ARCHITECTURE.md`, or `CHANGELOG.md`) was updated where applicable.

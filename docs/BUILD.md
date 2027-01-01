# Building TextMason

The app is Rust ([Tauri](https://tauri.app)) with a web-based UI. To install a finished build, see [INSTALL.md](INSTALL.md).

## What you need
- [Rust](https://rustup.rs) (stable) and Node.js 22.15 or newer (it packs the UI, and the extension tests run it)
- **Windows:** Visual Studio Build Tools with "Desktop development with C++"
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)
- **Linux:** `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev libssl-dev xdg-utils`

An installer can only be built on the system it is for.

## Build
```bash
npm ci
npm run build                                         # every installer type for this system
npm run build:web && npx tauri build --bundles nsis   # one type: nsis, msi, dmg, deb or rpm
```
The installers are in `target/release/bundle/`. On an Apple Silicon Mac, `npx tauri build --target x86_64-apple-darwin` builds the Intel version (`rustup target add x86_64-apple-darwin` first).

`npm run build:web` must run before any `cargo` command that builds the `textmason` crate, because the UI is embedded at compile time.

## Test
```bash
npm run verify     # UI unit tests, license check, all Rust tests
```
The UI acceptance tests drive the real app with keyboard and mouse input:
```bash
node scripts/build-web.mjs --no-protect               # test build of the UI; never ship it
cargo build --release -p textmason --features uat,tauri/custom-protocol
node test/uat/launch-tauri.mjs target/release/textmason
npm run build:web                                     # back to the release UI
```

## CI and releases
`.github/workflows/build.yml` runs on every push. For each system it runs the tests and the acceptance tests, builds the installers, checks that each is under 50 MB and contains no test driver, and commits them to `releases/<version>/`. A `v*` tag also publishes a GitHub Release.

To release a new version, change it in `Cargo.toml`, `package.json` and `src-tauri/tauri.conf.json`, and run `npm run notices` if dependencies changed.

## Signing
- **macOS:** add the repository secrets `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID`. Without them the app is signed ad hoc and macOS asks for confirmation the first time.
- **Windows:** not set up yet; the installers are unsigned.

## The native UI (preview)
`native/` is the UI rewritten in Rust with GPUI, without a web view. See [native/GPUI-NOTES.md](native/GPUI-NOTES.md).

Its installers are made by the small Rust program in `xtask/`. They are upgrades of the installers above: same identifiers, folders and file names. They are not published yet.
```bash
cargo xtask package                     # program and installers for this system, in target/<triple>/package/bundle
cargo xtask package --version 0.4.0     # the same, numbered to try an upgrade before the version is raised
cargo xtask check <program>             # no test code, no paths of the build machine, no missing runtime, under 50 MB
cargo xtask publish <folder>            # puts installers into releases/<version>/ and stages them
cargo test --manifest-path xtask/Cargo.toml
```
On Windows the packager downloads NSIS and WiX the first time. On Linux the packages need at least the C library of the system they were built on, so build releases on Ubuntu 22.04. The workflow for the change is [native/release-workflow.proposed.yml](native/release-workflow.proposed.yml).

# Building TextMason

TextMason is written in Rust and draws its window with [GPUI](https://crates.io/crates/gpui). To install a finished build, see [INSTALL.md](INSTALL.md).

## What you need
- [Rust](https://rustup.rs), the newest stable version
- **Windows:** Visual Studio Build Tools with "Desktop development with C++"
- **macOS:** Xcode (its Metal compiler is needed)
- **Linux:** `sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libvulkan1 mesa-vulkan-drivers libfontconfig-dev libfreetype-dev`
- Node.js 22.15 or newer, only for the extension tests

An installer can only be built on the system it is for.

## Run and test
```bash
cargo run -p textmason-native
cargo test --workspace --features textmason-native/test-support
node --test crates/tm-ext/host/test/*.test.mjs     # the extension host
```
The tests drive the whole app without a window: key presses, clicks, real files, Git and processes. [native/UAT-MAP.md](native/UAT-MAP.md) lists the acceptance steps. Steps that need a tool that is not installed print `SKIPPED`; with `TEXTMASON_REQUIRE_TOOLS=1` they fail instead. One test starts the real program in a window:
```bash
cargo build --release -p textmason-native
TEXTMASON_APP=target/release/textmason-native cargo test -p textmason-native --features test-support --test app_window
```

## Installers
`xtask/` is a small Rust program for everything around a release:
```bash
cargo xtask package             # program and installers for this system, in target/<triple>/package/bundle
cargo xtask check <program>     # no test code, no paths of the build machine, no missing runtime, under 50 MB
cargo xtask publish <folder>    # puts installers into releases/<version>/ and stages them
cargo xtask notices             # writes THIRD_PARTY_NOTICES.md; fails on a licence that is not allowed
cargo test --manifest-path xtask/Cargo.toml
```
On Windows the packager downloads NSIS and WiX the first time. On Linux the packages need at least the C library of the system they were built on, so releases are built on Ubuntu 22.04.

## CI and releases
`.github/workflows/build.yml` runs on every push. It runs all tests on Windows, macOS and Linux and, when they pass, builds the installers. Each installer is then tried on a machine of its system: upgrade over the previous version, start, remove. Those that pass are committed to `releases/<version>/`. A `v*` tag also publishes a GitHub Release.

To release a new version, change it in `Cargo.toml`, and run `cargo xtask notices` if dependencies changed.

## Signing
- **macOS:** add the repository secrets `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID`. Without them the app is signed ad hoc and macOS asks for confirmation the first time.
- **Windows:** not set up yet; the installers are unsigned.

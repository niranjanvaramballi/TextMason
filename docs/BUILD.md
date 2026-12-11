# Building TextMason installers

## Release gate (required before any package)

`npm run verify` runs, in order, and stops at the first failure:

1. Unit and integration tests (`test/*.test.mjs`, `test/integration/*.test.mjs`) with a 95% line, branch and function coverage gate. Writes `reports/junit.xml` and `reports/lcov.info`.
2. Regression smoke suite (`test/e2e/smoke.js`) in the running app.
3. UAT suite (`test/uat/uat.mjs`): real keyboard and mouse input, including acceptance tests AT-001 to AT-035.

The result is written to `reports/verify-summary.json`. Every `dist:*` script runs the gate first. electron-builder also runs `build/require-verified.cjs` before packing and refuses to build if the last gate did not pass or if anything in `src/` or `test/` changed after it started. The NSIS and MSI steps below repackage electron-builder output, so they are covered too. On Linux without a display the gate uses `xvfb-run`.

## Packaging and code signing

`npm run release` runs the release gate, then `scripts/package.mjs`, which protects the code, builds every target, signs all binaries, builds the installers, signs the installers, and verifies the signatures. `npm run package -- win` (or `linux`, `mac`) builds one target; it still needs a passing gate.

Signing is configured with environment variables. Without them, the build is unsigned (Windows) or ad-hoc signed (macOS) and prints a warning. Set `TEXTMASON_REQUIRE_SIGNING=1` for public releases so that missing credentials stop the build.

| Platform | What you need | Variables |
|---|---|---|
| Windows (Authenticode) | An OV or EV code-signing certificate exported as `.pfx` | `TEXTMASON_WIN_PFX`, `TEXTMASON_WIN_PFX_PASSWORD`, optional `TEXTMASON_TIMESTAMP_URL` |
| macOS (Developer ID) | Apple Developer Program membership; a "Developer ID Application" certificate exported as `.p12` | `TEXTMASON_MAC_P12`, `TEXTMASON_MAC_P12_PASSWORD` |
| macOS notarization | An App Store Connect API key, encoded with `rcodesign encode-app-store-connect-api-key` | `TEXTMASON_NOTARY_KEY` |

Windows signing uses `signtool` on Windows and `osslsigncode` on Linux or macOS. It signs `TextMason.exe` and every `.dll` and `.node` file in the app, then the `.exe` and `.msi` installers. EV certificates on hardware tokens and Azure Trusted Signing need a Windows machine with `signtool` and the token driver or Azure CLI; run `npm run package -- win` there. macOS signing and notarization use `rcodesign`, which works from any OS. It applies the hardened runtime and `build/entitlements.mac.plist`, notarizes, and staples the ticket.

Both paths were tested with throwaway self-signed certificates: the signatures are applied and verify. A real certificate is needed for SmartScreen and Gatekeeper to trust the app.

## Prerequisites
Node.js 22, npm, and the OS you are building for. electron-builder downloads the Electron binaries and packaging tools automatically.

## Windows (.exe, .msi, .zip)
On Windows 10/11:
```powershell
npm ci
npm run notices
npm run dist:win
```
Outputs in `dist/`: `TextMason-Setup-<ver>-x64.exe` and `-arm64.exe` (NSIS, per-user, lets the user choose the folder), `TextMason-<ver>-x64.msi` (per-machine, for Intune/SCCM/GPO), and `TextMason-<ver>-win-x64.zip` (portable).

**Code signing** (recommended, otherwise SmartScreen warns on first run): set `CSC_LINK` (path or base64 of a .pfx) and `CSC_KEY_PASSWORD` before building. Azure Trusted Signing is also supported by electron-builder (`win.azureSignOptions`).

### Building Windows installers on Linux (how the attached builds were made)
- `npx electron-builder --win zip --x64` produces `dist/win-unpacked` and the portable zip.
- **.exe**: `build/nsis/installer.nsi` compiles natively with the Linux `makensis` that electron-builder caches:
  ```bash
  N=~/.cache/electron-builder/nsis-3.0.4.1/*/
  NSISDIR=$N $N/linux/makensis -DVERSION=0.1.0 -DSRC=$PWD/dist/win-unpacked -DOUT=$PWD/dist/TextMason-Setup-0.1.0-x64.exe -DICON=$PWD/build/icon.ico -DLICENSEFILE=$PWD/LICENSE build/nsis/installer.nsi
  ```
- **.msi**: `build/msi/product.wxs` builds with `wixl` (msitools):
  ```bash
  find dist/win-unpacked -type f | wixl-heat --prefix dist/win-unpacked/ --component-group CG_App --var var.SourceDir --directory-ref INSTALLDIR --win64 > build/msi/files.wxs
  wixl --arch x64 -D Version=0.1.0 -D Win64=yes -D SourceDir=dist/win-unpacked -D IconFile=build/icon.ico -o dist/TextMason-0.1.0-x64.msi build/msi/product.wxs build/msi/files.wxs
  ```
  (Remove the `Name="."` directory levels that `wixl-heat` emits; see the commit history of this file.)

## macOS (.dmg, .zip)
On macOS 13+:
```bash
npm ci
npm run notices
npm run dist:mac
```
Outputs: `TextMason-<ver>-mac-x64.dmg`, `-arm64.dmg`, and `.zip` for both.

**Signing and notarization** (required for a double-click experience without Gatekeeper warnings): set `CSC_LINK`/`CSC_KEY_PASSWORD` (Developer ID Application certificate) and `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`, `APPLE_TEAM_ID`. electron-builder signs with the hardened runtime and notarizes.

### Running an unsigned macOS build
macOS blocks unsigned downloads. After unzipping:
```bash
xattr -cr "/Applications/TextMason.app"
codesign --force --deep --sign - "/Applications/TextMason.app"   # needed on Apple Silicon if the app will not open
```
Or right-click the app → **Open** → **Open**.

## Linux
`npm run dist:linux` → `TextMason-<ver>-linux-x86_64.AppImage` (`chmod +x` and run).

## CI
`.github/workflows/release.yml` runs unit tests, the license check and the headless end-to-end smoke test, then builds Windows (`windows-latest`), macOS (`macos-latest`) and Linux on native runners and uploads all installers as artifacts. Add the signing secrets above to the repository to get signed builds. Pushing a `v*` tag triggers it, or run it manually.

## Mobile (P2, see SPEC §12.2)
Electron does not run on iOS or Android. The planned TextMason Mobile wraps the same renderer in Capacitor and implements the `window.textmason` bridge (see `src/preload/preload.cjs` for the API surface) with native plugins. iOS builds need macOS, Xcode and an Apple Developer account; Android builds need Android Studio/SDK.

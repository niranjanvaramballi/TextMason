# TextMason manual test checklist (Windows, about 15 minutes)

Use this on your own Windows 10/11 PC before you share a release. CI already runs about 140 automated UI steps on Windows,
macOS and Linux machines; this checklist covers what they cannot: the real installer, your own files and repository, your
Git, your antivirus and your screen.

**Version tested:** ________  **Windows version:** ________  **Date:** ________

Tick each box when the result matches. If it does not, note the step number, what you saw, and attach a screenshot.

## Before you start (2 minutes)
- Download `TextMason_<version>_x64-setup.exe` from the release (or the `installers-x86_64-pc-windows-msvc` CI artifact).
- Have Git installed (`git --version` works in a terminal) and a real repository of yours checked out.
- For step 9: Python 3 installed, then in a terminal: `py -m pip install debugpy`.
- For step 10: Node.js 22.15 or newer installed (`node --version`).
- Make a test folder, for example `C:\tm-test`, and put these three files in it:
  - `utf8.txt` containing `héllo wörld ✓` saved as UTF-8 (Notepad: *Save as → Encoding: UTF-8*).
  - `ansi.txt` containing `café crème` saved as ANSI (Notepad: *Encoding: ANSI*).
  - `demo.py`:
    ```python
    def add(a, b):
        total = a + b
        return total

    x = 10
    y = add(x, 5)
    print("result", y)
    ```

## Checklist

| # | Do this | Expected result | ✓ |
|---|---|---|---|
| 1 | **Install.** Double-click the setup `.exe`. If "Windows protected your PC" appears, click **More info → Run anyway**. Finish the wizard. | No admin (UAC) prompt. The wizard finishes; TextMason appears in the Start menu. | ☐ |
| 2 | **First launch.** Start TextMason from the Start menu. | The window opens within about 2 seconds with the dark theme, the welcome screen and a status bar. No error box. Task Manager shows one TextMason process using well under 300 MB. | ☐ |
| 3 | **Open, edit, save.** **Ctrl+K Ctrl+O**, choose `C:\tm-test`. Open `utf8.txt` from the Explorer, type ` more` at the end, press **Ctrl+S**. Reopen the file in Notepad. | The tab shows a dot while unsaved and loses it after Ctrl+S. Notepad shows `héllo wörld ✓ more` with no garbled characters. | ☐ |
| 4 | **Session restore.** Type something into a new tab (**Ctrl+N**) without saving, close TextMason with the X, start it again. | TextMason closes without asking. After restart the folder, the tabs and the unsaved text are back. | ☐ |
| 5 | **Encodings.** Open `ansi.txt`. Look at the status bar. Click the encoding, choose **Save with Encoding → UTF-8**. | The text reads `café crème`; the status bar shows **WINDOWS-1252**. After saving as UTF-8 it shows **UTF-8**, and Notepad still shows `café crème`. | ☐ |
| 6 | **Find in Files.** Open your real repository folder (**Ctrl+K Ctrl+O**). Press **Ctrl+Shift+F**, search for a word you know is in several files, press Enter. Click one result. | Results stream into the Results panel, grouped by file, within a few seconds. Folders such as `node_modules` and anything in `.gitignore` are not searched. Clicking a result opens the file at that line. | ☐ |
| 7 | **Git with your repository.** Choose **Trust Folder** if asked. Open the Source Control view (activity bar). Change one line in a tracked file. Click the file in Source Control. Run **Git: Show Git Version** from the palette (**Ctrl+Shift+P**). | Your current branch is in the status bar. The changed file is listed; clicking it opens a side-by-side compare with HEAD. The version toast names your Git (for example `C:\Program Files\Git\cmd\git.exe`). Undo your change afterwards (**Ctrl+Z**, **Ctrl+S**) so the repository is clean again. | ☐ |
| 8 | **Terminal.** Press **Ctrl+`**. Type `git status` and Enter, then `echo hello` and Enter. Press **Ctrl+C** while `ping -t localhost` runs. | A PowerShell terminal opens in the folder. Commands print their output with colours; Ctrl+C stops `ping`. **Ctrl+`** again hides the panel and returns to the editor. | ☐ |
| 9 | **Debugger.** Open `C:\tm-test` again and `demo.py`. Click left of line 6 (a red dot appears). Press **F5** and pick **Python** if asked. When it stops, open **Run and Debug** in the activity bar. Press **F10**, then **F5**. | Execution stops on line 6 (highlighted). Variables show `x: 10`. F10 moves to line 7. F5 runs to the end and the Debug Console shows `result 15`. | ☐ |
| 10 | **Extensions (needs Node.js).** Palette → **Install from Folder…**, choose `docs\examples\extensions\word-count-plus` from the TextMason repository (or the folder of any TextMason extension). Accept the confirmation. Open any text file. Then palette → **Uninstall Extension…** and pick it. | The confirmation lists what the extension may do. After installing, the status bar shows `Words: N` and it changes as you type. After uninstalling, the item disappears and the Extensions view says no extensions are installed. | ☐ |
| 11 | **Uninstall.** Close TextMason. **Settings → Apps → Installed apps → TextMason → Uninstall**. | The uninstaller finishes without errors. TextMason is gone from the Start menu and `%LOCALAPPDATA%\TextMason` no longer exists. Your settings folder `%APPDATA%\com.textmason.app` stays (delete it by hand for a fully clean machine). | ☐ |

## Optional: portable version (3 minutes)

| # | Do this | Expected result | ✓ |
|---|---|---|---|
| P1 | Extract `TextMason_<version>_x64-portable.zip` to a USB stick or `C:\tm-portable`. Start `textmason.exe`, change the theme (**Ctrl+,**), close it. | It starts without installing anything. A `data` folder appears next to `textmason.exe`. | ☐ |
| P2 | Start it again. Then copy the whole folder to another place (or PC) and start it there. | The theme you chose is kept in both places. The installed version (if any) keeps its own, separate settings. | ☐ |

## Result
- [ ] All steps passed: the build is ready to share.
- [ ] Problems found (step numbers and notes): ______________________________________________

## Tried by hand

| Version | Date | System | Result |
|---|---|---|---|
| 0.4.0 | 2027-01-01 | Owner's PC | Works (general use; the steps above were not recorded one by one) |

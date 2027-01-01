# Installing TextMason 0.4.0

Pick your system: [Windows](#windows) · [macOS](#macos) · [Linux](#linux)

TextMason is not code-signed yet, so Windows and macOS warn you the first time you open it. Each section shows how to continue. Only do this for a file you downloaded from the links below.

## Which file do I need?

| Your computer | Download |
|---|---|
| Windows 10 or 11, 64-bit | [TextMason_0.4.0_x64-setup.exe](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.4.0/TextMason_0.4.0_x64-setup.exe) |
| Windows, company-managed install | [TextMason_0.4.0_x64_en-US.msi](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.4.0/TextMason_0.4.0_x64_en-US.msi) |
| Windows, no installation (USB stick) | [TextMason_0.4.0_x64-portable.zip](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.4.0/TextMason_0.4.0_x64-portable.zip) |
| Mac with an Apple chip (M1 or later) | [TextMason_0.4.0_aarch64.dmg](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.4.0/TextMason_0.4.0_aarch64.dmg) |
| Mac with an Intel processor | [TextMason_0.3.0_x64.dmg](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.3.0/TextMason_0.3.0_x64.dmg) (0.4.0 follows shortly) |
| Ubuntu 22.04+, Debian 12+, Linux Mint 21+ | [TextMason_0.4.0_amd64.deb](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.4.0/TextMason_0.4.0_amd64.deb) |
| Fedora, openSUSE Tumbleweed | [TextMason-0.4.0-1.x86_64.rpm](https://github.com/niranjanvaramballi/TextMason/raw/main/releases/0.4.0/TextMason-0.4.0-1.x86_64.rpm) |

There are no builds for Windows on ARM, Linux on ARM, FreeBSD or other Unix systems.

---

## Windows

Needs 64-bit Windows 10 or 11.

### Standard installer (recommended)

You don't need administrator rights. TextMason is installed for your user account only.

1. Download `TextMason_0.4.0_x64-setup.exe`. If the browser says the file isn't commonly downloaded, choose **Keep**.
2. Double-click the file.
3. If you see **Windows protected your PC**, click **More info**, then **Run anyway**.
4. Follow the installer and click **Finish**.
5. Open **TextMason** from the Start menu.

To install without any windows, for example from a script:

```
TextMason_0.4.0_x64-setup.exe /S
```

### MSI package (for all users, or managed PCs)

This needs administrator rights.

1. Download `TextMason_0.4.0_x64_en-US.msi`.
2. Double-click it and follow the steps, or open **Command Prompt** with **Run as administrator**, go to the download folder and run:

   ```
   msiexec /i TextMason_0.4.0_x64_en-US.msi /qn
   ```

Use either the `.exe` or the `.msi`, not both.

### Portable version

1. Download `TextMason_0.4.0_x64-portable.zip`.
2. Right-click it, choose **Extract All…**, and pick a folder you can write to, such as `Documents\TextMason` or a USB stick. Don't run it from inside the zip.
3. Double-click `textmason.exe` in that folder. If Windows warns you, click **More info**, then **Run anyway**.

Your settings are kept in a `data` folder next to `textmason.exe`. Leave the file named `portable` where it is; it is what keeps your settings there.

### Remove TextMason from Windows

- **Installer or MSI:** open **Settings → Apps → Installed apps** (**Apps & features** on Windows 10), find **TextMason**, and choose **Uninstall**.
- **MSI from the command line (as administrator):** `msiexec /x TextMason_0.4.0_x64_en-US.msi /qn`
- **Portable:** close TextMason and delete its folder. That also deletes its settings.

---

## macOS

The Apple Silicon version needs macOS 11 or later, and the Intel version macOS 10.15 or later. Automated tests run only on a current macOS.

1. Check which Mac you have: **Apple menu → About This Mac**. "Chip: Apple M…" means Apple Silicon; "Processor: Intel" means Intel.
2. Download `TextMason_0.4.0_aarch64.dmg` for Apple Silicon, or the Intel file from the table above.
3. Double-click the `.dmg` file. If the licence appears, click **Agree**.
4. Drag **TextMason** onto the **Applications** folder.
5. Eject the TextMason disk image in Finder.
6. Open **TextMason** from Applications. macOS blocks it the first time. Click **Done**, not **Move to Trash**.
7. Open **System Settings → Privacy & Security**, scroll down to the message about TextMason, and click **Open Anyway**. Confirm with your password or Touch ID.
8. Click **Open Anyway** once more if asked. TextMason opens normally from then on.

If there is no **Open Anyway** button, or macOS says the app is damaged, open **Terminal** and run this, then open TextMason again:

```
xattr -dr com.apple.quarantine /Applications/TextMason.app
```

That command removes the "downloaded from the internet" mark from TextMason only. It doesn't change your Mac's security settings.

### Remove TextMason from a Mac

Quit TextMason and drag it from **Applications** to the Trash.

---

## Linux

Needs a 64-bit Intel or AMD computer. TextMason draws with Vulkan, or OpenGL where there is no Vulkan; the commands below install what it needs. In a terminal, go to the folder you downloaded to first, for example `cd ~/Downloads`.

### Ubuntu, Debian, Linux Mint

```bash
sudo apt update
sudo apt install ./TextMason_0.4.0_amd64.deb
```

Keep the `./` in front of the file name; it tells apt to use the downloaded file.

### Fedora

```bash
sudo dnf install ./TextMason-0.4.0-1.x86_64.rpm
```

### openSUSE Tumbleweed

The package is not signed, so zypper needs to be told to accept it:

```bash
sudo zypper install --allow-unsigned-rpm ./TextMason-0.4.0-1.x86_64.rpm
```

### Start it

Open **TextMason** from your applications menu, or run `textmason` in a terminal. You can also open a file directly: `textmason notes.txt`.

### Remove TextMason from Linux

```bash
sudo apt remove text-mason       # Ubuntu, Debian, Linux Mint
sudo dnf remove text-mason       # Fedora
sudo zypper remove text-mason    # openSUSE
```

---

## Check that it works

1. Open TextMason and choose **Help → About**. It should say version 0.4.0.
2. Create a file, type something, save it, close it and open it again.

## Optional extras

TextMason works without these. Install them only for the features you want, then restart TextMason.

| For | Install |
|---|---|
| Git features | [Git](https://git-scm.com) |
| Extensions | [Node.js](https://nodejs.org) 22.15 or newer |
| AI assistant | Nothing to install. Run **AI: Set API Key** and enter your key from the Claude Console. On Linux, saving the key needs a password service such as GNOME Keyring. |
| Code completion and debugging | The language server or debugger for your language, such as `pyright`, `gopls` or `rust-analyzer` |

## Updating

TextMason doesn't update itself. Close it, download the new version and install it the same way; your settings are kept. For the portable version, copy the new files over the old ones and keep the `data` folder.

Coming from 0.2.0 or 0.3.0, your settings, unsaved files and extensions are kept. Close the old version before you install. Coming from 0.1.0, your settings and unsaved files are copied the first time the new version starts. For 0.1.0 only, install your extensions again. The portable version doesn't copy them.

## Where your settings are kept

Uninstalling can leave these behind so a later install finds them again. Delete the folder to start fresh. **It also holds unsaved files and backups**, so check for anything you need first.

| System | Folder |
|---|---|
| Windows | `%APPDATA%\com.textmason.app` |
| Windows, portable | the `data` folder next to `textmason.exe` |
| macOS | `~/Library/Application Support/com.textmason.app` |
| Linux | `~/.local/share/com.textmason.app` |

A saved AI key or remote password is in your system's password store, not in that folder.

## If something goes wrong

| What you see | What to do |
|---|---|
| Windows: no **Run anyway** button | Click **More info** first. If it still doesn't appear, your organization or Windows 11's Smart App Control is blocking unsigned apps; ask your administrator. |
| "TextMason could not start" and a message about graphics | Install the current driver for your graphics card, then restart the computer. |
| Mac: "damaged and can't be opened" | Run the `xattr` command in the [macOS section](#macos). |
| Mac: "not supported on this Mac" | You have the other Mac's file. Check step 1 of the macOS section. |
| Linux: `GLIBC_… not found`, or the package can't be installed | Your Linux version is too old. See the table at the top. |
| Linux: a message that no Vulkan or OpenGL driver was found | Install your graphics card's driver. `mesa-vulkan-drivers` also works without a graphics card. |
| "Git was not found" | Install Git, then restart TextMason. If it's already installed, run **Git: Locate Git Executable…**. |

If none of this helps, [open an issue](https://github.com/niranjanvaramballi/TextMason/issues) with your system version and the exact message.

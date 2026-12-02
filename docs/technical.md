# Cyberdog

A dual-pane file transfer client for Linux (and anywhere else Rust and rclone run), in the spirit of Cyberduck and
Total Commander. The GUI is built on [App Skeleton](https://github.com/ChenezDigital/skeleton); every
remote — SFTP, FTP, WebDAV, S3, B2, Google Drive, OneDrive, Dropbox, Azure, Swift, SMB and the rest of rclone's ~70
back ends — goes through a private `rclone rcd` running in the background.

## Install

**Linux and macOS** (x86_64 and aarch64 / Apple silicon):

```bash
curl -fsSL https://raw.githubusercontent.com/ChenezDigital/cyberdog/main/install.sh | sh
```

The script downloads the latest release for your platform, verifies its SHA-256 checksum, installs `cyberdog` to
`~/.local/bin` and, on Linux, adds it to the application menu.

**Windows** (x64 and ARM64; Windows PowerShell 5.1 or PowerShell 7+):

```powershell
irm https://raw.githubusercontent.com/ChenezDigital/cyberdog/main/install.ps1 | iex
```

It verifies the checksum, installs `cyberdog.exe` to `%LOCALAPPDATA%\Programs\Cyberdog`, adds a Start Menu shortcut and
adds that folder to your user `PATH`.

Both scripts take `CYBERDOG_VERSION` (a release tag) and `CYBERDOG_INSTALL_DIR`; see the top of each script for the
rest. Running a script again updates Cyberdog; Cyberdog also offers new releases itself when it starts
(Preferences › General › Updates).

**Manual download:** `cyberdog-<target>.tar.gz` (`.zip` on Windows) from
[Releases](https://github.com/ChenezDigital/cyberdog/releases) (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
`x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`).

## Requirements

- [rclone](https://rclone.org/install/). Cyberdog looks for it in `CYBERDOG_RCLONE=/path/to/rclone`, then beside its
  own executable (so a release can ship `rclone.exe` next to `cyberdog.exe`; include rclone's MIT `COPYING` in the
  third-party notices), then on `PATH`, then where winget, Scoop and Chocolatey put it on Windows. Without it the
  local disk still works.
- Connections live in your normal rclone config, so remotes made with `rclone config` show up, and ones made in
  Cyberdog work from the command line. `CYBERDOG_RCLONE_CONFIG=/path/rclone.conf` uses another config file.

```sh
cargo run --release -p cyberdog
```

## Using it

Two panes; the active one is where commands act, the other is the target. The active pane shows its selection in full
colour, the other pane keeps its selection faded. Each pane has tabs: **Local** first
(its drive picker lists every disk: `C:`, `D:`, … on Windows; `/`, Home and mounted volumes elsewhere), then one tab
per open connection. **+ Connection** after the tabs opens a saved connection in a new tab, or a new one. Double-click
folders (or Enter), type a path into the path field; a path on another connection (`gdrive:docs`) opens in its tab.

Drag files to move them: onto a folder (or `..`) to move them into it, or anywhere else over the other pane (a file, the
empty space, the scroll bar, the path bar) to move them into the folder it shows. Hold Ctrl (Option on macOS) to copy
instead. Files dropped from the desktop or a file manager are copied. Held near the top or bottom of a list, a drag
scrolls it, slowly at first and then faster.
Drag local files out of the window to drop them on the desktop or in another file manager, which moves them (copies
them with Ctrl held); this works on X11, which includes Linux desktops running Cyberdog under XWayland.

Right-click a file or folder for Open, Preview (F3; a code editor for text: local files can be edited and saved there, with find and replace, the line endings and the encoding with or without a BOM), Copy or Move to
the other pane, Rename, Delete, Copy Path, Show in File Manager and Properties (Alt+Enter); right-click empty space for
New Folder, Refresh, Select All, Show Hidden Files and the folder's properties. Each transfer is listed with its route,
progress and times, and buttons to open the copy, show its folder, stop it or take it off the list.

Archives open like folders: ZIP, TAR (also .tar.gz/.tgz, .tar.bz2, .tar.xz, .tar.zst) and 7z can be browsed and
changed (copy or move files in and out, rename, delete, New Folder), RAR browsed and extracted. Right-click an archive
for Extract Here or Extract to Folder; right-click selected items for Add to Archive, or empty space for New Archive,
each with a choice of ZIP, 7z, TAR, TAR.GZ, TAR.BZ2, TAR.XZ or TAR.ZST. An archive on a connection is downloaded to open it and uploaded again after a
change. Encrypted archives are not supported.

Every file operation also runs from a terminal without a window: `cyberdog ls|cp|mv|rm|mkdir|cat|extract|remotes`
(`src/cli.rs`). See [cli.md](cli.md).

View › Show Preview (Ctrl+Shift+P) opens a panel beside the transfers that previews the file under the cursor: for now
images (PNG, JPEG, GIF, WebP, BMP, ICO, SVG), with their size, format and colour depth. An image on a connection is downloaded to a temporary file to show it, up to 20 MB. It loads once the
cursor rests on a file, so running through a folder with the arrow keys stays quick.

| Key | Action |
|---|---|
| Ctrl+K | New connection (any rclone back end, with its settings) |
| Ctrl+W | Close the active pane's tab (the Local tab stays) |
| F6 / Shift+F6 | Copy / move the selection to the other pane |
| F2, F7, Shift+F4, F8 (or Delete) | Rename, new folder, new file, delete |
| Ctrl+A | Select all |
| F5 or Ctrl+R | Refresh |
| Up / Down | Move in the list; after opening a folder nothing is selected, Down picks the first entry, Up picks `..` |
| Backspace, Alt+Up, Alt+Home | Parent folder (Backspace, Alt+Up), home or connection root (Alt+Home) |
| Left / Right | Switch to the left / right pane |
| Ctrl+Shift+Tab | Switch the active pane |
| Ctrl+U, Ctrl+= | Swap panes, show the same folder in the other pane |
| Transfer › Synchronize Folders… | Make the other pane's folder the same as the active pane's: a dry run lists what is copied, replaced and deleted first |
| Ctrl+Shift+H | Show hidden files |
| Ctrl+T | Show/hide the transfer queue |

### New connection

The dialog opens on **Simple**: just what a quick connection needs, prefilled where there is a sensible default
(SFTP port 22 and your user name, FTP 21, SMB 445, Backblaze B2's server `api.backblazeb2.com`, S3 provider AWS), and
the resulting URL (`sftp://me@host:22`, `https://api.backblazeb2.com`). **Advanced** has every other rclone option.
Leave Name empty to name the connection after its server.

With **Save password in the system keyring** (on by default), passwords and keys are stored in the Secret Service
keyring (GNOME Keyring, KWallet), the macOS Keychain or the Windows Credential Manager, under the service `cyberdog`,
and loaded at start-up; otherwise Cyberdog asks for them once per session. File › Change Password… replaces them.
rclone.conf holds no password for these connections, so the `rclone` command line needs it given separately (for example `rclone ls 'name,pass=…:'` with an obscured password).

Without rclone, Cyberdog asks once (OK / Cancel) and installs it: through winget on Windows, and when there is no
winget or it fails, by downloading the current release from downloads.rclone.org, checking it against the release's
SHA256SUMS (the PGP signature on that file is not checked) and keeping it in the app's data folder. Whatever asked for
rclone (New Connection, say) then carries on.

**Edit › Preferences…** (Ctrl+,) has categories on the left with a search above them:

- **Appearance**: Match System, Light or Dark.
- **rclone**: whether it runs, its version and who installed it; Update, Uninstall and Restart for a copy from winget
  or from Cyberdog's download; the program and the config file to use (empty: found automatically), each with Open;
  and the download folder.

Files show the system's icon for their type (Windows and macOS; on Linux, coloured icons by kind), folders an amber
folder.

Transfers run in rclone as async jobs and show live progress, speed and ETA, with Stop. OAuth services (Drive,
OneDrive, Dropbox, …) need a browser sign-in: run `rclone config` once for those.

## Layout

| Path | What it is |
|---|---|
| `crates/cyberdog-rclone` | Starts and stops `rclone rcd` (localhost only, random port and password) and a typed client for its RC API: remotes, providers, list, mkdir, delete, async copy/move jobs, stats, and passwords given per call (connection strings) instead of from the config, and getting rclone when it is missing (`install`: winget, or the release zip checked against its SHA256SUMS). No GUI; reusable. |
| `apps/cyberdog/src/main.rs` | The app: commands, menus, message handling, layout, saved state. |
| `apps/cyberdog/src/pane.rs` | One side's tabs, and one file pane (drive picker, path, sortable table). |
| `apps/cyberdog/src/drives.rs` | The local disks the Local tab's drive picker offers. |
| `apps/cyberdog/src/icons.rs` | File-type icons: the system's, looked up in the background, and coloured fallbacks. |
| `apps/cyberdog/src/prefs.rs` | The Preferences dialog: categories, search, Appearance and rclone. |
| `apps/cyberdog/src/worker.rs` | Background work: listings, file operations, transfer polling. |
| `apps/cyberdog/src/transfers.rs`, `dialogs.rs`, `model.rs` | Transfer queue, dialogs (incl. New Connection and the password prompt), entry model and sorting. |
| `apps/cyberdog/src/secrets.rs` | Connection passwords in the system keyring, and which settings count as secrets. |
| `skeleton/` | The app skeleton this is built on, as a git submodule, with the GUI toolkit, egui and winit in its `libs/` (no other git dependencies). |

```sh
cargo test                      # includes a round trip through a real rclone daemon
cargo run -p cyberdog -- --run cyberdog.connect --screenshot /tmp/cd.png
```

Window state (folders, active pane, hidden files) is saved in `~/.config/cyberdog/state.toml`.

Cyberduck (GPL) was looked at for UX ideas only; no code is taken from it, nor from rclone-ui.

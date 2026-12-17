<p align="center">
  <img src="assets/icon/png/cyberdog-256.png" alt="Cyberdog logo: a cybernetic dog's head with glowing cyan eyes" width="128" height="128">
</p>

# Cyberdog — dual-pane file transfer client

[![CI](https://github.com/ChenezDigital/cyberdog/actions/workflows/ci.yml/badge.svg)](https://github.com/ChenezDigital/cyberdog/actions/workflows/ci.yml)
[![Security](https://github.com/ChenezDigital/cyberdog/actions/workflows/security.yml/badge.svg)](https://github.com/ChenezDigital/cyberdog/actions/workflows/security.yml)
[![CodeQL](https://github.com/ChenezDigital/cyberdog/actions/workflows/codeql.yml/badge.svg)](https://github.com/ChenezDigital/cyberdog/actions/workflows/codeql.yml)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/ChenezDigital/cyberdog/badge)](https://scorecard.dev/viewer/?uri=github.com/ChenezDigital/cyberdog)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Cyberdog copies files between your computer and remote storage in two side-by-side panes, in the spirit of
Cyberduck and Total Commander. It reaches every service [rclone](https://rclone.org) supports: SFTP, FTP, WebDAV,
SMB, S3, Backblaze B2, Google Drive, OneDrive, Dropbox, Azure and about 60 more.

![Cyberdog with a local project folder on the left, its backup on a NAS connection on the right, two finished copies in the transfer queue and the selected image in the preview](docs/screenshots/main.png)

- Two panes, each with tabs: your local disks first, then one tab per open connection.
- **F6** copies and **Shift+F6** moves the selection to the other pane. Transfers run in the background with live
  progress, speed and time remaining.
- Connections are ordinary rclone remotes, so ones made with `rclone config` show up here, and ones made here work
  from the command line.
- Passwords are stored in your system keyring (GNOME Keyring, KWallet, macOS Keychain, Windows Credential Manager).
- Runs on Linux, macOS and Windows, in English and 21 other languages.

## Screenshots

| | |
|---|---|
| ![Dark mode](docs/screenshots/main-dark.png) | ![Inside a ZIP archive](docs/screenshots/archive.png) |
| **Light and dark.** Follows the system, or pick one under View. | **Archives open like folders.** Browse and change ZIP, TAR and 7z files, and read RAR files, on your disk or on a connection. |
| ![Synchronize Folders](docs/screenshots/sync.png) | ![The built-in editor](docs/screenshots/editor.png) |
| **Synchronize Folders.** A dry run lists every copy, replacement and deletion before anything changes. | **Preview and edit.** F3 opens text files in the editor, with line endings and encoding kept. Images and SVGs preview beside the transfer queue. |
| ![Preferences](docs/screenshots/preferences.png) | |
| **Preferences.** Language, date format, tray, theme, graphics interface and the rclone in use. | |

## Install

**Linux and macOS** (x86_64 and aarch64 / Apple silicon):

```bash
curl -fsSL https://raw.githubusercontent.com/ChenezDigital/cyberdog/main/install.sh | sh
```

The script downloads the latest release for your platform, verifies its SHA-256 checksum, installs `cyberdog` to
`~/.local/bin` and, on Linux, adds it to the application menu.

**Linux, as a Flatpak:** download `cyberdog-x86_64.flatpak` (`cyberdog-aarch64.flatpak` for ARM) from
[Releases](https://github.com/ChenezDigital/cyberdog/releases) and install it:

```bash
flatpak install --user cyberdog-x86_64.flatpak
```

It comes with its own rclone and uses the same `~/.config/rclone/rclone.conf` as the rclone on your system, so your
connections are there either way. To update it, see [Updating](#updating).

**Windows** (x64 and ARM64; Windows PowerShell 5.1 or PowerShell 7+):

```powershell
irm https://raw.githubusercontent.com/ChenezDigital/cyberdog/main/install.ps1 | iex
```

It verifies the checksum, installs `cyberdog.exe` to `%LOCALAPPDATA%\Programs\Cyberdog`, adds a Start Menu shortcut
and adds that folder to your user `PATH`.

Or download the installer, `cyberdog-x86_64-pc-windows-msvc-setup.exe` (`aarch64-…` for ARM64), from
[Releases](https://github.com/ChenezDigital/cyberdog/releases). It installs the same way, for your user account only
and without administrator rights. Cyberdog is then listed in Settings › Apps, where you can uninstall it.

Both scripts take these environment variables:

| Variable | Effect |
|---|---|
| `CYBERDOG_VERSION` | Release tag to install, such as `v0.1.0` (default: the latest) |
| `CYBERDOG_INSTALL_DIR` | Where to put the program |
| `CYBERDOG_NO_DESKTOP_ENTRY=1` | Linux: skip the application-menu entry |
| `CYBERDOG_NO_SHORTCUT=1` | Windows: skip the Start Menu shortcut |
| `CYBERDOG_NO_MODIFY_PATH=1` | Windows: leave the user `PATH` alone |

For example, `curl -fsSL …/install.sh | CYBERDOG_VERSION=v0.1.0 sh`.

**Manual download:** get `cyberdog-<target>.tar.gz` (`.zip` on Windows) from
[Releases](https://github.com/ChenezDigital/cyberdog/releases) (`x86_64-unknown-linux-gnu`,
`aarch64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`,
`aarch64-pc-windows-msvc`) and put `cyberdog` on your `PATH`.

**From source** (Rust 1.95+):

```bash
git clone --recursive https://github.com/ChenezDigital/cyberdog
cd cyberdog
cargo build --release -p cyberdog    # the program is target/release/cyberdog
```

Every dependency outside crates.io comes with the [App Skeleton](https://github.com/ChenezDigital/skeleton) submodule (`skeleton/`), the GUI
toolkit Cyberdog is built on. In a clone made without `--recursive`, run `git submodule update --init` first.

### Updating

Cyberdog checks GitHub for a new release when it starts and tells you when there is one (turn this off in
Preferences › General › Updates). How it updates depends on how you installed it:

- **Install script, Windows installer or manual download:** click **Download and Install** in the update prompt.
  Cyberdog downloads the release, checks its SHA-256 checksum, puts it in place of the running copy and restarts when
  you are ready. Running the install script again does the same.
- **Flatpak:** a Flatpak can't replace its own files, so the update prompt shows the command to run instead; **Copy
  Command** puts it on the clipboard to paste into a terminal. It downloads the newer bundle and installs it over the
  old one, keeping your settings:

  ```bash
  curl -fLo /tmp/cyberdog-x86_64.flatpak https://github.com/ChenezDigital/cyberdog/releases/latest/download/cyberdog-x86_64.flatpak
  flatpak install --user --reinstall -y /tmp/cyberdog-x86_64.flatpak
  ```

  (`aarch64` in place of `x86_64` on ARM; `--system` in place of `--user` if you installed it for all users.)
- **Cargo (`cargo install`) or Homebrew:** the prompt shows the command to copy, the same one you installed with:
  `cargo install --locked --force --git https://github.com/ChenezDigital/cyberdog cyberdog` or
  `brew upgrade cyberdog`.
- **A distribution's package:** update it with your package manager.
- **Built from source:** `git pull --recurse-submodules` and build again.

### rclone

Cyberdog needs [rclone](https://rclone.org/install/) for everything except the local disk. If it can't find
rclone, it offers to install it: through winget on Windows, otherwise by downloading the current release from
rclone.org and checking its SHA-256 checksum. To use a particular copy, set `CYBERDOG_RCLONE=/path/to/rclone` or
choose it in Preferences › rclone.

## Quick start

1. Start Cyberdog. Both panes open on your local disk.
2. Press **Ctrl+K** to add a connection. Pick a service, fill in the server and your login, and press Connect. The
   connection opens in a new tab.
3. Click a pane (or press **Left** / **Right**) to make it active. The active pane shows its selection in full
   colour; the other pane is where copies go.
4. Select files and press **F6** to copy them across. **Ctrl+T** shows the transfer queue.

| Key | Action |
|---|---|
| Ctrl+K | New connection |
| F6 / Shift+F6 | Copy / move the selection to the other pane |
| F5 (or Ctrl+R) | Refresh |
| F2, F7, Shift+F4, F8 (or Delete) | Rename, new folder, new file, delete |
| Enter, Backspace | Open a folder, go to the parent folder |
| Ctrl+W | Close the active pane's tab |
| Ctrl+U | Swap the panes |
| Transfer › Synchronize Folders… | Make the other pane's folder the same as the active one's, after a dry run |
| Ctrl+Shift+H | Show hidden files |
| Ctrl+, | Preferences |

Services that sign in through a browser (Google Drive, OneDrive, Dropbox, …) need `rclone config` run once for them;
the connection then appears in Cyberdog.

## Command line

The same file operations run from a terminal, on this computer, on rclone connections and inside archives:

```sh
cyberdog ls -l box:photos               # list a folder on a connection
cyberdog cp report.pdf box:docs/        # copy into a folder
cyberdog mv box:old.txt ./new.txt       # move and rename
cyberdog rm box:tmp                     # delete a folder with everything in it
cyberdog mkdir box:2024/june
cyberdog cp notes.txt backup.zip/2024/  # into an archive
cyberdog cat backup.zip/2024/notes.txt  # out of an archive
cyberdog extract photos.tar.gz          # into photos/ beside it
cyberdog sync -n ~/Photos b2:bkt/photos # what a sync would change (dry run)
cyberdog sync ~/Photos b2:bkt/photos    # make the bucket folder the same; deletes extras
cyberdog remotes                        # the rclone connections
cyberdog remote add nas sftp host=nas.local user=me pass=-   # add one; password from stdin
cyberdog remote show nas                # its settings, passwords masked
cyberdog df box:                        # space used and free
```

`cyberdog remote list|types|options|add|set|show|test|rm` manages the connections themselves. `remote:path` is a place on a connection; a path through an archive file (`a.zip/docs`) is inside it. rclone starts
only when a connection is named. See [Command line](docs/cli.md) for every option, the rules for where copies go, and
exit codes.

## Documentation

| Document | Contents |
|---|---|
| [Technical overview](docs/technical.md) | All keys, the New Connection dialog, passwords and the keyring, Preferences, where settings are kept, the source layout, building and testing |
| [Command line](docs/cli.md) | `cyberdog ls`, `cp`, `mv`, `sync`, `rm`, `mkdir`, `cat`, `extract`, `df`, `link` and `remote …` to manage connections: places, rules and exit codes |
| [Changelog](CHANGELOG.md) | What changed in each release |
| [Security](SECURITY.md) | How to report a vulnerability |

## License

Cyberdog is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Service names and logos are trademarks of their respective owners. They are used only to identify the services
Cyberdog connects to; Cyberdog is not affiliated with or endorsed by them. Third-party work Cyberdog includes is listed
in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

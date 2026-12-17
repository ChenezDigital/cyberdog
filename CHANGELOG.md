# Changelog

Every release has a section here; the release workflow refuses a tag without one and uses it as the release notes.

## [Unreleased]

### Changed

- A copy that another tool updates (the Flatpak, `cargo install`, Homebrew) shows the command that updates it in the
  update prompt, with Copy Command to put it on the clipboard; for the Flatpak it downloads the release's bundle and
  installs it over the old one. The README's Updating section says how each kind of install updates.

## [0.1.1]

### Fixed

- Menus, tooltips and the shade behind dialogs are placed on the monitor where it really is: on a monitor that does
  not start at a multiple of its own width (an ultrawide beside a laptop panel), they were cut off and moved to a
  line in the middle of the screen, changing as the window moved.

### Security

- serde_json 1.0.157 (RUSTSEC-2026-0649, -0650 and -0659); serde 1.0.230 replaces the yanked 1.0.229.

## [0.1.0]

First version.

### Added

- The text preview (F3) is a code editor: only the rows on screen are laid out, so large files
  edit quickly; undo and redo, find and replace (Ctrl+F, Ctrl+H), Go to Line (Ctrl+G), word suggestions, comments,
  indenting, Format Document, wrapping, line numbers and a right-click menu. The status line picks the line
  endings (LF, CRLF, CR) and the encoding, UTF-8 and UTF-16 with or without a byte-order mark, and Save (Ctrl+S)
  writes the file in them. Files up to 32 MB open whole.
- New Archive (right-click empty space) and Add to Archive (right-click selected items), in any format Cyberdog
  writes: ZIP, 7z, TAR, TAR.GZ, TAR.BZ2, TAR.XZ, TAR.ZST; also on connections.
- New File… (Shift+F4, Edit menu and the right-click menu), also inside archives and on connections.
- Rename, New Folder and New File check names for every system: errors (`/`, `.`, `..`, too long, taken) stop the
  dialog, characters and names Windows refuses (`< > : " \ | ? *`, CON, a trailing dot) are warned about.
- Sync: Transfer › Synchronize Folders… makes the other pane's folder the same as the active one's, after a dry run
  that lists every file to copy, replace and delete; `cyberdog sync [--dry-run] SOURCE DEST` on the command line.
- Command line: `cyberdog ls`, `cp`, `mv`, `rm`, `mkdir`, `cat`, `extract` and `remotes` run without a window, on
  this computer, on rclone connections and inside archives; `cyberdog remote add|set|show|test|rm|types|options`
  manages connections, `df` and `link` show a connection's space and a public link, and copies show their
  progress on a terminal
  ([docs/cli.md](docs/cli.md)).
- Archives open like folders: ZIP, TAR (.tar.gz, .tar.bz2, .tar.xz, .tar.zst) and 7z to browse and change, RAR to
  browse and extract, also on connections; Extract Here and Extract to Folder in an archive's menu; a setting in
  Preferences › General to open them in their app instead.
- The edges between the panes and the transfers, and between the transfers and the preview, drag to resize; the
  sizes are kept.

- Updates: Cyberdog checks GitHub for a newer release when it starts and offers to download it, skip that version
  or ask later (Preferences › General › Updates).
- Install scripts: `install.sh` (Linux, macOS; adds an application-menu entry on Linux) and `install.ps1`
  (Windows; adds a Start Menu shortcut), both checking the release's SHA-256 checksum.
- The interface in 21 languages besides English, chosen in Preferences › General › Language. The settings rclone
  offers for each service (New Connection's Simple and Advanced pages) are translated too; hovering a setting's help
  shows its rclone name and English help, and settings a newer rclone adds show in English
  (`tools/rclone_catalogs.py` lists and adds them).
- Search: the box at the end of the path bar (Edit › Search, Ctrl+F) finds items by part of their name, or by a
  pattern such as `*.jpg`, in the folder and every folder below it, on this computer and on connections (there in
  one recursive rclone listing). Finds show as they come, with the folder each one is in; clearing the box or
  Backspace goes back to the folder.
- Preferences › General › Date and time: the region's format (the default), a few common ones, or a pattern of your
  own.

### Changed

- The path bar works like Explorer's: each folder of the path is a button, the arrow after it lists the folders in
  it, and a click on the icon or the empty room (or Ctrl+L) turns it into a text field with the path selected. The
  arrow by the icon offers Home, Desktop, Documents, Downloads, Pictures, Music, Videos and the drives; the arrow at
  the end the places recently visited on that connection (or on this computer), kept between runs, beside Refresh.
- On a connection the path bar shows the path inside it (`/photos/2024`), not `name:`; a path typed without a
  connection's name stays on the connection. Buckets have a bucket icon.
- About shows the app's icon, its version, authors, license and a link to the website, in rows like the other
  panels.

- The preview lists its facts as labelled rows; an image's details are remembered by the file's signature and shown
  at once when it is seen again, while a fresh load replaces them; placeholders hold the rows while loading.
- Synchronize Folders lists the changes as a commit does, with each file's icon, type and size, and keeps its size
  while comparing.
- The transfer queue clears finished transfers with a small trash button in its header; the toolbar no longer has a
  Transfers button (View › Show Transfers, Ctrl+T).
- Preferences keeps one size; a long category scrolls inside it.
- A path that cannot be opened (a typo in the path bar, a folder gone) goes back to the folder before it, with the
  reason in the status bar, instead of leaving an empty pane.

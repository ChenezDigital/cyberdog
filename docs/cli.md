# Command line

Cyberdog's file operations also run from a terminal, without a window: `cyberdog <command> …`. They use the same code
as the panes, so they reach the same places: folders on this computer, rclone connections, and the inside of
archives.

```sh
cyberdog ls -l box:photos                 # list a folder on a connection
cyberdog cp report.pdf box:docs/          # upload into a folder
cyberdog mv box:old/ .                    # move a folder from a connection to here
cyberdog cp notes.txt backup.zip/2024/    # put a file into an archive
cyberdog cat backup.zip/2024/notes.txt    # read a file inside an archive
cyberdog extract box:release.tar.gz       # extract on the connection, beside the archive
cyberdog remote add nas sftp host=nas.local user=me pass=-   # add a connection; the password from stdin
```

`cyberdog` with no arguments, or with only options that start with `--` (such as `--screenshot`), starts the app as
before. Any other first word is a command; an unknown one prints a short error and points at `cyberdog help`.

## Commands

| Command | What it does |
|---|---|
| `ls [-l] [-a] [PLACE]` | Lists a folder: the current one when no place is given. Folders come first and end with `/`. `-l` adds the kind (`file` or `folder`), the size and the time changed; `-a` shows hidden files (names starting with a dot) too. An archive lists as a folder: `ls photos.zip`. |
| `cp [-q] SOURCE... DEST` | Copies files and folders, a folder with everything in it. |
| `mv [-q] SOURCE... DEST` | Moves files and folders: copies them, then deletes the source. On one disk a move is a rename. |
| `sync [-n] [-q] SOURCE DEST` | Makes the folder `DEST` the same as `SOURCE`: copies what is new or changed and **deletes** what `SOURCE` does not have. `-n` (`--dry-run`) lists the changes and changes nothing. See [Sync](#sync). |
| `rm PLACE...` | Deletes files and folders, a folder with everything in it. There is no confirmation and no trash. |
| `mkdir PLACE...` | Makes folders. On this computer the missing parent folders are made too. |
| `cat FILE` | Writes a file's contents to standard output. A file on a connection or in an archive is copied to a temporary file first. |
| `extract [-q] ARCHIVE [DEST]` | Extracts everything in the archive into `DEST`. Without `DEST`, into a new folder beside the archive named after it: `photos.tar.gz` → `photos/`. |
| `df REMOTE:` | Shows the space in total, used and free on a connection, where its service reports it. |
| `link PLACE` | Prints a public link to a file or folder on a connection, where its service makes them. |
| `remotes` | Lists the rclone connections; the same as `remote list`. |
| `remote …` | Adds, changes, shows, tests and removes connections: see [Connections](#connections). |
| `help` | Shows the usage. `--help` and `-h` do the same. |

### Where things go: `cp` and `mv`

- With **several sources**, `DEST` is a folder and each source goes into it under its own name.
- With **one source**, it goes into `DEST` when `DEST` is an existing folder or ends with `/`; otherwise it is copied
  or moved to the name `DEST`.

```sh
cyberdog cp a.txt b.txt box:inbox      # both into box:inbox
cyberdog cp a.txt copy.txt             # a copy named copy.txt
cyberdog cp a.txt box:new/             # into box:new, made if needed
```

Copying a place onto itself is refused.

## Sync

`cyberdog sync SOURCE DEST` makes the folder `DEST` an exact copy of the folder `SOURCE`, with rclone's sync:

- files only in `SOURCE` are copied,
- files in both that differ are copied over,
- files only in `DEST` are **deleted**.

`SOURCE` is never changed. `DEST` is made if it does not exist. Either may be on this computer or on a connection,
but not inside an archive; the two must not be the same folder or one inside the other.

**Look first with `--dry-run`** (`-n`). It compares the folders, prints each change and a summary, and changes
nothing:

```console
$ cyberdog sync --dry-run ~/Photos b2:my-bucket/photos
+ 2024/beach.jpg
* albums.json
- old/blurry.jpg
1 to copy, 1 to replace, 1 to delete, 2318 unchanged
```

`+` is copied, `*` replaced, `-` deleted; `!` marks a file that could not be compared. The dry run compares sizes
and checksums where both sides have one (sizes alone otherwise), so in rare cases the sync itself may copy a file
the dry run called unchanged, such as one with the same size but a different time and no checksum to tell.

Without `-n` the sync runs at once, with no question asked, showing its progress on a terminal (`-q` hides it).

In the app, **Transfer › Synchronize Folders…** does the same for the folders shown in the two panes, from the active
pane to the other. It opens with the dry run's list and summary; **Synchronize** goes ahead (shown red when files
would be deleted), **Swap Direction** compares the other way round, and the sync runs in the transfer queue.

## Places

| Written as | Means |
|---|---|
| `/home/me/file.txt`, `docs`, `../x` | A path on this computer; relative paths start at the current folder. On Windows, `C:\Users\me` and `C:/Users/me` both work. |
| `remote:path/to/file` | A path on the rclone connection `remote`. `remote:` alone is its top folder. |
| `photos.zip/2024/a.jpg` | A path **through** an archive: `2024/a.jpg` inside `photos.zip`. Works on connections too: `box:backup.7z/docs`. |
| `photos.zip/` | The archive's contents (its top folder), because of the trailing slash. |
| `photos.zip` | The archive **file** itself, to copy, move or delete like any file. Only `ls` opens it as a folder. |

Archives that Cyberdog reads and writes: ZIP, TAR, `.tar.gz`/`.tgz`, `.tar.bz2`, `.tar.xz`, `.tar.zst` and 7z. RAR is
read only: `ls`, `cat`, `cp` out of it and `extract` work, while writing into it fails with a message. Encrypted
archives are not supported.

A change to an archive writes a new archive beside the old one and then puts it in its place, so a failure leaves the
old one whole. An archive on a connection is downloaded, changed and uploaded again. Entries whose paths climb out of
the archive (`../`) are skipped when extracting.

## Connections

`cyberdog remote` manages the rclone connections, the same ones the app's New Connection dialog and connection menu
work on, stored in the same rclone config file.

| Command | What it does |
|---|---|
| `remote list` | The connections, one per line: the name with its colon, a tab, and the type. |
| `remote types [WORD]` | The kinds of connection rclone offers (`sftp`, `s3`, `drive`, …) with a description; with `WORD`, only those whose type or description contains it. |
| `remote options TYPE [-a]` | The settings a kind of connection takes, each marked `required`, `secret` or `advanced` where it is, with its default and the first line of its help. Advanced settings show with `-a`. |
| `remote add NAME TYPE [KEY=VALUE]...` | Adds a connection. `TYPE` is a type from `remote types`, or its description. |
| `remote set NAME KEY=VALUE...` | Changes settings of a connection; the others stay. |
| `remote show NAME` | The connection's settings in rclone's config format, passwords, keys and tokens shown as `********`. |
| `remote test NAME` | Opens the connection's top folder and says how many items it holds, or why it failed. |
| `remote rm NAME...` | Removes connections. Passwords the app saved for them in the system keyring are deleted too. |

`NAME` may be written with or without its colon (`nas` or `nas:`).

**Passwords.** A value of `-` (`pass=-`) is read as one line from standard input, so it does not end up in the
shell's history or the process list:

```sh
cyberdog remote add nas sftp host=nas.local user=me pass=-        # type the password, then Enter
printf '%s\n' "$NAS_PASS" | cyberdog remote set nas pass=-        # or pipe it in
```

Passwords are given to rclone in clear and stored obscured in its config file, as `rclone config` does. Unlike the
app's dialog, the command line does not keep them out of the file in the system keyring.

**Services that sign in through a browser** (Google Drive, OneDrive, Dropbox, …) cannot be finished from here; run
`rclone config` once for them, as for the app.

## rclone

rclone starts only when a command names a connection (or for `remote`, `remotes`, `df` and `link`); commands on this computer and in local
archives never need it. Cyberdog starts the rclone that the app would use, with the settings from Preferences
(program and config file, or the `CYBERDOG_RCLONE_CONFIG` environment variable), and gives it the connection
passwords saved in the system keyring. A password that the app keeps for one session only is not available to the
command line, so such a connection fails to open there.

## Progress

`cp`, `mv`, `extract` and `sync` show their progress on standard error, one line drawn again in place:

```text
⠼ backup.iso  1.2 GB / 4.0 GB  30%  48 MB/s  1:00 left
```

With several sources the line starts with `[2/5]`. A copy whose size is not known yet (rclone still counting a
folder) shows the bytes so far, the speed and the time taken; one through an archive shows the time taken. When a
copy has taken more than a moment, its line is replaced by a summary such as `✓ backup.iso  4.0 GB in 1:23`; quick
ones leave nothing behind.

The progress line appears only when standard error is a terminal, so scripts, pipes and redirected output never see
it. `-q` turns it off on a terminal too. The width follows `COLUMNS`, 80 characters when it is not set.

## Output and exit status

Listings and file contents go to standard output; errors go to standard error, prefixed with `cyberdog:`. Apart
from the progress line on a terminal, commands print nothing else, so their output can be piped.

| Exit status | Meaning |
|---|---|
| 0 | Success. |
| 1 | An operation failed: a place that does not exist, a permission error, a connection error. Commands with several places stop at the first failure. |
| 2 | A usage mistake: an unknown command or option, or missing arguments. |

## Limits

- Through an archive the progress has no byte counts, only the time taken: the archive is read or written in one
  step.
- Options are `-l`/`-a` for `ls`, `-n`/`--dry-run` for `sync`, and `-q` for `cp`, `mv`, `extract` and `sync`; `-p` for `mkdir` and `-r`/`-f` for `rm` are accepted and change nothing,
  since `mkdir` always makes parents and `rm` always deletes folders whole. Paths that start with `-` are read as
  options.
- On Windows, the release build is a windowed program and its output does not show in a console; redirect it, as in
  `cyberdog ls C:\ | more` or `cyberdog ls C:\ > list.txt`.

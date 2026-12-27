# Rivet

A file manager for Linux in Rust (egui).

```
rivet-fm                 # opens the home folder
rivet-fm ~/Downloads     # opens that folder
rivet-fm --drives        # the drives; rivet-fm --mount sdb1, rivet-fm --unmount sdb1
rivet-fm --type a.php    # its type and the programs for it, the default first
./install.sh             # builds it, installs ~/.local/bin/rivet-fm and the menu entry
```

## Requirements

Build it on the machine that runs it: a program built on a newer Linux may not start on an older one.

| To build | |
|---|---|
| Rust with Cargo | 1.90 or newer (made with 1.97) |
| C compiler | `gcc` or `clang`, for linking |
| Internet | the first time; Cargo gets the Rust libraries, exact versions in `Cargo.lock` |

| To run | |
|---|---|
| Linux with X11 | an X server or XWayland; OpenGL through EGL or GLX (Mesa or the NVIDIA driver) |
| X libraries | libX11, libX11-xcb, libxcb, libXcursor, libXi, libxkbcommon, libxkbcommon-x11, xkeyboard-config |
| shared-mime-info | the types of files (`/usr/share/mime`) |
| util-linux | `lsblk`, `findmnt`, `mount`, `umount`: the drives |

| Optional | |
|---|---|
| `bsdtar` (libarchive), or `tar` and `unzip` | unpacking archives |
| udisks2, or `sudo` without a password with fstab or a `usb-automount@.service` | mounting and removing drives |
| `fc-match` (fontconfig) and a Nerd Font | signs of fancy prompts in the terminal |
| `st`, `xterm` or `$TERMINAL` | programs that run in a terminal |

`test/try.sh` needs Docker and a sandbox image of its own, which is not part of this project.

## Use

| Keys | |
|---|---|
| Arrows, Home, End, Page Up, Page Down | move; with Shift: select |
| Enter, double click | open |
| Alt+Left, Alt+Right, Alt+Up, Backspace, Alt+Home | back, forward, up, up, home |
| Ctrl+N, Ctrl+Shift+N | new file, new folder |
| F2, Del, Alt+Enter | rename, move to the trash, properties; several entries get one name with a number: `Holiday 01.jpg` |
| Ctrl+C, Ctrl+X, Ctrl+V | copy, cut, paste (never overwrites: `a (2).txt`) |
| Ctrl+Shift+D | duplicate: a copy beside it |
| Ctrl+Z | undo the last move, rename, delete or change of permissions, then the one before it, until the program closes |
| Ctrl+A, Ctrl+Shift+A | select all, invert |
| Ctrl+L, Alt+D, a click in the address bar | type an address: `/etc`, `~/Pictures`, `../Docs`, or paste a path or `file://` link; Tab fills in, the arrows choose. The address of a file shows it in its folder |
| Ctrl+D | put the open folder in the bookmarks |
| Ctrl+F, Ctrl+Shift+F | search in the open folder and everything inside it: names; words inside text files, PDF, Word, Excel, PowerPoint and OpenDocument (`"feed water" pump`: quotes keep words together). Not read: scanned pages without text, documents with a password |
| Ctrl+T, Ctrl+W | new tab, close tab |
| Ctrl+Tab, Ctrl+Shift+Tab (or Ctrl+Page Down, Page Up) | next tab, previous tab |
| Middle click | on a folder: open it in a tab; on a tab: close it |
| F3, Tab | split view, go to the other pane (F3 again closes the one not in use) |
| Drag from beside the names | selects with a box; with Shift: adds, with Ctrl: changes |
| Drag | onto a folder, a tab, the other pane, a place or a step of the address: asks to move or copy; Shift moves, Ctrl copies. Also into another window of Rivet, a browser's upload area or any other program that takes files, and from there |
| F7 | folder tree in the left column, off at first: a click goes to a folder, the arrow or a double click opens it up |
| F4 | terminal under the list, in the open folder; F4 again hides it, what runs in it goes on |
| Ctrl+Shift+C, Ctrl+Shift+V, Shift+Page Up | in the terminal: copy, paste, scroll back |
| F11 | details of what is selected, under the list or beside the icons |
| F12 | previews of pictures (png, jpg, gif, webp, bmp, ico, tiff, svg) |
| Ctrl+1, Ctrl+2 | icons, details |
| Ctrl+H, F5, Ctrl+Q | hidden files, refresh, quit |

A file opens in the default program for its type (`~/.config/mimeapps.list`), else in an installed program whose menu entry says that it opens the type (`MimeType=`). Open With > Other Program sets another default. Archives are unpacked with `bsdtar`, or `tar` and `unzip`. Compress packs the selected files and folders into a `.zip` or a `.tar.gz` in the open folder, without another program; links stay links, permissions and dates are kept.

View > Columns, or a right click on the head of the list, chooses the columns: size, type, modified, created, owner, permissions; a click on one sorts by it. A narrow pane leaves out those that do not fit. View > Group By puts headings between the entries: type, date, size or first letter, in both views. They and the folder tree are kept in `~/.config/rivet-fm/view.json`.

Copying and moving go on in the background, with the progress and a Cancel button above the bottom line. An entry that is stopped halfway is taken away again; a moved one leaves its old place only when all of it has arrived.

Create Link, in the menu of an entry, makes a symbolic link beside it; dragging offers Link Here (Ctrl+Shift). The link holds the whole path, so it can be moved anywhere. Links have a small arrow on their icon, a red one when they lead nowhere.

Trash, in the left column, shows what was deleted, from where and when, on every drive. Restore puts it back, under a new name when the old one is taken; Delete For Good and Empty Trash ask first.

Properties of several entries, or of a folder with everything inside, change only the permission bits that are touched, for files and folders apart. `~/.ssh` is left out unless it is chosen by itself.

Bookmarks, in the left column, are changed with a right click and sorted by dragging. A folder that is renamed or moved here takes its bookmark along. They are kept in `~/.config/rivet-fm/bookmarks.json`.

The terminal runs your own shell (`$SHELL`), on the engine of [Alacritty](https://alacritty.org), which is built in. Opened again, it goes to the open folder, unless a program runs in it; a right click has Go to Open Folder too. Closing the window asks first while a program runs.

Drives, in the left column, shows the mounted drives with how full they are, and the ones that can be mounted with a click. Safely Remove unmounts everything on a USB drive or card, never by force. It uses udisks, or the `usb-automount` service with `sudo`. Drives that belong to the computer cannot be removed there.

## Source

`src/main.rs` state, keys, window · `menu.rs` menus and address bar · `address.rs` typing an address · `tree.rs` folder tree · `terminal.rs` terminal · `groups.rs` columns, sorting, groups · `list.rs` details view and selecting · `icons.rs` icon view · `details.rs` details panel · `previews.rs` small pictures of image files · `search.rs`, `contents.rs`, `documents.rs` search · `tabs.rs` tabs · `split.rs` split view · `sweep.rs` selecting with a box · `drag.rs`, `drag_out.rs` dragging · `trash_view.rs` the trash · `undo.rs` undo · `jobs.rs` copying in the background · `bookmarks.rs` bookmarks · `drives.rs` drives · `watch.rs` sees changes in the shown folders · `programs.rs` types of files and their programs · `parts/` one file for each thing it can do.

## Test

`test/try.sh` builds it and uses it on practice files in a sealed container (image `bonsai-sandbox`); the picture is `test/out/last.png`. `cargo vendor test/vendor` first gathers the libraries for it.

```
test/try.sh 'click a.txt' 'key F2' 'type c' 'key Return' 'run ls /tmp/demo' read
```

## License

GPL-3.0-or-later, see `LICENSE`. Copyright 2026 Clay Grace.

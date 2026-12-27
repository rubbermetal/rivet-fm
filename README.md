# Files

A file manager for Linux in Rust (egui).

```
files                 # opens the home folder
files ~/Downloads     # opens that folder
./install.sh          # builds it, installs ~/.local/bin/files and the menu entry
```

| Keys | |
|---|---|
| Arrows, Home, End, Page Up, Page Down | move; with Shift: select |
| Enter, double click | open |
| Alt+Left, Alt+Right, Alt+Up, Backspace, Alt+Home | back, forward, up, up, home |
| Ctrl+N, Ctrl+Shift+N | new file, new folder |
| F2, Del, Alt+Enter | rename, move to the trash, properties |
| Ctrl+C, Ctrl+X, Ctrl+V | copy, cut, paste (never overwrites: `a (2).txt`) |
| Ctrl+A, Ctrl+Shift+A | select all, invert |
| Ctrl+F | search in the open folder and everything inside it |
| Ctrl+1, Ctrl+2 | icons, details |
| Ctrl+H, F5, Ctrl+Q | hidden files, refresh, quit |

## Source

`src/main.rs` state, keys, window · `menu.rs` menus and address bar · `list.rs` details view and selecting · `icons.rs` icon view · `search.rs` search · `parts/` one file for each thing it can do.

## Test

`test/try.sh` builds it and uses it on practice files in a sealed container (image `bonsai-sandbox`); the picture is `test/out/last.png`.

```
test/try.sh 'click a.txt' 'key F2' 'type c' 'key Return' 'run ls /tmp/demo' read
```

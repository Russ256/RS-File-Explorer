# RS File Explorer

A small, fast file explorer for Windows. It looks and works like the File Explorer you already know,
without the extra weight.

**No tracking. No telemetry. No ads. No bloat.**

![A folder of photos with thumbnails, three tabs at the top, the folder tree on the left and the details pane on the right](assets/screenshot.png)

## Download

1. Get `rs-file-explorer.exe` from the [latest release](https://github.com/Russ256/RS-File-Explorer/releases/latest).
2. Run it. There is nothing to install.

It needs 64-bit Windows. The program isn't signed, so Windows may warn you the first time: click
**More info**, then **Run anyway**.

## Why use it?

- **It's private.** The app has no code for going online, so it can't report what you do or which
  files you have. There is no account to sign in to. It only looks for other computers, on your own
  network, when you open Network.
- **It's small.** The whole app is one file of less than 1 MB, written in Rust and designed to use
  little memory.
- **It's familiar.** The layout, menus and keyboard shortcuts follow File Explorer, so there is
  little to learn.
- **It works with your other programs.** Shell extensions, the commands that other programs add to
  the right-click menu, work here too.
- **It's open source.** Anyone can read the code and check all of this.

## What it can do

- **Get around:** a Home page, Quick access, favourites, recent files, a folder tree and an address
  bar you can click or type in.
- **Use tabs:** keep several folders open in one window, drag files from one tab to another, and
  drag tabs into another order, out to a window of their own or into another window.
- **Work with files:** copy, move, rename, delete, share, drag and drop, and make shortcuts and ZIP
  files, with undo and redo.
- **Search:** Windows' own search, with filters for date, kind and size. It can look inside files
  and ZIP files too.
- **See things your way:** eight views, thumbnails, sorting, grouping, column filters and a choice
  of columns, remembered for each folder. A details pane shows more about what you select.
- **Use your network:** Network has the computers and devices near you and the folders they share,
  and helps you turn on network discovery if it is off.
- **Use OneDrive and Linux:** your OneDrive folders show their sync status, and your Linux (WSL)
  files are in the tree.

## Good to know

- **Some things are shared with File Explorer.** Quick access, favourites and recent files are
  Windows' own lists, so a change here shows there too. The same goes for some settings, such as
  showing hidden files, and for the view, columns and sorting of each folder. To keep the settings
  and views separate, open **⋯ > Options > View** and untick **Share these settings with File
  Explorer**. The lists and the search settings are always shared.
- **Can't find a program's command?** Pick **Show more options** at the bottom of the right-click
  menu, or hold Shift while right-clicking.
- **Some things can't be undone.** Files in Linux or on another computer have no Recycle Bin, so
  deleting them is permanent. So is replacing a file with another of the same name. Windows asks
  first.

## Handy shortcuts

| Keys | What they do |
| --- | --- |
| Ctrl+L | Type or paste a path |
| Ctrl+F | Search |
| Alt+Left, Alt+Right | Go back or forward |
| Alt+Up | Go up a folder |
| Ctrl+T, Ctrl+W | Open or close a tab |
| Ctrl+Tab, Ctrl+1 to 9 | Go to another tab |
| Ctrl+Shift+N | Make a new folder |
| F2 | Rename |
| Shift+F10 | Open the right-click menu |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl+Shift+C | Copy the path |
| Alt+Enter | Show properties |
| Alt+Shift+P | Show or hide the details pane |
| Ctrl+Shift+1 to 8 | Change the view |
| F5 | Refresh |

## Help and contributing

Found a problem or have an idea? [Open an issue](https://github.com/Russ256/RS-File-Explorer/issues).

To build the app yourself, or to see how pull requests, reviews and releases are set up, read
[CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Copyright (C) 2026 Russell

RS File Explorer is free software under the [GNU General Public License, version 3](LICENSE). You may
use, change and share it, also for money, but whoever gets a copy or a changed version from you must
be able to get its source code under the same licence. It comes with no warranty.

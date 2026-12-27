# RS File Explorer

A small, fast file explorer for Windows, written in Rust.

![The Home page, with the Quick access folders, recent files and the tree of drives](assets/screenshot.png)

## Download

Get `rs-file-explorer.exe` from the [latest release](https://github.com/Russ256/RS-File-Explorer/releases/latest)
and run it. It is one small file for 64-bit Windows, with nothing to install. The program isn't
signed, so Windows may warn about it the first time: click More info and then Run anyway.

## What it looks like

The window is split in two:

- **Left:** Home, OneDrive if you use it, and your Quick access links, as in Explorer, and under them This PC, with the drives on the computer inside it, as a tree. If you have the Windows Subsystem for Linux (WSL), Linux is under that, as in Explorer, with your distributions inside it. All of it scrolls as one, as in Explorer. Expand a drive or folder to see its subfolders. The row under the mouse is highlighted, as in Explorer.
- **Right:** the contents of the selected folder, with name, date modified, type and size,
  or whichever columns you pick.

Beside the address bar is a search box, which searches the folder being shown and everything in it.

Under the address bar, a toolbar like Explorer's starts with New, which drops down Windows' own
menu of things to make in the folder being shown: a folder, a shortcut or a file. Next are
buttons for Cut, Copy, Paste, Rename and Delete. They act on what is selected on the right
(Paste, on the folder being shown), and are greyed when there is nothing for them to do. After a separator, Sort drops down a menu of
the columns to sort by, and whether to go up or down, and Group by, which puts the contents in
groups by any of the columns. View, beside it, drops down Explorer's
views: extra large, large, medium and small icons, list, details, tiles and content. Its
Show menu has ticks for the navigation pane, which is the left-hand side, and for the compact
view, which fits more items in both panes. After another separator, See more (the three dots)
drops down the rest: Undo, Redo, Pin to Quick access or Add to Favourites, Copy path, Select all, Select none, Invert
selection, Properties, Options and About, and for a drive Cleanup and Optimize. As in Explorer, what is on it depends on what is selected on
the right; with nothing selected, it is for the folder being shown.

Folders that have been given an icon of their own show it, on both sides, as in Explorer.

As in Windows 11's Explorer, the right-click menu has a row of buttons: Cut, Copy, Paste (on
a folder or drive, or empty space, when there is something to paste), Rename and Delete. It is at
the end nearest the mouse: the top, or the bottom when the menu opens upwards for lack of room.
Click one, press its letter (T, C, P, M or D), or go to the row with the arrow keys, move along
it with Left and Right and press Enter.
The items of the right-click menus have icons and, on their right, the keys that do the same.
The icon of Open is that of the app that will open the file. Every menu has the same spacing.

On the left, the menu starts with Expand or Collapse in place of Open for what has a branch, as a
click opens it anyway, and every folder and drive on this computer also has New. OneDrive and the
Quick access links can be copied, but not cut, renamed or deleted there. A drive has Windows' own
commands for it, such as Turn on BitLocker, Format and Eject. The first time you right-click a drive, they can take a moment.

Compress to makes a ZIP, 7z or TAR file of what is selected, beside it, which can then be named.
Additional options opens Windows' own window for it, with more kinds. Versions of Windows whose
Explorer only makes ZIP files have Compress to ZIP file instead.

Other programs can add to the menu, as in Windows 11's Explorer. The commands of apps made for
Windows 11's menu are on it, near the end; an app with several has them on a submenu under its
name. Show more options, the last item, opens Windows' whole older menu with everything that is
installed (shell extensions).

The window fits itself to the scaling of the monitor it is on, and does so again when it is
moved to another or the scaling is changed. A new window is never larger than the screen.

A status bar along the bottom shows how many items the folder holds and, as in Explorer, how
many are selected, with their total size when only files are selected. It can be turned off in
Options.

The window title names the folder being shown, e.g. "Documents - RS File Explorer", or
"Local Disk (C:) - RS File Explorer" for a drive. An option shows the full path instead.

## Using it

| Action | How |
| --- | --- |
| Show a folder's contents | Click it in the tree |
| Use the Home page | Click Home, at the top on the left. As in Explorer, it has your Quick access folders, the pinned ones and then those you use often, and under them one list of files, with the date and where each is. The Recent and Favourites buttons above it choose which: the files you used last, or your favourites. Click the arrow before either part to close it or open it again. The page scrolls as one. Double-click a folder to go there, or a file to open it; the right-click menu of a file also has Open file location. The lists are Windows' own, and Folder Options has what to show of them, under Privacy. Files that were deleted are left out. A search typed on Home is of This PC. View on the toolbar has two views there, as in Explorer: Tiles, and Content, which has the folders in rows with the date each was last used. The choice is kept for the next time. The recent files are always in the order they were used, and the favourites in the order they were added, so Sort is greyed |
| Keep files as favourites | Right-click a file, or several, anywhere on the right and pick Add to Favourites. The Favourites button on the Home page lists them, and there they can be opened, renamed, copied and so on like any other files. To take one off the list, right-click it, there or in its folder, and pick Remove from Favourites; the file itself stays where it is. Both are also under ⋯ on the toolbar. The list is Windows' own, so File Explorer has the same favourites, and a change made in either shows in both. A favourite that is renamed in the app stays one. As in File Explorer, folders can't be favourites: pin them to Quick access instead. Windows 10 has no favourites, so the app has none there either |
| Choose where the app opens | Click ⋯ on the toolbar, pick Options and then, at the top of the General tab, Home or This PC. It is Home unless changed. File Explorer has this option too, but the two are separate. A folder to show, given when the app is started, goes before it |
| Choose what is shown of what you used | Click ⋯ on the toolbar, pick Options and, under Privacy on the General tab, untick Show recently used files or Show frequently used folders. The first are on Home, which has only the favourites without them, and the second on Home and after the pinned folders in Quick access. File Explorer has these two options too, but the app's are separate and change nothing there. The lists themselves are Windows' own, the same that File Explorer shows, so Clear empties them at once in both, and so does Clear in File Explorer. It can't be undone. Pinned folders and favourites stay, and what you use after that is listed again. What is turned off in File Explorer isn't shown in the app either, as Windows then doesn't list it |
| See the drives | Click This PC at the top of the tree, or go up from a drive. Drives that are plugged in or removed come and go by themselves, and the ⟳ button or F5 looks for them again. Under each is a bar that shows how full it is, red when less than a tenth is free, and how much is free. As in Explorer, This PC has views, columns, sorting and groups of its own: it starts in tiles, with network drives in a group apart, and Content has the bar too. In Details there are Total Size and Free Space, and Percent Full (also a bar), File System, Network Location, Comments and Status can be added |
| See the computer's properties | Right-click This PC and pick Properties (or press Alt+Enter): opens the About page in Windows' Settings, as Explorer does |
| See your Linux files | Click Linux at the bottom of the tree and pick a distribution, or type its path (`\\wsl.localhost\Ubuntu`). In a Linux folder, a typed path such as `/etc` works too. Windows starts the distribution if it isn't running, which can take a few seconds, during which the window waits. Linux is only there if a distribution is installed, and not if you have taken it out of Explorer's navigation pane; F5 on This PC or Linux looks again. Windows doesn't report every change made inside Linux, so press F5 if something is missing. There is no Recycle Bin for Linux files: deleting them is for good, and Windows asks first |
| See your OneDrive files | Click OneDrive, under Home at the top on the left, or expand it to see its folders. Work accounts and other clouds that add themselves to Explorer's navigation pane are there too, under the names they have in Explorer, but a phone that Windows adds there isn't. It isn't there if you aren't signed in to it, or have taken it out of Explorer's navigation pane; F5 looks again. Its folders have a Status column in the details view, with icons like Explorer's: a cloud for what is online only, a tick in a green ring for what is on this device, a solid green one for what is always kept on it, and arrows for what is waiting to be uploaded or downloaded. Opening an online file downloads it; listing it doesn't |
| Choose what OneDrive keeps on this device | Right-click files or folders in OneDrive and pick Always keep on this device, or Free up space to have them online only. A tick shows that they are always kept; pick it again to turn that off. For a folder it applies to everything in it. OneDrive does the downloading and freeing up, so it has to be running |
| Go into a folder | Double-click it (or select it and press Enter) on the right |
| Use Quick access | The links above the tree are the ones pinned in Windows' own Explorer, in the same order and with its pin icon at the end, and then the folders you use often, without a pin. Click one to go there. To add to them, right-click a folder or drive (in the tree or the list; several selected folders work too) and pick Pin to Quick access; to take one away, right-click it and pick Unpin from Quick access. Both are also under ⋯ on the toolbar, for what is selected on the right or, with nothing selected, the folder being shown. The list is shared with Explorer, so a change made in either shows in both. As in Explorer, files can't be pinned here, but they can be favourites |
| Open a folder from the taskbar | Right-click the app's button on the taskbar, whether it is pinned there or just open, and pick one of your Quick access links. It opens in a new window. Windows keeps this list, so it works while the app is closed. The app has to have been started once, and picks up links pinned or unpinned while it was closed when it is next started |
| Hide Quick access | Click ⋯ on the toolbar, pick Options and untick Show the Quick access panel. Only Home is then left above the tree. On unless unticked, and remembered. While it is off, the right-click menu offers to pin only on the Home page. The links stay on the taskbar's right-click list |
| Keep quick links apart from the tree | Clicking a folder's quick link also opens the tree to that folder and highlights it there. To leave the tree as it is and highlight only the link, click ⋯ on the toolbar, pick Options and untick Show a clicked link's folder in the tree too. On unless unticked, and remembered |
| Open in a new window | Right-click a folder or drive (in the tree or the list) and pick Open in new window. The app can also be started with a folder to show, e.g. `rs-file-explorer.exe "D:\Photos"` |
| Open a terminal in a folder | Right-click a folder or drive (in the tree, the list or Quick access), or empty space on the right for the folder being shown, and pick Open in Terminal. It opens Windows Terminal or, on a computer without it, Windows PowerShell |
| Make a folder or file | Click New on the toolbar, or right-click empty space on the right, or a folder or drive on the left, and point at New, and pick Folder, Shortcut or a kind of file. The list is Windows' own, with the same kinds as in Explorer. Then type a name and press Enter. Ctrl+Shift+N makes a folder straight away. Undo sends a new folder or file, but not a shortcut, to the Recycle Bin |
| Open every folder in its own window | Click ⋯ on the toolbar, pick Options and then, under Browse folders on the General tab, Open each folder in its own window. A folder or drive opened on the right (double-click, Enter or Open) then gets a new window. The tree, Quick access, the address bar and the arrows stay in the same one. File Explorer has this option too, with the same pictures beside it, but the two are separate |
| Open a file | Double-click it, or press Enter; it opens in its usual app |
| Open with a single click | Click ⋯ on the toolbar, pick Options and then, under Click items as follows on the General tab, Single-click to open an item. A click on the right then opens a file, folder or drive, and pointing at one for a moment selects it. Hold Ctrl or Shift while clicking to select several, and press F2 to rename. Items are underlined only when pointed at or, with the other choice under it, always, as the browser underlines links (Underline links in Windows' Internet Options). As with Browse folders, File Explorer has the same options, but they are separate |
| Open a file with another app | Right-click it and point at Open with: the submenu has the same apps as in Explorer, Search the Microsoft Store and Choose another app. A type that Windows knows no app for has only Open with..., which goes straight to the choice. As in Explorer, programs don't have it, a shortcut's is for the file it leads to, and it is for one file at a time |
| Run a program as administrator | Right-click it on the right and pick Run as administrator; Windows asks for permission first. As in Explorer, scripts such as `.bat` files and shortcuts to programs have it too. It is for one item at a time |
| Jump along the path | The address bar shows the path as parts, as in Explorer: click This PC, a drive or a folder to go there. Click the › after one to pick from its drives or subfolders. It starts with a small icon, as in Explorer: a house on the Home page, and a computer in This PC, the drives and Linux. The › after it lists Home, OneDrive, This PC and Linux. In OneDrive it starts with its icon, OneDrive and the name of the account, not the drive. A long path is shortened behind «, which lists the folders left out |
| Type or paste a path | Click empty space in the address bar (or press Ctrl+L, Alt+D or F4), type or paste a path and press Enter; Esc cancels. Quotes, / and %VARIABLES% work, and a path without a drive is taken from the folder being shown. A file's path opens the file with its usual app (or runs a program), and the window stays on the folder it was showing |
| Search | Click the search box at the top right (or press Ctrl+F, Ctrl+E or F3), type and press Enter. It is Windows' own search, as in Explorer: a word finds names with a word that starts with it, `*.jpg` or `*part*` match a whole name or any part of it, and filters such as `kind:picture`, `size:>10MB` or `date:last week` work too. It searches the folder being shown and, unless Search options says otherwise, all its subfolders or, from This PC, every drive. In folders that Windows indexes (Settings, Privacy & security, Searching Windows) it takes a moment and also looks inside files. Others it goes through file by file, which can take minutes for a whole drive; what is found shows as it goes. The results can be sorted, filtered, opened, renamed, copied, dragged and deleted like any other items, and have a Folder path column. F5 searches again. The first 50,000 results are shown |
| Search without the subfolders | Click Search options, which is on the toolbar while there are results, and pick Current folder. It searches again. All subfolders goes back to searching them too |
| Narrow a search | Click Search options and point at Date modified, Kind or Size, which have the same choices as in Explorer. What is picked is added to the text in the search box (`size:tiny`, say) and it searches again; a dot marks it, and picking another takes its place. To take one away, pick Any date, Any kind or Any size, or delete it from the box and press Enter |
| Search inside files | Click Search options and tick File contents. Without it, only folders that Windows indexes are searched for what is in the files. Reading every file makes the search slower. It is also on the Search tab of Options, as Always search file names and contents |
| Search system folders | System files, under Search options, is ticked unless you turn it off. Without it, a search of a whole drive leaves out the folders of Windows and of programs, and is faster |
| Search inside ZIP files | Click ⋯ on the toolbar, pick Options and then, on the Search tab, tick Include compressed files. What is found in one can be opened, for which a read-only copy is unpacked into Windows' temporary folder, and Open file location selects the ZIP file. To rename, move, copy or delete it, open the ZIP file itself |
| Choose how to search | The Search tab of Options has the choices of File Explorer's: whether to use the index and, for folders that aren't indexed, whether to include system directories and compressed files and to look inside files. If the results of a search are being shown, changing them searches again |
| Choose what is indexed | Click Search options and then Change indexed locations, which opens Windows' Indexing Options |
| Keep the search options | What is picked under Search options, the filters too, is remembered and applies to every later search, also in other windows. The filters are added to what is typed, unless it has its own (`size:huge`, say, for that search only). File contents and System files are Windows' own settings, so changing them here changes them in Explorer too, and the other way round |
| Stop a search | While it is still searching, click the ✕ in the search box, or press Esc in it. What was found so far stays in the list |
| Close a search | Click the ✕ in the search box once it has finished or was stopped (or press Esc in the box), or Close search, which is on the toolbar while there are results, or the folder in the address bar or tree, or go back. Back also returns to the results after opening a folder from them, and to an earlier search after a new one |
| Find where a search result is | Right-click it and pick Open file location: goes to its folder and selects it there |
| Delete | Right-click and click Delete in its row of buttons, or press the Delete key. Items go to the Recycle Bin |
| Change the options | Click ⋯ (See more) at the end of the toolbar and pick Options. The Folder Options box has General, View and Search tabs, as in File Explorer. OK applies what was changed and closes the box, Apply leaves it open. Most of them are [shared with File Explorer](#settings-shared-with-file-explorer) |
| See the app's version | Click ⋯ at the end of the toolbar and pick About, which also has a link to this page on GitHub |
| Select all, none or the others | Ctrl+A selects everything in the right-hand list. Select all, Select none and Invert selection, which swaps what is selected with what isn't, are under ⋯ on the toolbar |
| Copy, cut and paste | Ctrl+C, Ctrl+X, Ctrl+V, or the buttons on the right-click menu. Uses the Windows clipboard, so it works with Explorer too. Nothing is overwritten: a taken name gets " - Copy" added. Cut items show faded until they are pasted; Esc cancels a cut. A drive can be copied, into a folder with its name, but not cut |
| Copy as path | Right-click and pick Copy as path, click ⋯ on the toolbar and pick Copy path, or press Ctrl+Shift+C: puts the full path in quotes on the clipboard, one line per item, as Explorer does |
| Make a ZIP file | Right-click what is to be in it, point at Compress to and pick ZIP File, 7z File or TAR File, then type a name or press Enter. Undo deletes it again |
| Drag and drop | Drag files and folders onto a folder in the tree or list, onto OneDrive or a Quick access link, into the folder being shown, or to and from Explorer and other apps. As in Explorer, it moves within a drive and copies between drives; hold Ctrl to copy or Shift to move. The drag shows large icons with "Move to" or "Copy to" and the folder name under them. Hovering on a closed tree folder opens it, and dragging near the top or bottom edge scrolls. Undo reverses a drop made here |
| Rename | F2, the Rename button on the right-click menu, or click the name of a selected item; type the new name and press Enter (Esc cancels). Drives can be renamed too, but Undo doesn't change that back |
| Undo | Ctrl+Z, or Undo in the right-click menu or under ⋯ on the toolbar: reverses the last delete, copy, move, rename or new item, one at a time |
| Redo | Ctrl+Y, or Redo under ⋯ on the toolbar: does again what was last undone, one at a time, until something new is done |
| Use other programs' commands | Right-click an item, or empty space on the right for the folder being shown. Those of apps made for Windows 11's menu are under Properties. For all the others, pick Show more options, press Shift+F10, or hold Shift while right-clicking: with Shift, it also has the commands that Windows usually leaves out. On that menu, Open, Cut, Copy, Paste, Rename, Delete and Undo do the same as elsewhere in the app, and can be undone in the same way. The extensions run outside the app, so they take up none of its memory, and one that crashes doesn't take the app with it |
| See Properties | Right-click a file, folder or drive and pick Properties (or press Alt+Enter). Properties is also under ⋯ on the toolbar |
| Clean up or optimize a drive | Select it under This PC, or go to it and select nothing, then click ⋯ on the toolbar and pick Cleanup or Optimize. They open Windows' own Disk Cleanup, for that drive, and Optimize Drives, which lists them all. Network drives and discs have neither, and USB sticks and cards only Optimize |
| Go back / forward | The ← and → buttons, Alt+Left / Alt+Right, or the mouse's back and forward buttons |
| Go up a level | The ↑ button, Alt+Up or Backspace |
| Refresh | The ⟳ button or F5 |
| Sort the contents | Click a column header; click again to reverse. Or click Sort on the toolbar and pick a column (most are under More, and it needn't be one that is shown), or Ascending or Descending; a dot marks the ones in use |
| Group the contents | Click Sort on the toolbar, point at Group by and pick a column, shown or not. As in Explorer, each group ("Last week", "A - H", "Medium (1 - 128 MB)" and so on) has a heading; in the list view the groups are side by side, each in columns of its own under its heading. Click a heading to select what is in the group, or the arrow before it, which all views but the list have, to collapse or open the group. Ascending and Descending in the same menu turn the order of the groups round, the items in each stay sorted as before, and (None) takes the groups away. It applies to every folder in the window until it is closed. This PC has its own choice, which starts as Type |
| Change the view | Click View on the toolbar and pick one; a dot marks the one in use. Or press Ctrl+Shift+1 to 8, in the order of the menu, or hold Ctrl and turn the mouse wheel over the contents. The views with big icons, tiles and content show thumbnails of photos and other files that have them. The view applies to every folder in the window, and new windows start with the one picked last. This PC has its own, which is remembered in the same way. The column headings are only in the details view; in the others, sort with the toolbar, and filters stay on until you go to another folder |
| Filter the contents | Point at a column heading, click the arrow at its right-hand end and tick what to show, as in Explorer: types, sizes, dates ("Last week"), first letters and so on, whichever the folder has. Ticks in one column add to each other, and filters on several columns combine. A ✓ marks a filtered column's heading. Esc, or a click elsewhere, closes the list. Untick everything to clear a filter; going to another folder, or hiding the column, clears it too |
| Choose the columns | Right-click the column headings and tick the ones to show: Date modified, Type, Size, Date created, Date accessed, File extension and Attributes. Name is always shown, as in Explorer. Drag a heading to move its column. The choice, order and widths are remembered and apply to every folder and open window; This PC has its own |
| Choose details | Right-click the column headings and pick More..., or, in any view, click Sort on the toolbar, point at More and pick Choose details...: opens a list of all the columns, as in Explorer. Tick those to show, move them with Move Up and Move Down (the top one is the furthest left), and type how wide each is to be. Nothing changes until you click OK. In This PC it has the columns of drives |
| Size columns to fit | Right-click a column heading and pick Size Column to Fit, or Size All Columns to Fit, which is also there when you right-click the empty space after the last heading. As in Explorer, columns become as wide as the widest text in sight, but never too narrow for the heading. Double-clicking the right-hand edge of a heading fits its column to its text too |
| Show hidden files and folders | Click ⋯ on the toolbar, pick Options and tick Show hidden files, folders, and drives. They show with faded icons. This is File Explorer's own setting, so it changes there too, unless the two are [kept separate](#settings-shared-with-file-explorer) |
| Filter by exact dates | Click ⋯ on the toolbar, pick Options and tick Show a calendar in the filters of date columns. Those filters then have a calendar above the choices: click a day, or drag across several, and untick the box above it to clear them. Off unless ticked, and remembered |
| Show or hide the navigation pane | Click View on the toolbar, point at Show and click Navigation pane. Without it, the contents take up the whole width. It is shown unless unticked, and the choice is remembered and applies to every open window |
| Fit more items in | Click View on the toolbar, point at Show and click Compact view. The rows in both panes are then closer together, by as much as in Explorer, in the details, list and small icons views. Off unless ticked. This is File Explorer's own setting, so it changes there too, unless the two are [kept separate](#settings-shared-with-file-explorer) |
| Resize the panes | Drag the gap between them. New windows start with the position it was last dragged to |

The folder being shown updates by itself when something outside the app changes it: files and
folders that are added, deleted, renamed or saved show up within about a second, keeping
the selection and scroll position. So do folders in the navigation pane, wherever they are,
except that those made without telling Windows' shell, such as from a command prompt, can
wait until you switch back to the app. If the folder itself is deleted or renamed, the
folder above it is shown. Some network drives don't report changes; use Refresh there. In
OneDrive and other cloud folders, Windows can miss changes, deletions above all, so the app
also checks once a second, and when you switch back to it from another app.

## Settings shared with File Explorer

The View tab of Options has the list Advanced settings, like the one in File Explorer. Nine of the
settings on it are File Explorer's own, so a change made in either applies to both, straight away and
in every open window (for the icons on the desktop, press F5 there).

To keep them separate, untick **Share these settings with File Explorer** at the top of the list. The
app then has its own values of all nine, which start as they were, and a change made in either no longer
affects the other. Tick it again to go back to File Explorer's. The app remembers its own values for the
next time they are separate. The list shows the values that will apply as soon as the tick changes, and
nothing is saved until OK or Apply.

The nine settings are:

- **Always show icons, never thumbnails**, in the views with big pictures.
- **Decrease space between items (compact view)**, which is also under View, Show.
- **Display the full path in the title bar**, in place of the folder's name.
- **Hide empty drives**, such as a card reader with no card in it. If
  the drive doesn't show after putting one in, press F5.
- **Hide extensions for known file types**. Windows has this on until it is turned off. The types
  are those Windows says; some, such as `.dll`, always show their extension, and shortcuts never
  do. Renaming a file whose extension is hidden keeps the extension.
- **Hide protected operating system files**, such as `desktop.ini` and `pagefile.sys`. Turning it off
  shows them only while hidden files are shown too.
- **Show encrypted or compressed NTFS files in color**: encrypted ones in green, compressed ones in
  blue.
- **Show hidden files, folders, and drives**, with faded icons.
- **Show status bar**.
- **Always show availability status**, which puts the icons of the Status column on the icons in the navigation pane too, for OneDrive and the folders in it.

The settings on the Search tab are always File Explorer's too, even while those nine are kept separate,
as it is Windows' own search that reads them:

- **Don't use the index when searching in file folders for system files**, which goes through the
  files one by one instead.
- **Include system directories**, which is System files under Search options.
- **Include compressed files (ZIP, CAB...)**.
- **Always search file names and contents**, which is File contents under Search options.

The app's other options are always its own, kept in the registry under
`HKEY_CURRENT_USER\Software\RS File Explorer`.

## Low memory by design

The explorer uses the Win32 TreeView and ListView controls that are part of Windows, rather
than a GUI framework, so there is no GPU renderer or font atlas to load:

- Icons come from the system image list that Windows already has in memory.
- Tree branches are read only when you expand them, and the tree keeps no copy of folder paths.
- The contents list runs in virtual mode: it stores no text, and formats each visible cell
  only when it is drawn. Only one compact record per item in the current folder is kept.
- Thumbnails and big icons are made only for items that are drawn, and only in the views that
  show them. They are kept up to a limit of 32 MB, and dropped on leaving the folder.
- The release build is optimized for size (about 500 KB) and needs only Windows' own DLLs.

## Building

Install Rust from <https://rustup.rs> (with the MSVC toolchain, which brings the Windows SDK's
resource compiler used to embed the app icon), then:

```
cargo build --release
```

The program is at `target\release\rs-file-explorer.exe`. Run it straight away with `cargo run --release`.

Run the tests with `cargo test`.

The app icon is `assets/icon.ico`, drawn by `assets/make_icon.py` (needs Pillow).

## Checks and reviews

GitHub checks the formatting, unit tests and Clippy for each pull request, and again when it is
merged (`.github/workflows/ci.yml`).

Claude reviews each pull request when it is opened or marked ready for review
(`claude-review.yml`), and then shows in its Reviewers list. If it is opened with conflicts, the
review comes when they are resolved. Claude doesn't review drafts, pull requests from forks, or
pull requests that change `claude-review.yml` itself. To have it look again after changes, comment
`@claude review`. Mention `@claude` in a pull request or issue to ask it a question or have it change
the code (`claude.yml`). Only people who can write to the repository can do that, and not on pull
requests from forks. If the branch is pushed to after the comment but before Claude has fetched it,
the run stops with an error: comment again.

The reviews need two things set up once:

1. The [Claude GitHub App](https://github.com/apps/claude), installed on the repository.
2. A repository secret called `CLAUDE_CODE_OAUTH_TOKEN` (Settings, Secrets and variables,
   Actions), holding the token that `claude setup-token` prints. Reviews then count towards that
   Claude subscription's usage limits.

## Releasing

On GitHub, open the Actions tab, pick Release, click Run workflow and type the new version, such
as `0.2.0`. GitHub then tests and builds `main` on Windows, and publishes
`rs-file-explorer.exe` on the Releases page, tagged `v0.2.0`, with a list of the pull requests
merged since the last release.

The version in `Cargo.toml` is only for builds made by hand: the workflow uses the one typed in,
and doesn't change the file.

## Licence

Copyright (C) 2026 Russell

RS File Explorer is free software under the [GNU General Public License, version 3](LICENSE). You may
use, change and share it, also for money, but whoever gets a copy or a changed version from you must
be able to get its source code under the same licence. It comes with no warranty.

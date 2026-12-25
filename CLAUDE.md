# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

RS File Explorer is a small Windows file explorer written directly on Win32 common controls through `windows-sys`. Low memory use and a small binary are the point of the project: there is no GUI framework, and `windows-sys` is the only runtime dependency. Behaviour is meant to match Windows Explorer. `README.md` lists every feature and shortcut, so update it when user-visible behaviour changes.

## Commands

```
cargo build --release        # target\release\rs-file-explorer.exe
cargo run --release          # optionally: -- "D:\Photos" to open at a folder
cargo test
cargo test typed_paths       # one test, by name substring
cargo fmt --check
cargo clippy
```

On Windows, use the MSVC toolchain (its Windows SDK supplies the resource compiler that `build.rs` needs).

### Working from Linux

On a non-Windows host, plain `cargo build`, `cargo test` and `cargo clippy` **skip `win.rs`, `archive.rs`, `cloud.rs`, `com.rs`, `dnd.rs`, `filter.rs`, `groups.rs`, `jump_list.rs`, `linux.rs`, `new_menu.rs`, `open_with.rs`, `options.rs`, `pictures.rs`, `quick.rs`, `registry.rs` and `search.rs`**, which are `#[cfg(windows)]`. The unit tests do run, but passing them says nothing about the UI code. Always check that against a Windows target too:

```
rustup target add x86_64-pc-windows-msvc x86_64-pc-windows-gnu
# As CI does. Needs llvm-rc (package llvm), but no Windows linker.
cargo clippy --all-targets --target x86_64-pc-windows-msvc -- -D warnings
# Makes a runnable .exe. Needs gcc-mingw-w64-x86-64.
cargo build --release --target x86_64-pc-windows-gnu
```

`.github/workflows/ci.yml` runs the formatting check, the unit tests and Clippy (for the Windows target, with warnings as errors) on pull requests and `main`; run the same before pushing. `claude-review.yml` has Claude review pull requests, and `claude.yml` answers `@claude` in comments. `.github/workflows/release.yml` is run by hand to publish a release (see `README.md`); it stamps the version typed in, so `Cargo.toml`'s isn't raised for a release.

### UI tests

The "Windows UI" workflow (`.github/workflows/windows-ui.yml`) builds every pull request that changes more than `.md` files on a real Windows Server 2025 desktop and runs `tests/ui/smoke.ps1`, which uses the app with the mouse and keyboard, checks the disk and the list after each step, and takes pictures. A push that changes only `.md` files since the branch last passed skips it too. When a change can be seen or used, add steps for it to that script (`Click-Item`, `Drag-Item`, `Click-Button`, `Click-Menu`, `Send-Keys`, `Open-Options`, `Click-Options`, `Check`, `Save-Screen`) and look at the pictures. A click on the name of an item that is already selected starts a rename.

This workflow and CI each list every test and its result on the run's summary page (`.github/test-report.awk` makes CI's table).

The pictures are the run's `shots` artifact. A cloud session can't download artifacts, so they are in the job's log too, as `SHOT <name> <base64 PNG>` lines: `gh api repos/Russ256/RS-File-Explorer/actions/jobs/<job id>/logs`.

Runs use the Actions allowance of the owner's GitHub account, so check what you can locally first. The repository uses SHA-256 commit ids, which `actions/checkout` supports only from v6.0.3.

## Branches

Name a branch after the change it holds, in a few lowercase words joined by hyphens, after `feature/`, `fix/` or `docs/`: for example `feature/toolbar-sort` or `fix/pin-memory`. It should be obvious from the name what the branch is for.

A session that was given a generated branch name, such as `claude/project-thread-edfbb5`, may create and push a descriptively named branch instead. Russell, the repository's owner, has approved this. It doesn't cover pushing to `main` or to another session's branch.

## Architecture

- `fs_model.rs` and `recycle.rs` have no UI code and hold nearly all the unit tests. `fs_model.rs` has folder reading, sorting, naming, typed-path parsing and the drop rules; `recycle.rs` parses `$Recycle.Bin` to restore deleted items. Put decision logic here, as plain functions, so it can be tested on any OS.
- `win.rs` is the whole window: the `App` struct, `run()` (window setup and the message loop), `App::handle` (window messages) and `App::on_notify` (notifications from the tree, list and toolbars).
- `com.rs` is what the files that use COM share. `windows-sys` has no COM interfaces, so they are called by vtable index (`com::method`), and `Com` holds one and releases it. It also has the conversions between Rust's and Windows' text.
- `cloud.rs` is OneDrive, and other clouds that add their folder to Explorer's navigation pane through the registry, where it finds them. The Status column's icons come from the shell's `System.StorageProviderState`, which `Statuses` reads on threads of its own for the items that are drawn (until it answers, `CloudStatus::likely` or the last answer shows), except that a file that is online only is told by its attributes. Reading such a file downloads it, so check `fs_model::is_online_only` before reading any file that the user didn't open. `keep` sets what is always kept or freed up; the cloud's own program then does it. With `ExplorerSettings::cloud_states` on, folders of a cloud in the navigation pane have a status too (`App::tree_status`), looked up again every ten seconds. In a cloud's folders the address bar starts at the cloud, not the drive (`App::set_crumbs`, `fs_model::cloud_crumbs`). `cldapi.dll` is only loaded when there is a cloud. Windows' change notices aren't enough in OneDrive's folders (a new file showed at once, but one deleted in Explorer stayed; other file managers have had trouble with them too), so `App::check_cloud_folder` also compares `last_change` every second. The UI test makes a pretend one (`Add-Cloud`), as OneDrive needs an account; notices do arrive there, so the test can't tell whether that check works.
- `dnd.rs` does OLE drag and drop, and builds its own `IDropTarget` vtable. `data_object_for` makes what is dragged, also for `open_with.rs`; the items can be from different folders, as search results are. It passes events to `win.rs` through a callback.
- `filter.rs` is the list of tick boxes, with an optional calendar for dates (`Options::calendar`), that drops down from a column heading. It keeps no state, and posts what is ticked to `win.rs`.
- `groups.rs` gives the virtual list groups with headings, as Explorer does, through two undocumented interfaces of the list control: `IListView`, called by vtable index, and `IOwnerDataCallback`, which it implements.
- `quick.rs` reads and changes Windows' own Quick access list, and reads the recent files for the Home page, through undocumented shell folders and commands, by vtable index. The app stores no links itself. The parts of Windows that reading loads take over a megabyte and stay loaded, so it is done by a process of its own, as a search is: the app started with `--quick-access` (`quick::run`), which writes the lists to its output, updates the jump list when told to, and ends. Icon numbers are only good in one process, so the app looks those up itself.
- `jump_list.rs` puts the Quick access links on the list that right-clicking the taskbar button shows. Windows stores that list. It is updated after each reading (`quick::start_reading`), so the links are read and watched even with `Options::quick_access` off.
- `registry.rs` has the reading that `cloud.rs` and `linux.rs` share. `options.rs` has its own.
- `linux.rs` lists the installed Linux distributions (WSL) from the registry. Asking for anything in `\\wsl.localhost\<name>` starts that distribution, so don't, not even for an icon, until the user goes there. `fs_model::linux_path` tells such paths, and must be used instead of `Path::components`, as Rust doesn't take `\\wsl.localhost` alone for a network path.
- `new_menu.rs` is the New menu, on the toolbar and the right-click menu. It hosts the shell extension that Explorer uses for it, by vtable index, and `App::handle` passes it the menu's messages while a menu it is on is open. The extension makes the item and tells the `Site` it was given, and `WM_NEW_ITEM` then shows the item and starts naming it.
- `open_with.rs` puts "Open with" on the right-click menu of files. It hosts the shell extension that Explorer uses for it, by vtable index; `App::handle` passes it the menu's messages while the menu is open. For types where the extension has no submenu but Windows 11's menu does (`.log`), it makes one from the apps Windows recommends.
- `pictures.rs` makes the thumbnails and big icons on a thread of its own. `Pictures::draw` asks for one that isn't ready, and `WM_PICTURES_READY` says when to draw it. With `Options::share` off, thumbnails come from Windows' thumbnail cache, as the shell's own pictures follow Explorer's setting for them.
- `search.rs` searches with the shell's search folders, as Explorer does, by vtable index. A search can't be stopped, so each runs in a process of its own: the app started with `--search` (or `--search-folder-only`), which writes the paths found to its output and exits when its input is closed. To leave out the subfolders (`Query::subfolders`), it searches a saved search (`fs_model::folder_only_search`) that it keeps in a temporary file. File contents and System files are Windows' own settings in the registry (`options::WindowsSetting`), shared with Explorer; Windows reads them when a search starts. `Running` is the app's end of that, and starts the process with `CreateProcessW` (see Size).
- `icons.rs` draws icons for the menus of the View, Search options and See more buttons, with the ticks and dots of the first two in front of them (Windows hides its own behind an icon), from lines and boxes, without any Windows code. `MenuIcons` in `win.rs` puts them on the menus, and makes the other icons of See more and the right-click menu from the icon font. Open's icon there is from `App::open_icon`, which asks `open_with::opener` for the file's app. As any menu opens, `App::space_menu` gives all its items pictures of one height, which sets them equally far apart, so a new menu needs nothing for that; it also draws the ticks and dots of items without icons.
- `options.rs` is the Folder Options dialog and its registry storage. The dialog is a property sheet, whose tabs' layouts are resources in `build.rs`, along with the icon and manifest; control ids must match in both files. The View tab's list is filled in from `LISTED`. The bits that stand for the options there and in `WM_OPTIONS_PICKED`, by which each tab sends the window what was changed on it, follow the order of `Options::ticks`. The Search tab's boxes are in `SEARCH_BOXES`: they are `WindowsSetting`s, not in `Options`, and their bits come after those of `Options::ticks` (`save_searching`). They are shared with Explorer even with `Options::share` off, as Windows reads them itself. The General tab's choices are in `CHOICES`, and its pictures are Windows' own, from `shell32.dll`. `Options::explorer` (`ExplorerSettings`) holds the settings that are File Explorer's own. With `Options::share` off, the app has values of its own for them, under the same names in its own key. With it on, they are in Explorer's registry keys: only those changed are written, never the rest, open Explorer windows are told to refresh, and `watch_explorer` notices changes made elsewhere. Don't write them with `SHGetSetSettings`: it also writes the others as this process remembers them, which may be out of date. `Pictures::set_icons_only` calls it only to have Windows read them again. Privacy (`Options::privacy`) is the app's own too, but the lists are Windows', shared with Explorer: `quick::start_reading` leaves out what isn't to be shown, and Clear (`quick::clear_history`) clears them for Explorer as well. What else is on the General tab, Open RS File Explorer to (`Options::start_at_home`), Browse folders (`Options::own_window`) and Click items as follows (`Options::single_click`), is the app's own, although Explorer has the same options.

### Size

The release build is optimized for size, and some ordinary parts of the standard library are left out because each adds a lot to it. The Windows UI run's summary says how big the program is. Compare the size before and after a change that uses something new, and avoid:

- `std::process::Command` (about 35 KB): `search.rs` starts its process with `CreateProcessW`.
- Formatting floating-point numbers: `fs_model::format_bytes` uses whole numbers.
- Generic code that is compiled again for each type or closure it is used with, sorts above all: `fs_model::sort_entries` takes a `&dyn Fn` for this reason.

### State and re-entrancy

One `App` lives in a thread-local and is only ever borrowed as `&self`, so its fields are `Cell`/`RefCell`. `SendMessageW` and most control calls can re-enter `App::handle` or `on_notify` before returning. Do not hold a `RefCell` borrow across one that can lead back to the same field: clone the value out first, as in `self.current.borrow().clone()`.

Shell file operations, menus, message boxes and drags run message loops of their own. Work that could move list items under them (`TIMER_FOLDER_CHANGED`, `TIMER_OPTIONS_CHANGED`), or a message from a thread (`TIMER_KEEP_FAILED`), is therefore handled in the main loop in `run()`, not in `handle`, and is put off while `items_in_use()`. `TIMER_QUICK_LINKS` (new Quick access links) is handled there too, but is not put off. Keyboard shortcuts that work across controls are also handled in that loop. Use `ctrl_held` for those with Ctrl: AltGr, which types letters such as é, looks like Ctrl and Alt together.

### Tree and list

- The list is virtual (owner data): `App::entries` is the data, and `App::cell` writes text for visible cells on demand. Selection is kept by the control *by index*, so anything that reorders entries must remap it.
- `App::entries` holds only what the column filters let through; the rest of the folder is in `App::filtered_out`. Give a new reading of the folder to `prepare_entries`, which splits it, and don't take `entries` for everything in the folder. The grouping rules are in `fs_model` (`Grouping`, `Filters`).
- When grouped (`App::group_by`, per window), `entries` is in the order of the groups, and `sort_entries` keeps it so. Whatever replaces `entries` must give `Groups::show` the new `group_runs`, before setting the item count. The control has no groups in its list view, so there `App::arrange_columns` lays them out in columns (`fs_model::GroupColumns`) with the control in its small icons view, and must be called again after setting the item count. Ask `App::item_rect` and `Groups::ensure_visible` for an item's place, not the control's older messages.
- While `App::search` is set, the list has search results, and `App::current` is the folder that was searched. The `Entry::name` of a result is its full path, which `current.join` leaves as it is, so use `Entry::file_name` for the name alone. `refresh` then leaves the list alone: call `folders_changed` or `paths_changed` after a file operation, which look at the results in those folders on the disk again (`refresh_results`). Also nothing can be put in "the folder being shown". `TIMER_SEARCH` adds what was found, in the main loop. `stop_search` only stops it and keeps the results; `close_search` (the toolbar's Close search) goes back to the folder. The ✕ (`cancel_search`) does the first while it is running, and otherwise the second. `show_folder` also ends the search.
- The Home page (`App::at_home`) has the path `fs_model::HOME`, which isn't a folder, so check for it before using `App::current` on the disk. It is two lists: `App::tiles`, a second virtual list control with `App::quick_links`, and under it the usual list with `App::recent` as `entries`, named by their full paths like search results (`App::gathered` is true for both). The main window draws and handles their headings, and `App::home_parts` lays it all out. `App::view` is the details view meanwhile, and `App::folder_view` is the one to go back to. Home's own two views, tiles and content, differ only in the tiles (`App::home_content`), which are as wide as the list in the second; `App::shown_view` is what the View menu has for either kind of page. Its columns are fixed and not saved. It is never searched: `search_enter` goes to This PC first.
- With `options::ARCHIVES` on, a search also finds items inside ZIP files (`Entry::in_archive`). They aren't on the disk, so the searching process sends their details too (`fs_model::archived_line`), and only the shell can act on them. To open one, `archive.rs` has the shell unpack it into a temporary folder. Use `Entry::is_real_folder` before going into a folder or putting something in it.
- To show an item's name use `App::label`, which leaves out the extension if File Explorer's settings say so. What is typed in a rename then lacks it too, and `fs_model::with_hidden_extension` puts it back.
- With `Options::single_click` on, the list control itself opens items with one click, selects those pointed at and underlines them (`App::set_clicks`), but `paint_item` has to underline what it draws.
- Which columns the list has is an option (`Options::columns`), but use `App::columns`, which adds Folder path during a search and Status in a cloud's folders. A column's index in the control follows `Column::ALL`, not where it is seen (dragging headings only changes the control's order array), so turn an index into a `fs_model::Column` with `Columns::at`.
- The list has eight views (`fs_model::View`, set up by `App::show_view`). The list control keeps the layout, but draws no icons in the views with pictures: its image list there (`blank_icons`) is only a size, and `paint_picture` draws them. In the tiles view the "icon" is the whole tile, and the content view is the details view with one wide column; `paint_item` draws all of an item in both. The columns in the control match `Options::columns` only in the details view. `App::view` is per window, so it isn't in `Options`.
- "This PC" in the tree holds the drives. Under it, only there if WSL has distributions, is "Linux" (`App::linux`), whose path is `linux::root()`. What can't be done with drives (`App::showing_roots`, `can_delete`) can't be done with distributions either. This PC's path is empty, so an empty `App::current` means that it is being shown. The list then holds the drives, as entries named by their roots (`C:\`), which can't be renamed, cut, copied or deleted (`can_delete`).
- Tree items store no paths. `item_path` rebuilds them from the item and its parents, and branches are read only when expanded. A drive's `lParam` is its letter; a folder's is whether it is hidden.
- The navigation pane is one tree control (`App::tree`), so that it scrolls as one, as Explorer's does. Its outermost items, told apart by their `lParam`s (`App::root` finds one), are Home (`HOME_LINK`), OneDrive and other clouds (`App::clouds`, `CLOUD_LINK`), a line (`LINE_LINK`), the Quick access links, whose `lParam`s are indexes into `App::quick_links` which also have folders that aren't pinned but used often, another line (`TREE_LINE`), This PC and Linux. The lines can't be selected (`passes_line`). `paint_pin` and `paint_badge` draw the pins and statuses over the control's rows. `fill_quick_panel` fills in what is above `TREE_LINE`.
- What is above `TREE_LINE` opens with a click or Enter (`WM_QUICK_OPEN`), and what is under it (`is_under_line`) by being selected. `selected_tree_item` is 0 unless the selection is under it; `caret` is the selected item wherever it is, and `target_of` tells what any item is. A folder in a cloud can have two items, in the cloud's branch and under its drive (`find_items`); `goes_in_panel` says which of the two `go_to` uses. A tree control has only one selected item, so with `Options::link_in_tree` on `mark_item` highlights the other of a link and its folder. The links are read on a thread of their own (`quick::start_reading`).
- Options, which opens Folder Options, and About are on the toolbar's See more menu (`App::more_menu`).
- With `Options::navigation_pane` off, the tree is only hidden. It keeps its items and selection, and navigating still goes through it, but don't give it the focus.
- The rows' heights are Explorer's, measured, and depend on `ExplorerSettings::compact`. `App::size_rows` sets them. The list sizes its rows by its image list, so that makes `row_icons` again, with the icons at the same indexes.
- Folders with an icon of their own (from their `desktop.ini`) have it in both panes (`own_folder_icon`), as do files such as programs in the list (`App::own_icon`). OneDrive marks all its folders read-only, which is what Windows goes by, so that alone doesn't mean there is one.
- The list and the tree share an image list of the app's own (`row_icons`), so system icon indexes must go through `row_icon` before they use them. Windows makes its own lists for the main monitor's scaling only; `add_system_icon` copies from them, shrinking a larger icon for other scalings.
- The window is DPI aware for each monitor. `App::scale` changes when `WM_DPICHANGED` calls `App::rescale`, so size things with `px` when they are used, and make `rescale` redo anything kept in pixels (fonts are in `App::fonts`). Use `GetSystemMetricsForDpi`, not `GetSystemMetrics`, for sizes within the window.

### Navigation and updating

Selecting a tree item is what normally shows a folder and records history. Use `go_to(path)` to navigate: it selects the tree item, or shows the folder directly when the tree doesn't have it (hidden folders, network shares). To move the tree selection without showing the folder, set the `quiet_select` flag around the change. Always select through `select_tree_item` or `select_item`: `on_notify` refuses a selection that neither the user nor the app asked for, which a tree with nothing selected makes when it gets the focus. With `Options::link_in_tree` off, a folder opened from its Quick access link leaves only the link selected, so don't take the tree's selection for the folder being shown: that is `App::current`.

There are two ways to update the panes:

- `show_folder` / `refresh` / `reload_branch` re-read from scratch and reset the selection or collapse branches.
- `replace_entries` / `sync_branch` apply differences and keep the selection, scroll position and open branches. Use these for changes the user didn't make in this window (shell change notifications, options changed in another window).

### File operations

Deletes, copies, moves and renames go through `shell_op` (`SHFileOperationW`), so Windows shows its own dialogs. Afterwards the code checks the disk to see what really happened, and gives only that to `history` as an `UndoAction`: `did` for something new, which clears what could be redone, and `undid` and `redid` from `undo` and `redo`. Paste and drop share `transfer`, which never overwrites: `fs_model::unique_destination` picks a free name.

"Open in new window" starts another process with the folder as its argument. So does opening a folder in the list with `Options::own_window` on (`App::activate`); other ways of navigating stay in the window. Windows share only what is in the registry: the options, whose changes they tell each other about with a broadcast registered message (each window notices changes to File Explorer's settings by itself), and the last view picked (`options::save_view`) and splitter position (`options::save_splitter`), which only new windows read, and what was last picked from Search options (`options::save_search`), which is read for each search that is typed.

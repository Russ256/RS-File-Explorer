//! The explorer window, built on plain Win32 controls.
//!
//! Layout: an address bar across the top and a toolbar of file commands under it, then the
//! drives/folders tree on the left and the folder contents on the right, with a draggable
//! splitter between them. A pane with the details of what is selected can be to the right of
//! those, with a splitter of its own.
//!
//! Memory is kept low by:
//! - using the system's own TreeView and ListView controls and the shared system image list
//!   for icons, instead of a GUI framework;
//! - loading tree branches only when they are expanded, and keeping no copy of folder
//!   paths: a tree item's path is rebuilt from its item and its parents when needed;
//! - running the ListView in virtual mode: it holds no text, and asks for each visible
//!   cell's text as it paints, which is written straight into the control's buffer.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::{
    DATE_SHORTDATE, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, LOCALE_IFIRSTDAYOFWEEK,
    LOCALE_RETURN_NUMBER, TIME_NOSECONDS,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_ENCRYPTED,
    FILE_ATTRIBUTE_NORMAL, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{HKEY, RRF_RT_ANY, RegCloseKey, RegGetValueW};
use windows_sys::Win32::System::Threading::{GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_F2, VK_F3, VK_F4, VK_F5, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{GUID, HRESULT, PCWSTR, w};

use crate::archive;
use crate::classic_menu::{self, DriveCommand, Errand, Prepared, Ready};
use crate::cloud::{self, Cloud, Keep, Statuses, WM_CLOUD_STATUS};
use crate::com::{from_wide, from_wide_ptr, id_list_of, wide, wide_path};
use crate::details;
use crate::details_pane::{self, DetailsPane};
use crate::dnd::{self, DropEvent};
use crate::drives::{self, WM_DRIVE_READ};
use crate::extensions::Extensions;
use crate::filter::{self, WM_FILTER_DAYS, WM_FILTER_DONE, WM_FILTER_TICKED};
use crate::folder_views;
use crate::fs_model::{
    self, CloudStatus, Column, ColumnSizes, Columns, Drive, DropAction, Entry, Filters, FolderLook,
    Group, GroupColumns, GroupRun, Grouping, History, MenuItemKind, Neighbour, PinChoice,
    QuickChange, SEARCH_FILTERS, Sharing, ShellCommand, ShellCommands, Space, Transfer, View,
    Widths, WindowPlace,
};
use crate::grey_icons;
use crate::groups::Groups;
use crate::icons::{self, Icon, Mark};
use crate::linux;
use crate::menu_keys;
use crate::menu_row;
use crate::network::{self, Looking, Reach, WM_NETWORK_READ, WM_SHARING_CHANGED};
use crate::new_menu::NewMenu;
use crate::open_with::{self, OpenWith, Opener};
use crate::options::{
    self, ExplorerSettings, Options, Underline, WM_CLEAR_HISTORY, WM_FOLDER_VIEWS,
    WM_OPTIONS_PICKED,
};
use crate::pictures::{Pictures, WM_PICTURES_READY};
use crate::quick::{self, Pins, QuickLink};
use crate::recycle;
use crate::search;
use crate::share;
use crate::shortcuts;
use crate::tab_bar::{self, TabBar};
use crate::tabs;
use crate::transfer;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, COPYDATASTRUCT, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardOwner, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
    DROPEFFECT_NONE, OleInitialize, RevokeDragDrop,
};

mod app_tabs;
use app_tabs::{Tab, edge_height, extend_frame, frame_message, place_name};

/// The window's class, by which other windows of the app know it.
const WINDOW_CLASS: &str = "RsFileExplorerWindow";

const ID_TREE: usize = 1;
const ID_LIST: usize = 2;
const ID_TILES: usize = 4;
/// The bar above Network, and the cross that closes it.
const ID_NOTICE: usize = 5;
const ID_NOTICE_CLOSE: usize = 6;
/// The buttons in the details pane.
const ID_DETAILS_SHARE: usize = 7;
const ID_DETAILS_PROPERTIES: usize = 8;
const ID_TABS: usize = 9;
/// Checks the folder again after a drag out of the window (see `dragged_out`).
const TIMER_AFTER_DRAG: usize = 1;
/// Updates the panes shortly after something changed the folder being shown (see
/// `folder_event`). Handled in the message loop, not the window procedure.
const TIMER_FOLDER_CHANGED: usize = 2;
/// Loads options saved by another window. Handled in the message loop, for the same reason.
const TIMER_OPTIONS_CHANGED: usize = 3;
/// Saves the column widths, once they have stopped changing.
const TIMER_COLUMNS_RESIZED: usize = 4;
/// Shows the Quick access links that were read. Handled in the message loop, like the folder
/// and options timers.
const TIMER_QUICK_LINKS: usize = 5;
/// How long the window waits for what is on the Home page before it opens without it. It usually
/// takes a few tenths of a second, but a recent file can be on a network that doesn't answer.
const LONGEST_OPENING: Duration = Duration::from_secs(2);
/// Reads the Quick access links again, once they have stopped changing.
const TIMER_QUICK_CHANGED: usize = 6;
/// Runs during a search, to show what it has found.
const TIMER_SEARCH: usize = 7;
/// Looks again at the status of items that are being uploaded or downloaded.
const TIMER_SYNCING: usize = 8;
/// Looks whether the folder being shown has changed, while it is in a cloud.
const TIMER_CLOUD_CHANGED: usize = 9;
/// How often that is done, in ms.
const CLOUD_CHANGED_EVERY: u32 = 1000;
/// Looks again at the statuses in the navigation pane.
const TIMER_TREE_STATES: usize = 10;
/// Runs until there is a good moment to say that `App::keep_on_device` failed.
const TIMER_KEEP_FAILED: usize = 11;
/// Runs from when a drive came or went until there is a good moment to show that.
const TIMER_DRIVES_CHANGED: usize = 12;
/// Runs from when a drive was read until there is a good moment to show that.
const TIMER_DRIVES_READ: usize = 15;
/// Runs from when something in Network was found until there is a good moment to show that.
const TIMER_NETWORK: usize = 16;
/// Shows the message that network discovery couldn't be turned on.
const TIMER_SHARING: usize = 17;
/// Ends `App::set_waiting`.
const TIMER_WAITING: usize = 19;
/// Says why a folder that was to be gone to can't be opened (see `App::can_open`).
const TIMER_UNREACHABLE: usize = 20;
const LONGEST_WAITING: u32 = 30_000;
/// Looks through Network again while it is shown, as computers come and go. Windows doesn't tell.
const TIMER_LOOK_NETWORK: usize = 18;
const LOOK_NETWORK_EVERY: u32 = 10_000;
/// How long to wait first, in ms: Windows tells of it before it has the drive's name, and a disk
/// can have several.
const DRIVES_CHANGED_DELAY: u32 = 500;
/// The same after a drive was renamed here.
const DRIVE_RENAMED_DELAY: u32 = 2000;
const TREE_STATES_EVERY: u32 = 10_000;
/// How long to wait after a change before updating, in ms, so a burst (many files being
/// copied in, say) is one update. Folders that are slow to read are left longer.
const FOLDER_CHANGED_DELAY: u32 = 250;
/// Updates the branches of the navigation pane shortly after folders in them came, went or were
/// renamed (see `watch_branches`). Handled in the message loop, like the folder timer.
const TIMER_BRANCHES_CHANGED: usize = 13;
/// Runs for a while after a change, to look for others that Windows didn't tell of (see
/// `App::look_again`).
const TIMER_LOOK_AGAIN: usize = 14;
/// How often it looks, in ms, and how many times. Windows can miss changes for three seconds.
const LOOK_AGAIN_EVERY: u32 = 500;
const LOOKS: u32 = 10;
/// Makes the list ask again what to say when it is empty. windows-sys doesn't have it.
const LVM_RESETEMPTYTEXT: u32 = LVM_FIRST + 84;
/// Any part of an item: its icon, its name or its state image.
const LVHT_ONITEM: u32 = LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON;

/// Heights of a row in the left-hand pane and in the list, at 100% scaling, as Explorer has
/// them: usually, and in its compact view.
const TREE_ROW: f32 = 32.0;
const TREE_ROW_COMPACT: f32 = 24.0;
const LIST_ROW: f32 = 28.0;
const LIST_ROW_COMPACT: f32 = 21.0;
/// Width of the draggable gap between the two panes, at 100% scaling.
const SPLITTER_WIDTH: f32 = 7.0;
/// The least that the splitters leave of the navigation pane, the list and the details pane, which
/// has room for its pictures then.
const LEAST_NAVIGATION: f32 = 120.0;
const LEAST_LIST: f32 = 150.0;
const LEAST_DETAILS: f32 = 240.0;
/// The spacing of the address bar: before and after its icon, on both sides of
/// each folder's name, the width of an arrow's button, and the size of the arrow in it, which is
/// Explorer's. The icon is as far from its arrow as the names are from theirs.
const CRUMB_ICON_LEFT: f32 = 10.0;
const CRUMB_ICON_GAP: f32 = 8.0;
const CRUMB_PAD: f32 = 6.0;
const CRUMB_ARROW: f32 = 18.0;
const CRUMB_GLYPH: f32 = 12.0;
/// Size of the pins of Quick access links, and of the space at the end of a row that is
/// kept for one, at 100% scaling.
const PIN_SIZE: f32 = 10.0;
const PIN_SPACE: f32 = 17.0;
/// The size of a status on an icon of the tree.
const BADGE_SIZE: f32 = 13.0;
/// The blue-grey of Explorer's pins.
const PIN_COLOR: COLORREF = 0x00A6_A095;

// Navigation buttons left of the address bar.
const CMD_BACK: i32 = 101;
const CMD_FORWARD: i32 = 102;
const CMD_UP: i32 = 103;
const CMD_REFRESH: i32 = 104;
// The toolbar under the address bar.
const CMD_CUT: i32 = 111;
const CMD_COPY: i32 = 112;
const CMD_PASTE: i32 = 113;
const CMD_RENAME: i32 = 114;
const CMD_DELETE: i32 = 115;
const CMD_SORT: i32 = 116;
const CMD_VIEW: i32 = 117;
/// The gaps before Sort and See more.
const CMD_SEPARATOR: i32 = 118;
const CMD_MORE_SEPARATOR: i32 = 119;
const CMD_MORE: i32 = 120;
const CMD_NEW: i32 = 121;
/// The gap after New.
const CMD_NEW_SEPARATOR: i32 = 122;
/// Goes from the results of a search back to the folder. This button and Search options, and the
/// gap before them, are on the toolbar only while there are results.
const CMD_CLOSE_SEARCH: i32 = 123;
const CMD_SEARCH_OPTIONS: i32 = 124;
const CMD_SEARCH_SEPARATOR: i32 = 125;
/// Shows or hides the details pane. This is on a toolbar of its own, at the right.
const CMD_DETAILS: i32 = 126;
/// Height of the bar holding the buttons and address box, and width of one button, at 100%.
const BAR_HEIGHT: f32 = 30.0;
const BUTTON_WIDTH: f32 = 34.0;
/// Width of a button on the toolbar, which Explorer spaces further apart.
const COMMAND_WIDTH: f32 = 40.0;
/// The buttons that drop down a menu, at 100%: the space at their ends and between their
/// parts, and the sizes of their icon and arrow.
const DROP_PAD: f32 = 10.0;
const DROP_GAP: f32 = 7.0;
const DROP_ICON: f32 = 16.0;
const DROP_ARROW: f32 = 8.0;
const ADDRESS_HEIGHT: f32 = 26.0;
/// Height of the bar above Network that says what is turned off.
const NOTICE_HEIGHT: f32 = 28.0;
/// How wide the search box is, unless that is more than a third of the window.
const SEARCH_WIDTH: f32 = 240.0;
/// The space at its end for the magnifying glass, or the cross that ends a search.
const SEARCH_BUTTON: f32 = 30.0;
/// Width and height of the first window, at 100%, if the screen has room for it. Later ones open
/// as the last one was (`restore_place`).
const OPENING_SIZE: (f32, f32) = (1100.0, 707.0);
/// How far a window opens beside another that is where it would go, at 100%.
const CASCADE: f32 = 26.0;

/// Size of an item in the tiles view, and height of one in the content view, at 100%.
const TILE_WIDTH: f32 = 250.0;
const TILE_HEIGHT: f32 = 62.0;
const CONTENT_HEIGHT: f32 = 50.0;
/// The Home page, measured from Explorer's: how far apart the Quick access tiles are, how tall
/// its two headings are, and how far in what is under them is.
const HOME_TILE: (f32, f32) = (284.0, 60.0);
const HOME_TILE_ICON: f32 = 48.0;
const HOME_HEADING: f32 = 44.0;
const HOME_INDENT: f32 = 28.0;
/// The buttons in the second heading: how tall they are and how far apart, and where the middle of
/// the icon and the start of the text are in one. Then what they say, with their icons.
const HOME_BUTTON: (f32, f32) = (31.0, 8.0);
const HOME_BUTTON_PARTS: (f32, f32) = (20.0, 36.0);
const HOME_BUTTONS: [(PCWSTR, PCWSTR); 2] = [
    (w!("Recent"), w!("\u{E823}")),
    (w!("Favourites"), w!("\u{E734}")),
];
/// The lParam of Home in the tree, and what `WM_QUICK_OPEN` has for it.
const HOME_LINK: isize = -1;
/// What `WM_QUICK_OPEN` has for a folder in a cloud's branch, which is the selected one. The
/// lParams of the folders themselves are as in the tree.
const BRANCH_LINK: isize = isize::MIN;
/// And what it has for the selected one under This PC, Network or Linux.
const AGAIN_LINK: isize = isize::MIN + 5;
/// The lParam of the row under Home, which only has a line across it, as in Explorer.
const LINE_LINK: isize = -2;
/// The lParams of the rest of the outermost items: This PC, the line above it, Linux and Network.
const THIS_PC_ROOT: isize = isize::MIN + 1;
const TREE_LINE: isize = isize::MIN + 2;
const LINUX_ROOT: isize = isize::MIN + 3;
const NETWORK_ROOT: isize = isize::MIN + 4;
/// The same for the first of `App::clouds`, which are between those two. The next is one less.
const CLOUD_LINK: isize = -3;
/// The drawing of one column of an item.
const CDDS_SUBITEMPREPAINT: NMCUSTOMDRAW_DRAW_STAGE = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
/// Space for the arrow before a group's label.
const GROUP_ARROW_SPACE: f32 = 21.0;
/// How far in the items under a group's heading are, except in the details view.
const GROUP_INDENT: f32 = 14.0;
const GROUP_ARROW: f32 = 10.5;
/// In the list view, where groups are in columns: how far down the items start, how far in
/// each column they are, and how far from the left and top of its group a heading's text has
/// its space.
const COLUMNS_TOP: f32 = 30.0;
const COLUMN_INDENT: f32 = 30.0;
const COLUMN_HEADING_LEFT: f32 = 6.0;
const COLUMN_HEADING_TOP: f32 = 3.0;
/// The dark blue of Explorer's group headings.
const GROUP_COLOR: COLORREF = 0x0087_321E;
/// Space around the parts of an item in those two views.
const ITEM_PAD: f32 = 8.0;
/// Width of the dates and sizes at the end of a row in the content view, and the width of
/// the list from which they are shown.
const CONTENT_END: f32 = 220.0;
const CONTENT_END_FROM: f32 = 460.0;
/// The widest that a name makes the columns of the list and small icons views.
const NAME_LIMIT: f32 = 360.0;

/// Posted to update the status bar once a burst of selection changes is over.
const WM_UPDATE_STATUS: u32 = WM_APP + 1;
/// Sent by the shell when something changes in the folder being shown, and in the folder
/// that holds it (see `watch_folder`).
const WM_FOLDER_CHANGED: u32 = WM_APP + 2;
const WM_PARENT_CHANGED: u32 = WM_APP + 3;
/// Posted to ourselves when a column heading is dropped, as the list moves it after telling us.
const WM_COLUMNS_DRAGGED: u32 = WM_APP + 4;
/// Posted to ourselves, with the column's index, when the arrow on a heading is clicked.
/// (The next three message numbers are in filter.rs.)
const WM_FILTER_OPEN: u32 = WM_APP + 5;
/// Sent by the shell when Quick access may have changed.
const WM_QUICK_CHANGED: u32 = WM_APP + 9;
/// Posted to ourselves, with the link's index, when a Quick access link is clicked.
const WM_QUICK_OPEN: u32 = WM_APP + 10;
/// Posted when the Quick access links have been read.
const WM_QUICK_READ: u32 = WM_APP + 11;
/// Posted to ourselves when the content view's rows aren't as wide as the list. (Number 12
/// is in pictures.rs.)
const WM_FIT_CONTENT: u32 = WM_APP + 13;
/// Posted to ourselves when something was made from the New menu (see `App::new_item`).
const WM_NEW_ITEM: u32 = WM_APP + 14;
/// Posted by the thread of `App::keep_on_device` if it failed. (The numbers up to it are in
/// options.rs and cloud.rs.)
const WM_KEEP_FAILED: u32 = WM_APP + 18;
/// What happens to "Show more options" (see `classic_menu::track`), and that something was made
/// from the New menu on it.
const WM_CLASSIC_MENU: u32 = WM_APP + 19;
const WM_CLASSIC_MADE: u32 = WM_APP + 20;
/// Posted to ourselves when branches of the navigation pane may have been filled or taken away.
const WM_WATCH_BRANCHES: u32 = WM_APP + 21;
/// Sent by the shell when a folder in one of those branches came, went or was renamed.
const WM_BRANCH_CHANGED: u32 = WM_APP + 22;
/// Posted to ourselves when another window gave us a tab. (The numbers up to it are in other files.)
const WM_TAB_SENT: u32 = WM_APP + 28;

// The right-click menu's commands. "Open with" has its own, from 1000 up, and New from 2000.
const MENU_OPEN: i32 = 1;
const MENU_PROPERTIES: i32 = 2;
const MENU_DELETE: i32 = 3;
const MENU_UNDO: i32 = 4;
const MENU_CUT: i32 = 5;
const MENU_COPY: i32 = 6;
const MENU_PASTE: i32 = 7;
const MENU_RENAME: i32 = 8;
const MENU_COPY_PATH: i32 = 9;
const MENU_NEW_WINDOW: i32 = 10;
const MENU_PIN: i32 = 11;
const MENU_TERMINAL: i32 = 12;
const MENU_LOCATION: i32 = 13;
const MENU_RUN_AS_ADMIN: i32 = 14;
const MENU_ALWAYS_KEEP: i32 = 15;
const MENU_FREE_UP: i32 = 16;
const MENU_MORE: i32 = 18;
const MENU_ZIP: i32 = 19;
const MENU_7Z: i32 = 20;
const MENU_TAR: i32 = 21;
const MENU_COMPRESS_MORE: i32 = 22;
/// Expand or Collapse, in the tree.
const MENU_BRANCH: i32 = 23;
const MENU_MAP_DRIVE: i32 = 24;
const MENU_DISCONNECT_DRIVE: i32 = 25;
const MENU_SHARE: i32 = 26;
const MENU_NEW_TAB: i32 = 27;
/// The first of a drive's commands, such as Format.
const MENU_DRIVE: i32 = 100;
/// The row of buttons, which gives the command of the one picked instead.
const MENU_ROW: i32 = 17;
/// The space above and below the icons of menus, which sets their items apart.
const MENU_ICON_MARGIN: f32 = 3.0;

/// What a right-click menu or Alt+Enter applies to.
#[derive(Clone, Copy)]
enum Target {
    /// "This PC", or a drive or folder, in the tree, or a folder in a cloud's branch.
    Tree(HTREEITEM),
    /// An item in the contents pane, by index.
    Item(i32),
    /// A link in the tree or on the Home page, by index.
    Quick(usize),
    /// The Home page, from the tree.
    Home,
    /// OneDrive or the like itself, from the tree, by its place in `App::clouds`.
    Cloud(usize),
    /// The empty space in the contents pane: the folder (or "This PC") being shown.
    CurrentFolder,
}

/// Somewhere to go back or forward to.
#[derive(Clone)]
struct Place {
    path: PathBuf,
    /// What was searched for there, if it is the results that were shown.
    search: Option<Query>,
}

/// What to search for, and where.
#[derive(Clone, PartialEq)]
struct Query {
    /// What was typed.
    text: String,
    /// Whether to look in the folder's subfolders too.
    subfolders: bool,
}

/// The search whose results are being shown.
struct Search {
    query: Query,
    /// None once it has finished or was stopped.
    running: Option<search::Running>,
    /// Whether it was stopped before it had finished.
    stopped: bool,
    /// Whether there was more to find than can be shown.
    cut_short: bool,
    /// Whether any of the results are inside ZIP files and the like.
    in_archives: bool,
    /// Results that have since been deleted or moved. They are shown again if they come back,
    /// as Undo can bring them.
    gone: Vec<Entry>,
}

/// The bars that can be dragged, by the pane that they size.
#[derive(Clone, Copy, PartialEq)]
enum Splitter {
    Navigation,
    Details,
}

/// Something Ctrl+Z can undo, and Ctrl+Y do again.
enum UndoAction {
    /// Items sent to the Recycle Bin, and the time (FILETIME) just before they went.
    Delete { paths: Vec<PathBuf>, since: u64 },
    /// Copies made by a paste: (what was copied, the copy).
    Copy { copies: Vec<(PathBuf, PathBuf)> },
    /// Items moved by pasting after a cut: (where each was, where it went).
    Move { moves: Vec<(PathBuf, PathBuf)> },
    /// A rename: (old path, new path).
    Rename { from: PathBuf, to: PathBuf },
    /// Something made from the New menu and, once that is undone, the time (FILETIME) just
    /// before it went to the Recycle Bin.
    Create { path: PathBuf, deleted: u64 },
    /// Shortcuts that were made, and the same time.
    Shortcuts { paths: Vec<PathBuf>, deleted: u64 },
}

impl UndoAction {
    fn menu_text(&self) -> *const u16 {
        match self {
            UndoAction::Delete { .. } => w!("&Undo Delete\tCtrl+Z"),
            UndoAction::Copy { .. } => w!("&Undo Copy\tCtrl+Z"),
            UndoAction::Move { .. } => w!("&Undo Move\tCtrl+Z"),
            UndoAction::Rename { .. } => w!("&Undo Rename\tCtrl+Z"),
            UndoAction::Create { .. } => w!("&Undo New\tCtrl+Z"),
            UndoAction::Shortcuts { .. } => w!("&Undo Create shortcut\tCtrl+Z"),
        }
    }
}

/// An icon and type name shared by every item of one kind (folders, or files with one extension).
struct Kind {
    /// In the list's image list, and in the system one.
    icon: i32,
    system_icon: i32,
    type_name: String,
    /// Files of this type each have their own icon (programs, shortcuts, icon files), so
    /// the icon is looked up per file rather than taken from `icon`.
    own_icons: bool,
    extension: ExtensionShown,
}

/// When the names of files of one type are shown with their extension.
#[derive(Clone, Copy, PartialEq)]
enum ExtensionShown {
    Always,
    /// Unless File Explorer's setting says to hide it.
    Usually,
    Never,
}

/// Extensions whose files carry their own icons, which Explorer shows per file.
const OWN_ICON_EXTENSIONS: &[&str] = &[
    "exe",
    "lnk",
    "url",
    "ico",
    "cur",
    "ani",
    "msc",
    "scr",
    "cpl",
    "appref-ms",
];

/// Where the parts of the Home page are, in `App::page`, before it is scrolled.
struct HomeParts {
    /// The headings of Quick access and of the files. Empty for one that isn't there.
    headings: [RECT; 2],
    /// What is under each. Empty if it is closed.
    tiles: RECT,
    files: RECT,
    /// How tall they are together.
    height: i32,
}

/// The icon at the start of the address bar, as in Explorer.
#[derive(Clone, Copy)]
enum CrumbsIcon {
    Home,
    /// For This PC, Linux and all that is in them, and the folders in shared ones.
    Computer,
    /// For what `fs_model::has_network_icon` holds for.
    Network,
    /// That of the cloud the path starts at, in the system image list.
    Cloud(i32),
}

/// One folder in the path shown in the address bar.
struct Crumb {
    label: String,
    path: PathBuf,
}

/// The parts of the address bar that can be clicked.
#[derive(Clone, Copy, PartialEq)]
enum CrumbPart {
    /// The arrow after the icon: a menu of the places a path can start at.
    Start,
    /// A folder in the path: goes there.
    Folder(usize),
    /// The arrow after a folder: a menu of its subfolders.
    Arrow(usize),
    /// "«" when the path is too long to fit: a menu of the folders left out.
    Overflow,
}

struct CrumbBox {
    rect: RECT,
    part: CrumbPart,
}

/// Where a group's heading was clicked.
#[derive(Clone, Copy)]
enum HeadingClick {
    /// Where all there is to do was done, so the list isn't told: on the arrow, as it would
    /// select the group, or on a heading in the list view, which it doesn't know of.
    Done,
    /// Elsewhere. The list is told that it was at this distance from the left, on the label,
    /// as it still has an arrow of its own at the right, which isn't drawn.
    Label(i32),
}

/// What is drawn for an item in the tiles and content views, and where.
struct ItemParts {
    bounds: RECT,
    picture: RECT,
    /// Lines of text, the item's name first.
    texts: Vec<(String, RECT)>,
    /// The bar that shows how full a drive is.
    bar: Option<(RECT, Space)>,
}

/// The kinds of place the contents pane shows, each of which has a look of its own.
#[derive(Clone, Copy, PartialEq)]
enum Page {
    /// Folders, the results of a search and the Linux distributions.
    Folder,
    /// This PC, unless it is being searched.
    Drives,
    Home,
    /// Network, and a computer in it, with what that shares.
    Network,
    Server,
}

/// How the contents pane shows its items, as `App::view`, `App::sort` and `App::group_by` have it.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    view: View,
    sort: (Column, bool),
    group_by: Option<(Column, bool)>,
}

/// A drive that is being read.
struct DriveReading {
    root: String,
    /// Read it once more afterwards, as something may have changed since it began.
    again: bool,
}

/// The fonts the window uses, at the size for the monitor it is on.
#[derive(Clone, Copy)]
struct Fonts {
    text: HFONT,
    /// The same, underlined, for names that open with a single click.
    underlined: HFONT,
    /// For the headings on the Home page.
    heading: HFONT,
    /// For the name at the top of the details pane: a third larger, as in Explorer.
    title: HFONT,
    /// Height of one line of text in it.
    text_h: i32,
    /// The icon font, at the sizes of the toolbars' icons, the arrows on the Sort and View
    /// buttons and the pins of the Quick access links.
    icon: HFONT,
    arrow: HFONT,
    pin: HFONT,
    /// For the statuses on the tree's icons.
    badge: HFONT,
    /// And at those of the arrows before the groups and in the address bar.
    group_arrow: HFONT,
    crumb_arrow: HFONT,
}

impl Fonts {
    fn new(scale: f32) -> Fonts {
        unsafe {
            // The same font Windows uses for message boxes (Segoe UI on current versions).
            let mut metrics: NONCLIENTMETRICSW = std::mem::zeroed();
            metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                &mut metrics as *mut _ as *mut _,
                0,
                dpi(scale),
            );
            let text = CreateFontIndirectW(&metrics.lfMessageFont);
            metrics.lfMessageFont.lfUnderline = 1;
            let underlined = CreateFontIndirectW(&metrics.lfMessageFont);
            metrics.lfMessageFont.lfUnderline = 0;
            metrics.lfMessageFont.lfWeight = FW_SEMIBOLD as i32;
            let heading = CreateFontIndirectW(&metrics.lfMessageFont);
            metrics.lfMessageFont.lfHeight = metrics.lfMessageFont.lfHeight * 4 / 3;
            let title = CreateFontIndirectW(&metrics.lfMessageFont);
            let dc = GetDC(null_mut());
            let old = SelectObject(dc, text);
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(dc, &mut tm);
            SelectObject(dc, old);
            ReleaseDC(null_mut(), dc);
            Fonts {
                text,
                underlined,
                heading,
                title,
                text_h: tm.tmHeight,
                icon: create_icon_font(DROP_ICON * scale, FW_NORMAL, CLEARTYPE_QUALITY),
                arrow: create_icon_font(DROP_ARROW * scale, FW_NORMAL, CLEARTYPE_QUALITY),
                // Bold, or the pin's needle comes out thinner than Explorer's.
                pin: create_icon_font(PIN_SIZE * scale, FW_BOLD, ANTIALIASED_QUALITY),
                badge: create_icon_font(BADGE_SIZE * scale, FW_NORMAL, ANTIALIASED_QUALITY),
                group_arrow: create_icon_font(GROUP_ARROW * scale, FW_NORMAL, CLEARTYPE_QUALITY),
                crumb_arrow: create_icon_font(CRUMB_GLYPH * scale, FW_NORMAL, CLEARTYPE_QUALITY),
            }
        }
    }

    /// Deletes the fonts, once nothing uses them.
    fn delete(self) {
        for font in [
            self.text,
            self.underlined,
            self.heading,
            self.title,
            self.icon,
            self.arrow,
            self.pin,
            self.badge,
            self.group_arrow,
            self.crumb_arrow,
        ] {
            unsafe { DeleteObject(font) };
        }
    }
}

struct App {
    main: HWND,
    /// The strip in the title bar, what is on it, and the one of `tabs` that is shown. All else here
    /// is about that one, or about the whole window.
    tab_bar: TabBar,
    tabs: RefCell<Vec<Tab>>,
    active_tab: Cell<usize>,
    /// Set while another tab is being shown.
    switching: Cell<bool>,
    /// Tabs from other windows, and where they go, until `WM_TAB_SENT` comes.
    sent_tabs: RefCell<Vec<(tabs::Sent, usize)>>,
    /// The address bar's edit box, shown only while a path is being typed. Otherwise the
    /// bar shows the path as clickable parts, drawn by the main window, as in Explorer.
    address: HWND,
    /// The edit box for a search, always shown, in a frame drawn by the main window.
    search_box: HWND,
    /// The search of the folder being shown, while its results are shown instead.
    search: RefCell<Option<Search>>,
    fonts: Cell<Fonts>,
    /// Which items in the list are underlined (see `set_clicks`).
    underline: Cell<Underline>,
    crumbs: RefCell<Vec<Crumb>>,
    /// The icon before them.
    crumbs_icon: Cell<CrumbsIcon>,
    crumb_boxes: RefCell<Vec<CrumbBox>>,
    /// How many of the first crumbs didn't fit and are behind "«".
    crumbs_hidden: Cell<usize>,
    crumb_hover: Cell<Option<CrumbPart>>,
    crumb_pressed: Cell<Option<CrumbPart>>,
    editing_address: Cell<bool>,
    /// Why the folder being shown couldn't be read, shown after the path.
    address_error: RefCell<String>,
    /// Set while the tree's selection is moved without showing that folder (see `go_to`).
    quiet_select: Cell<bool>,
    /// Set while a folder is selected in the tree that `can_open` has just looked at.
    looked_at: Cell<bool>,
    /// A folder that couldn't be opened and Windows' error, until `TIMER_UNREACHABLE` goes off.
    unreachable: RefCell<Option<(PathBuf, u32)>>,
    /// The item that `mark_item` highlights, or 0.
    marked_item: Cell<HTREEITEM>,
    /// Set while the app itself is moving the selection in the tree.
    selecting: Cell<bool>,
    tree: HWND,
    /// The contents pane, which holds `list` and `tiles`. It has the scroll bar of the Home page,
    /// where both are as tall as what is in them. Elsewhere `list` fills it, and scrolls itself.
    page: HWND,
    /// How far down the Home page is scrolled.
    home_scroll: Cell<i32>,
    /// What is left of turns of the mouse wheel that were too small to scroll it.
    home_wheel: Cell<i32>,
    list: HWND,
    /// The folders in Quick access: the pinned ones, and then those used
    /// often. They are in the tree, above This PC, and on the Home page.
    quick_links: RefCell<Vec<QuickLink>>,
    /// The Quick access folders on the Home page, as tiles: a virtual list with `quick_links`.
    /// Hidden elsewhere. The files under it are in `list`.
    tiles: HWND,
    /// An image list with no images, for the size of the tiles.
    tile_size: Cell<HIMAGELIST>,
    /// How far apart they are, across and down.
    tile_box: Cell<(i32, i32)>,
    /// Whether the Home page is in the content view, where the tiles are rows. Its other view is
    /// tiles.
    home_content: Cell<bool>,
    /// The recent files, the latest first, named by their full paths as search results are.
    recent: RefCell<Vec<Entry>>,
    /// The files that are favourites, named in the same way. Also known away from the Home page,
    /// for the right-click menu.
    favourites: RefCell<Vec<Entry>>,
    /// Whether both have been read yet.
    files_read: Cell<bool>,
    /// Whether they may have changed since, while nothing here showed them (see
    /// `WM_QUICK_CHANGED`).
    files_stale: Cell<bool>,
    /// Whether Windows has favourites.
    has_favourites: bool,
    /// Whether the window isn't on the screen yet. The first reading of the lists for the Home
    /// page is then still under way.
    opening: Cell<bool>,
    /// Which of them the Home page has under Quick access: the favourites, or the recent files.
    /// Ask `shows_favourites`, as there may be no choice.
    favourites_picked: Cell<bool>,
    /// The one of `HOME_BUTTONS` that the mouse is on.
    home_hover: Cell<Option<usize>>,
    /// Whether Quick access and the files on the Home page are closed.
    home_closed: Cell<[bool; 2]>,
    /// Whether the Folder Options dialog is open.
    options_open: Cell<bool>,
    /// Which kind of place the contents pane is set up for (see `set_page`).
    page_kind: Cell<Page>,
    /// How the other kinds of place looked when they were left, by `Page`.
    looks: [Cell<Look>; 5],
    /// With `Options::folder_views`, how the folder being shown looks, which is what is saved for
    /// it. Its columns and widths are then used, and not those of `Options`.
    look: Cell<Option<FolderLook>>,
    /// What is known of the drives in This PC, and of what is in Network and its computers.
    drives: RefCell<Vec<Drive>>,
    /// The computers and devices found in Network, also before it was last looked through again.
    neighbours: RefCell<Vec<Neighbour>>,
    /// The paths of those that were found since then.
    neighbours_seen: RefCell<Vec<String>>,
    /// Computers that weren't found, but gone to by name. They are only in the tree.
    visited: RefCell<Vec<String>>,
    /// The search for them that is going on.
    looking: RefCell<Option<Looking>>,
    /// Whether that is only to see if anything has changed, which isn't shown.
    looking_again: Cell<bool>,
    /// Whether the user asked for it with Refresh, and not by going to Network.
    refreshing: Cell<bool>,
    /// A process to show the menu of a device with, while there are any on the page.
    device_menu: RefCell<Option<Ready>>,
    /// The devices that it has made the menus of.
    device_menu_for: RefCell<Vec<PathBuf>>,
    /// The pane that had the focus when another window was last used.
    was_focused: Cell<HWND>,
    /// See `set_waiting`.
    waiting: Cell<bool>,
    /// Whether to open Network in the tree once there is something in it.
    network_opening: Cell<bool>,
    /// How Windows is set up for them, once that is known.
    sharing: Cell<Option<Sharing>>,
    /// The bar that says so if something is turned off, with its cross, and whether the user has
    /// closed it.
    notice: HWND,
    notice_close: HWND,
    notice_closed: Cell<bool>,
    /// Why network discovery couldn't be turned on, until there is a good moment to say so.
    sharing_error: Cell<u32>,
    drive_readings: RefCell<Vec<DriveReading>>,
    /// What was read of drives and isn't shown yet.
    drives_read: RefCell<Vec<Drive>>,
    /// The shell's change notifications for Quick access, 0 while they aren't shown.
    quick_watch: Cell<u32>,
    /// Pixels per 96 DPI unit, for sizing. It is that of the monitor the window is on, and
    /// changes with it (see `rescale`).
    scale: Cell<f32>,
    /// Where the user put the splitter. `split` is where it is.
    split_x: Cell<i32>,
    /// How wide the user made the details pane. `details_width` is how wide it is.
    details_w: Cell<i32>,
    details: DetailsPane,
    /// The name of the place being shown, as the title bar has it.
    place_name: RefCell<String>,
    /// The one being dragged.
    dragging: Cell<Option<Splitter>>,
    folder_icon: i32,
    folder_open_icon: i32,
    /// The image list of the list and the tree: system icons at the
    /// size for `scale`, centred in images as tall as a row of the list, so that its rows come
    /// out taller and the icons line up with the text.
    row_icons: Cell<HIMAGELIST>,
    /// System image list index -> index in `row_icons`.
    row_icon_index: RefCell<HashMap<i32, i32>>,
    /// How the contents pane shows its items.
    view: Cell<View>,
    /// An image list with a size but no images. In the views with pictures, the list makes
    /// room for its icons by this, and we draw the pictures there. Null in the other views.
    blank_icons: Cell<HIMAGELIST>,
    pictures: Pictures,
    /// OneDrive and the like. Those that Explorer has in its navigation pane are under Home in the
    /// tree.
    clouds: RefCell<Vec<Cloud>>,
    /// Whether the folder being shown is in one, and so has the Status column.
    in_cloud: Cell<bool>,
    statuses: Statuses,
    /// How wide the columns of the list and small icons views were last made.
    name_width: Cell<i32>,
    /// Where the box for typing a new name goes, in the tiles and content views.
    rename_box: Cell<RECT>,
    /// Turns of the mouse wheel, with Ctrl held, that don't yet add up to a step.
    wheel: Cell<i32>,
    /// The folder shown on the right, or whose search results are.
    current: RefCell<PathBuf>,
    /// What the contents pane shows, in order.
    entries: RefCell<Vec<Entry>>,
    /// The rest of the folder's items, which the column filters leave out.
    filtered_out: RefCell<Vec<Entry>>,
    /// The choices ticked in the column filters, for the folder being shown only.
    filters: RefCell<Filters>,
    /// The open list of a column's filter choices (null if none), its column and choices.
    filter_popup: Cell<HWND>,
    filter_column: Cell<Column>,
    filter_choices: RefCell<Vec<Group>>,
    /// When that list was last closed.
    filter_closed: Cell<Option<Instant>>,
    kinds: RefCell<Vec<Kind>>,
    /// The size and program that `terminal_icon` is for.
    terminal_icon_for: RefCell<(i32, String)>,
    /// What `App::terminal_icon` found last.
    terminal_icon: RefCell<Option<Vec<u32>>>,
    kind_by_ext: RefCell<HashMap<String, u32>>,
    /// Icons of items that have their own (see `App::own_icon`) in the folder being
    /// shown, by name, looked up as their rows are first drawn.
    file_icons: RefCell<HashMap<String, i32>>,
    /// The column the contents pane is sorted by, and whether it is ascending.
    sort: Cell<(Column, bool)>,
    /// The column it is grouped by, if any, and whether the groups are in ascending order.
    group_by: Cell<Option<(Column, bool)>>,
    groups: Groups,
    /// Set while the mouse button is held down after a click on a group's heading.
    heading_click: Cell<Option<HeadingClick>>,
    /// The Back/Forward/Up/Refresh buttons.
    toolbar: HWND,
    options: Cell<Options>,
    /// Sent by every window of the app when it saves the options.
    options_message: u32,
    /// The Cut/Copy/Paste/Rename/Delete, Sort, View and See more buttons, under the address bar.
    command_bar: HWND,
    /// The Details button, at the right of the same row.
    details_bar: HWND,
    /// The status bar along the bottom: item count and selection.
    status: HWND,
    status_pending: Cell<bool>,
    status_h: Cell<i32>,
    /// Where to go back and forward to, most recent last.
    back: RefCell<Vec<Place>>,
    forward: RefCell<Vec<Place>>,
    /// Set while Back or Forward is moving the selection, so that move isn't itself recorded.
    moving_through_history: Cell<bool>,
    /// File operations that can be undone, or done again.
    history: RefCell<History<UndoAction>>,
    /// Items cut to the clipboard and not yet pasted: shown with faded icons, as in Explorer.
    cut: RefCell<Vec<PathBuf>>,
    /// Drag and drop: the picture of the items being dragged over us, the files they are,
    /// the folder highlighted as the drop target (list index or tree item), the tree item the
    /// mouse has rested on (to open it), and when the pane last scrolled during a drag.
    drop_image: dnd::DropImage,
    /// Whether the drag is with the right mouse button, which ends in a menu.
    drop_right: Cell<bool>,
    /// Whether what is dragged are all folders, once that was needed.
    drop_folders: Cell<Option<bool>>,
    /// See `set_pin_mark`.
    pin_mark: Cell<bool>,
    drop_files: RefCell<Vec<PathBuf>>,
    /// The data being dragged over us (valid from DragEnter to DragLeave or Drop), and the
    /// "Move to ..." text last put under its picture.
    drop_data: Cell<*mut std::ffi::c_void>,
    drop_text: RefCell<(DropAction, PathBuf)>,
    drop_insert: RefCell<String>,
    drop_highlight: Cell<(HWND, isize)>,
    drop_hover: Cell<(HTREEITEM, Option<Instant>)>,
    drop_scrolled: Cell<Option<Instant>>,
    /// Items dragged out of this window, checked again shortly after the drag in case the
    /// app they were dropped on moves them in the background.
    dragged_out: RefCell<Vec<PathBuf>>,
    /// "Open with" on the right-click menu, while that is open: it is sent the menu's messages.
    open_with: RefCell<Option<Rc<OpenWith>>>,
    /// The New menu, while it or the right-click menu is open: it is sent the menu's messages.
    new_menu: RefCell<Option<Rc<NewMenu>>>,
    /// Whether "Show more options" is open, which is a menu of another process.
    classic_menu_open: Cell<bool>,
    /// The pictures that `space_menu` made for the menu that was open last.
    menu_pictures: RefCell<Vec<HBITMAP>>,
    /// What was last made from it, until the window shows it, and whether to ask for its name.
    new_item: RefCell<Option<(PathBuf, bool)>>,
    /// The folder whose menu in the navigation pane was last used, which can have made something.
    new_in: RefCell<Option<PathBuf>>,
    /// Windows' commands for each drive, by its root, as last seen. It takes a while to find out.
    drive_commands: RefCell<HashMap<String, Vec<DriveCommand>>>,
    /// The shell's change notifications for the folder being shown and the one holding it
    /// (0 if there are none).
    watches: Cell<[u32; 2]>,
    /// The folders whose branches in the navigation pane have been read (see `watch_branches`).
    branch_watches: RefCell<Vec<BranchWatch>>,
    /// Set while `WM_WATCH_BRANCHES` is on its way.
    watching_branches: Cell<bool>,
    /// The folders whose branches are to be read again when `TIMER_BRANCHES_CHANGED` goes off.
    changed_branches: RefCell<Vec<PathBuf>>,
    /// What `App::last_change` had for the folder being shown when it was last read.
    shown_change: Cell<Option<i64>>,
    /// How many times `TIMER_LOOK_AGAIN` is still to go off.
    looks_left: Cell<u32>,
    /// Set while `TIMER_FOLDER_CHANGED` is running.
    update_waiting: Cell<bool>,
    /// Set when the folder being shown must be re-read, not just checked to still exist.
    contents_changed: Cell<bool>,
    /// How long the last automatic re-read of the folder took.
    read_time: Cell<Duration>,
}

thread_local! {
    static APP: OnceCell<App> = const { OnceCell::new() };
}

// ---- Small helpers ----

/// Copies `text` into a buffer a control gave us, always leaving it null-terminated.
unsafe fn write_text(dst: *mut u16, cap: i32, text: &str) {
    if dst.is_null() || cap <= 0 {
        return;
    }
    let buf = unsafe { std::slice::from_raw_parts_mut(dst, cap as usize) };
    let mut n = 0;
    for unit in text.encode_utf16().take(buf.len() - 1) {
        buf[n] = unit;
        n += 1;
    }
    buf[n] = 0;
}

/// The text of an edit box.
fn window_text(hwnd: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide(&buf)
    }
}

/// Whether Ctrl is held for a shortcut. Not when Alt is too, as that is also what AltGr looks
/// like, which types letters: é with E on a British keyboard, say.
fn ctrl_held() -> bool {
    unsafe { GetKeyState(VK_CONTROL.into()) < 0 && GetKeyState(VK_MENU.into()) >= 0 }
}

fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, wparam, lparam) }
}

/// Asks the shell for an item's icon (in the system image list) and display/type name.
fn shell_info(path: &[u16], attributes: u32, flags: SHGFI_FLAGS) -> SHFILEINFOW {
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    unsafe {
        SHGetFileInfoW(
            path.as_ptr(),
            attributes,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            flags | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        )
    };
    info
}

/// One of Windows' own icons, in the system image list.
pub fn stock_icon(id: SHSTOCKICONID) -> Option<i32> {
    let mut info: SHSTOCKICONINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
    let flags = SHGSI_SYSICONINDEX | SHGSI_SMALLICON;
    let found = unsafe { SHGetStockIconInfo(id, flags, &mut info) } >= 0;
    found.then_some(info.iSysImageIndex)
}

/// A FILETIME as a date and time in the user's local time zone.
fn local_time(ticks: u64) -> Option<SYSTEMTIME> {
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        (FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) != 0)
            .then_some(local)
    }
}

/// The local day a FILETIME falls on, counted from 1 January 1601.
fn local_day(ticks: u64) -> Option<i64> {
    filter::day_of(&local_time(ticks)?)
}

/// The day the user's weeks start on, where 0 is Monday.
fn first_weekday() -> i64 {
    let mut day = 0u32;
    unsafe {
        GetLocaleInfoEx(
            null(),
            LOCALE_IFIRSTDAYOFWEEK | LOCALE_RETURN_NUMBER,
            &mut day as *mut u32 as *mut u16,
            (size_of::<u32>() / size_of::<u16>()) as i32,
        )
    };
    i64::from(day)
}

/// Formats a FILETIME in the user's local time zone and short date/time format.
unsafe fn write_filetime(dst: *mut u16, cap: i32, ticks: u64) {
    if ticks == 0 || dst.is_null() || cap < 2 {
        return unsafe { write_text(dst, cap, "") };
    }
    let Some(local) = local_time(ticks) else {
        return unsafe { write_text(dst, cap, "") };
    };
    unsafe {
        // GetDateFormatEx's count includes the terminating null.
        let written = GetDateFormatEx(null(), DATE_SHORTDATE, &local, null(), dst, cap, null());
        if written <= 0 || written + 1 >= cap {
            return;
        }
        let space = dst.add(written as usize - 1);
        *space = u16::from(b' ');
        GetTimeFormatEx(
            null(),
            TIME_NOSECONDS,
            &local,
            null(),
            space.add(1),
            cap - written,
        );
    }
}

/// The same, as a text. Empty if it isn't known.
fn date_text(ticks: u64) -> String {
    let mut text = [0u16; 80];
    unsafe { write_filetime(text.as_mut_ptr(), text.len() as i32, ticks) };
    fs_model::without_direction_marks(&from_wide(&text))
}

// ---- Tree items ----

/// Text and lParam of a tree item. Drives keep their letter in lParam; folders keep whether
/// they are hidden (1 or 0).
fn tree_item(tree: HWND, item: HTREEITEM) -> (String, isize) {
    let mut buf = [0u16; 520];
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_TEXT | TVIF_PARAM;
    tv.hItem = item;
    tv.pszText = buf.as_mut_ptr();
    tv.cchTextMax = buf.len() as i32;
    send(tree, TVM_GETITEMW, 0, &mut tv as *mut _ as isize);
    (from_wide(&buf), tv.lParam)
}

/// The index of an item's icon in the tree's image list.
fn tree_icon(tree: HWND, item: HTREEITEM) -> i32 {
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_IMAGE;
    tv.hItem = item;
    send(tree, TVM_GETITEMW, 0, &mut tv as *mut _ as isize);
    tv.iImage
}

fn tree_next(tree: HWND, flag: u32, item: HTREEITEM) -> HTREEITEM {
    send(tree, TVM_GETNEXTITEM, flag as usize, item)
}

/// Where a tree item is, or only its text. None if the branch it is in is closed.
fn tree_item_rect(tree: HWND, item: HTREEITEM, text_only: bool) -> Option<RECT> {
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    let to = &raw mut rect;
    // It takes the item in the RECT it fills, which needn't be aligned for one.
    unsafe { to.cast::<HTREEITEM>().write_unaligned(item) };
    (send(tree, TVM_GETITEMRECT, text_only as usize, to as isize) != 0).then_some(rect)
}

fn tree_insert(
    tree: HWND,
    parent: HTREEITEM,
    after: HTREEITEM,
    text: &str,
    icon: i32,
    open_icon: i32,
    param: isize,
) -> HTREEITEM {
    let mut text = wide(text);
    let mut ins: TVINSERTSTRUCTW = unsafe { std::mem::zeroed() };
    ins.hParent = parent;
    ins.hInsertAfter = after;
    ins.Anonymous.item = TVITEMW {
        mask: TVIF_TEXT | TVIF_PARAM | TVIF_CHILDREN | TVIF_IMAGE | TVIF_SELECTEDIMAGE,
        hItem: 0,
        state: 0,
        stateMask: 0,
        pszText: text.as_mut_ptr(),
        cchTextMax: 0,
        iImage: icon,
        iSelectedImage: open_icon,
        // Assume there are subfolders until the branch is opened, as Explorer does.
        cChildren: 1,
        lParam: param,
    };
    send(tree, TVM_INSERTITEMW, 0, &ins as *const _ as isize)
}

/// Whether a tree item's branch is open.
fn tree_is_open(tree: HWND, item: HTREEITEM) -> bool {
    let mask = TVIS_EXPANDED;
    let state = send(tree, TVM_GETITEMSTATE, item as usize, mask as isize);
    state as u32 & mask != 0
}

/// Whether the lParam of an outermost tree item is that of a cloud.
fn is_cloud(param: isize) -> bool {
    NETWORK_ROOT < param && param <= CLOUD_LINK
}

/// Draws a tree item faded (cut or hidden) or normally.
fn tree_set_faded(tree: HWND, item: HTREEITEM, faded: bool) {
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_STATE;
    tv.hItem = item;
    tv.stateMask = TVIS_CUT;
    tv.state = if faded { TVIS_CUT } else { 0 };
    send(tree, TVM_SETITEMW, 0, &tv as *const _ as isize);
}

fn tree_has_children(tree: HWND, item: HTREEITEM) -> bool {
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_CHILDREN;
    tv.hItem = item;
    send(tree, TVM_GETITEMW, 0, &raw mut tv as isize);
    tv.cChildren as i32 != 0
}

fn tree_set_text(tree: HWND, item: HTREEITEM, text: &str) {
    let mut text = wide(text);
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_TEXT;
    tv.hItem = item;
    tv.pszText = text.as_mut_ptr();
    send(tree, TVM_SETITEMW, 0, &tv as *const _ as isize);
}

fn tree_set_has_children(tree: HWND, item: HTREEITEM, has: bool) {
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_CHILDREN;
    tv.hItem = item;
    tv.cChildren = has as i32;
    send(tree, TVM_SETITEMW, 0, &tv as *const _ as isize);
}

impl App {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale.get()).round() as i32
    }

    /// The height of a row in the tree, in pixels.
    fn tree_row(&self) -> i32 {
        self.px(if self.options.get().explorer.compact {
            TREE_ROW_COMPACT
        } else {
            TREE_ROW
        })
    }

    /// The height of a row in the list, in pixels, in the views with small icons.
    fn list_row(&self) -> i32 {
        self.px(if self.options.get().explorer.compact {
            LIST_ROW_COMPACT
        } else {
            LIST_ROW
        })
    }

    /// The size of the small icons, in pixels.
    fn icon_size(&self) -> i32 {
        self.px(16.0)
    }

    /// Makes the rows of both panes as tall as the options say, with icons to match. The list
    /// has to be set up again after this (see `show_view`).
    fn size_rows(&self) {
        // The list sizes its rows to fit its icons, so the images are a pixel less than a row
        // tall, with an icon centred in each (added as each file type is first seen).
        let size = self.icon_size();
        let height = size.max(self.list_row() - 1);
        let icons = unsafe { ImageList_Create(size, height, ILC_COLOR32 | ILC_MASK, 8, 8) };
        // Items refer to the icons by index, so they are added in the order they had.
        let index = self.row_icon_index.borrow().clone();
        let mut used = vec![None; index.len()];
        for (system, row) in index {
            // -1 is one that couldn't be added.
            if let Some(place) = usize::try_from(row).ok().and_then(|row| used.get_mut(row)) {
                *place = Some(system);
            }
        }
        for system in used.into_iter().flatten() {
            unsafe { add_system_icon(system, size, icons) };
        }
        send(self.tree, TVM_SETIMAGELIST, TVSIL_NORMAL as usize, icons);
        send(self.tree, TVM_SETITEMHEIGHT, self.tree_row() as usize, 0);
        // What the tree works out for itself at first, but doesn't always when the icons
        // get smaller.
        send(self.tree, TVM_SETINDENT, size as usize + 3, 0);
        send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, icons);
        self.size_tiles();
        let old = self.row_icons.replace(icons);
        self.details.set_style(self.details_style());
        if old != 0 {
            unsafe { ImageList_Destroy(old) };
        }
    }

    /// How far apart the tiles of the Home page are, across and down. In the content view they
    /// are rows, as wide as there is room for.
    fn tile_spacing(&self, width: i32) -> (i32, i32) {
        if self.home_content.get() {
            (width.max(self.px(100.0)), self.list_row())
        } else {
            (self.px(HOME_TILE.0), self.px(HOME_TILE.1))
        }
    }

    /// Tells the list of tiles how big they are, if the Home page is shown and that changed.
    fn size_tiles(&self) {
        let Some(place) = self.home_parts().map(|parts| parts.tiles) else {
            return;
        };
        let (w, h) = self.tile_spacing(place.right - place.left);
        if self.tile_box.replace((w, h)) == (w, h) {
            return;
        }
        // The list adds a little to an item's height.
        let gap = self.px(if self.home_content.get() { 2.0 } else { 4.0 });
        let tile = unsafe { ImageList_Create(w - self.px(4.0), h - gap, ILC_COLOR, 0, 1) };
        send(self.tiles, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, tile);
        send(self.tiles, LVM_SETICONSPACING, 0, (h << 16 | w) as isize);
        let old = self.tile_size.replace(tile);
        if old != 0 {
            unsafe { ImageList_Destroy(old) };
        }
        // Has it place them again.
        let count = self.quick_links.borrow().len();
        send(self.tiles, LVM_SETITEMCOUNT, count, 0);
    }

    /// Changes the size of everything in the window, because it moved to a monitor with
    /// another scaling or the scaling was changed. `place` is where Windows wants the window.
    fn rescale(&self, scale: f32, place: RECT) {
        self.close_filter();
        // A name being typed has a box in the old size.
        send(self.list, LVM_CANCELEDITLABEL, 0, 0);
        send(self.tree, TVM_ENDEDITLABELNOW, 1, 0);
        let old_scale = self.scale.replace(scale);
        let split = self.split_x.get() as f32 * scale / old_scale;
        self.split_x.set(split.round() as i32);
        let details = self.details_w.get() as f32 * scale / old_scale;
        self.details_w.set(details.round() as i32);
        let scrolled = self.home_scroll.get() as f32 * scale / old_scale;
        self.home_scroll.set(scrolled.round() as i32);
        // They are made at the size they are shown at.
        self.pictures.clear();

        let fonts = Fonts::new(scale);
        let old_fonts = self.fonts.replace(fonts);
        for control in [
            self.address,
            self.search_box,
            self.status,
            self.tree,
            self.list,
            self.tiles,
        ] {
            send(control, WM_SETFONT, fonts.text as usize, 1);
        }
        self.set_up_toolbars();
        self.tab_bar.set_style(App::tab_bar_style(fonts, scale));
        extend_frame(self.main, scale);

        // The details pane gets its fonts here too.
        self.keep_place(|| {
            self.size_rows();
            self.show_view();
        });
        old_fonts.delete();
        unsafe {
            SetWindowPos(
                self.main,
                null_mut(),
                place.left,
                place.top,
                place.right - place.left,
                place.bottom - place.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        // Moving the window only does this if its size changed.
        self.layout();
        let selected = self.selected_tree_item();
        if selected != 0 {
            send(self.tree, TVM_ENSUREVISIBLE, 0, selected);
        }
    }

    /// Gives both toolbars the font of their icons, and their buttons the right sizes, which a
    /// toolbar changes when it is given a font.
    fn set_up_toolbars(&self) {
        let (fonts, scale) = (self.fonts.get(), self.scale.get());
        for (toolbar, width) in [
            (self.toolbar, BUTTON_WIDTH),
            (self.command_bar, COMMAND_WIDTH),
            (self.details_bar, COMMAND_WIDTH),
        ] {
            send(toolbar, WM_SETFONT, fonts.icon as usize, 1);
            size_buttons(toolbar, width, scale);
        }
        size_drop_buttons(self.command_bar, fonts.text, scale);
        // Its width depends on theirs.
        self.fit_command_bar();
    }

    fn details_style(&self) -> details_pane::Style {
        let fonts = self.fonts.get();
        details_pane::Style {
            scale: self.scale.get(),
            text: fonts.text,
            heading: fonts.heading,
            title: fonts.title,
            icon: fonts.icon,
        }
    }

    // ---- Layout and splitter ----

    fn layout(&self) {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let w = rc.right;
        self.place_tabs(w);
        let pad = self.px(6.0);
        let gap = self.px(SPLITTER_WIDTH);
        let bar_h = self.px(BAR_HEIGHT);
        let buttons_w = 4 * self.px(BUTTON_WIDTH);
        let top = self.panes_top();
        // Let the status bar size and place itself along the bottom, then fit above it.
        let mut status_rc: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            SendMessageW(self.status, WM_SIZE, 0, 0);
            GetWindowRect(self.status, &mut status_rc);
        }
        let status_bar = self.options.get().explorer.status_bar;
        unsafe { ShowWindow(self.status, if status_bar { SW_SHOWNA } else { SW_HIDE }) };
        self.status_h.set(if status_bar {
            status_rc.bottom - status_rc.top
        } else {
            0
        });
        let bottom = self.panes_bottom();
        let split = self.split();
        unsafe {
            MoveWindow(
                self.toolbar,
                pad,
                self.strip_height() + pad,
                buttons_w,
                bar_h,
                1,
            );
            self.fit_command_bar();
            // A single-line edit box always draws its text at the top, so the edit has no
            // border of its own and is exactly one line tall, centred in a box we draw.
            let address_box = self.address_box();
            let text_x = address_box.left + self.px(8.0);
            MoveWindow(
                self.address,
                text_x,
                address_box.top
                    + (address_box.bottom - address_box.top - self.fonts.get().text_h) / 2,
                (address_box.right - self.px(8.0) - text_x).max(0),
                self.fonts.get().text_h,
                1,
            );
            let search_frame = self.search_frame();
            let text_x = search_frame.left + self.px(8.0);
            MoveWindow(
                self.search_box,
                text_x,
                search_frame.top
                    + (search_frame.bottom - search_frame.top - self.fonts.get().text_h) / 2,
                (search_frame.right - self.px(SEARCH_BUTTON) - text_x).max(0),
                self.fonts.get().text_h,
                1,
            );
            // While the navigation pane is hidden it keeps its size, and so its scroll position.
            let navigation = self.options.get().navigation_pane;
            ShowWindow(self.tree, if navigation { SW_SHOWNA } else { SW_HIDE });
            // With some space above Home.
            let tree_top = top + gap;
            MoveWindow(self.tree, 0, tree_top, split, (bottom - tree_top).max(0), 1);
            // The pins move with the right-hand edge.
            self.rows_changed();
            let list_x = if navigation { split + gap } else { 0 };
            let details = self.options.get().details_pane;
            let details_w = self.details_width();
            let list_w = (w - list_x - if details { gap + details_w } else { 0 }).max(0);
            if self.view.get() == View::Content {
                // Narrowed first, or the list would add a scroll bar for the part of its
                // rows that no longer fits. They are made to fit once it has its new size.
                let row_w = send(self.list, LVM_GETCOLUMNWIDTH, 0, 0) as i32;
                let fits =
                    (list_w - GetSystemMetricsForDpi(SM_CXVSCROLL, dpi(self.scale.get()))).max(0);
                send(self.list, LVM_SETCOLUMNWIDTH, 0, row_w.min(fits) as isize);
            }
            self.place_notice(w);
            let height = (bottom - top).max(0);
            MoveWindow(self.page, list_x, top, list_w, height, 1);
            let pane = self.details.window;
            if details {
                MoveWindow(pane, w - details_w, top, details_w, height, 1);
            }
            ShowWindow(pane, if details { SW_SHOWNA } else { SW_HIDE });
            self.size_tiles();
            self.fill_page();
            // Two parts, as in Explorer: the item count, then the selection.
            let parts = [self.px(170.0), -1];
            SendMessageW(
                self.status,
                SB_SETPARTS,
                parts.len(),
                parts.as_ptr() as isize,
            );
            InvalidateRect(self.main, null(), 1);
        }
    }

    /// Puts the lists where they go in the contents pane, and gives it a scroll bar if it is
    /// showing the Home page and that doesn't fit.
    fn fill_page(&self) {
        let home = self.home_parts();
        let (width, height) = self.page_size();
        let most = home.as_ref().map_or(0, |home| home.height - height);
        let scrolled = self.home_scroll.get().min(most).max(0);
        self.home_scroll.set(scrolled);
        let bar = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: home.as_ref().map_or(0, |home| home.height - 1),
            nPage: height.max(1) as u32,
            nPos: scrolled,
            nTrackPos: 0,
        };
        unsafe { SetScrollInfo(self.page, SB_VERT, &bar, 1) };
        let (tiles, list) = match &home {
            Some(home) => (home.tiles, home.files),
            None => (
                RECT::default(),
                RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
            ),
        };
        let mut client: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.list, &mut client) };
        if list.right - list.left < client.right {
            // Before the list gets narrower, or it would add a scroll bar for the part of its
            // columns that no longer fits.
            self.fit_files();
        }
        for (pane, place) in [(self.tiles, tiles), (self.list, list)] {
            let shown = place.bottom > place.top || home.is_none() && pane == self.list;
            unsafe {
                if !shown && GetFocus() == pane {
                    // Don't leave the keyboard in something that is about to be hidden.
                    SetFocus(if home.is_some() { self.tree } else { self.list });
                }
                let (w, h) = (place.right - place.left, place.bottom - place.top);
                if shown {
                    MoveWindow(pane, place.left, place.top - scrolled, w, h, 1);
                }
                ShowWindow(pane, if shown { SW_SHOWNA } else { SW_HIDE });
            }
        }
        unsafe { InvalidateRect(self.page, null(), 1) };
    }

    /// How big the contents pane is, with the scroll bar that the Home page can have.
    fn page_size(&self) -> (i32, i32) {
        let mut place: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(self.page, &mut place) };
        (place.right - place.left, place.bottom - place.top)
    }

    /// Makes the toolbar as wide as its buttons.
    fn fit_command_bar(&self) {
        unsafe {
            MoveWindow(
                self.command_bar,
                self.px(6.0),
                self.address_bottom(),
                // See more is the last button.
                self.command_rect(CMD_MORE).right,
                self.px(BAR_HEIGHT),
                1,
            )
        };
        self.place_details_button();
    }

    /// Puts the Details button at the right-hand end of the row, without its word if there isn't
    /// room for that.
    fn place_details_button(&self) {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let end = rc.right - self.px(6.0);
        let start = self.px(6.0) + self.command_rect(CMD_MORE).right;
        let full = word_button_width(DETAILS_TEXT, self.fonts.get().text, self.scale.get());
        let width = if start + full <= end {
            full
        } else {
            self.px(COMMAND_WIDTH)
        };
        set_button_width(self.details_bar, CMD_DETAILS, width);
        let (left, top) = ((end - width).max(start), self.address_bottom());
        unsafe { MoveWindow(self.details_bar, left, top, width, self.px(BAR_HEIGHT), 1) };
    }

    /// Where the two panes end, above the status bar.
    fn panes_bottom(&self) -> i32 {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        rc.bottom - self.status_h.get()
    }

    /// The address box, in the main window's client coordinates.
    fn address_box(&self) -> RECT {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let pad = self.px(6.0);
        let left = pad + 4 * self.px(BUTTON_WIDTH) + pad;
        let height = self.px(ADDRESS_HEIGHT);
        let top = self.strip_height() + pad + (self.px(BAR_HEIGHT) - height) / 2;
        let search_width = self.px(SEARCH_WIDTH).min(rc.right / 3);
        RECT {
            left,
            top,
            right: (rc.right - pad - search_width - pad).max(left),
            bottom: top + height,
        }
    }

    /// The frame of the search box, to the right of the address box.
    fn search_frame(&self) -> RECT {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let address_box = self.address_box();
        let left = address_box.right + self.px(6.0);
        RECT {
            left,
            right: (rc.right - self.px(6.0)).max(left),
            ..address_box
        }
    }

    /// Where the row with the navigation buttons and address bar ends.
    fn address_bottom(&self) -> i32 {
        self.strip_height() + self.px(6.0) + self.px(BAR_HEIGHT) + self.px(6.0)
    }

    /// Where the two panes start, below the address bar, the toolbar and the bar above Network.
    fn panes_top(&self) -> i32 {
        self.address_bottom() + self.px(BAR_HEIGHT) + self.px(6.0) + self.notice_height()
    }

    /// Where the splitter is: where the user put it, or as near as fits in the window. That
    /// doesn't change `split_x`, so it goes back when a small or minimized window grows.
    fn split(&self) -> i32 {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let least = self.px(LEAST_NAVIGATION);
        let details = if self.options.get().details_pane {
            self.px(SPLITTER_WIDTH) + self.px(LEAST_DETAILS)
        } else {
            0
        };
        let most = (rc.right - details - self.px(LEAST_LIST)).max(least);
        self.split_x.get().clamp(least, most)
    }

    /// How wide the details pane is while it is shown, in the same way.
    fn details_width(&self) -> i32 {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let gap = self.px(SPLITTER_WIDTH);
        let navigation = if self.options.get().navigation_pane {
            self.split() + gap
        } else {
            0
        };
        let others = navigation + self.px(LEAST_LIST) + gap;
        let least = self.px(LEAST_DETAILS);
        fs_model::details_width(self.details_w.get(), least, rc.right, others)
    }

    /// The splitters that are shown, and where each starts.
    fn splitters(&self) -> impl Iterator<Item = (Splitter, i32)> {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        let options = self.options.get();
        let details = rc.right - self.details_width() - self.px(SPLITTER_WIDTH);
        [
            (options.navigation_pane).then(|| (Splitter::Navigation, self.split())),
            (options.details_pane).then_some((Splitter::Details, details)),
        ]
        .into_iter()
        .flatten()
    }

    /// The splitter that a point is on (they only run beside the panes).
    fn splitter_at(&self, x: i32, y: i32) -> Option<Splitter> {
        if y < self.panes_top() {
            return None;
        }
        let width = self.px(SPLITTER_WIDTH);
        self.splitters()
            .find(|&(_, start)| x >= start && x < start + width)
            .map(|(splitter, _)| splitter)
    }

    /// The mouse was moved to `x` with a splitter held.
    fn drag_splitter(&self, splitter: Splitter, x: i32) {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.main, &mut rc) };
        match splitter {
            Splitter::Navigation => self.split_x.set(x),
            Splitter::Details => (self.details_w).set(rc.right - x - self.px(SPLITTER_WIDTH)),
        }
        self.layout();
    }

    /// Draws the splitters: a light grey bar with a darker line down the middle, so they stand
    /// out against the white panes.
    fn paint(&self, hwnd: HWND) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            self.paint_strip(dc, rc.right);
            let top = self.panes_top();
            let line_w = self.px(1.0).max(1);
            for (_, start) in self.splitters() {
                let bar = RECT {
                    left: start,
                    top,
                    right: start + self.px(SPLITTER_WIDTH),
                    bottom: self.panes_bottom(),
                };
                FillRect(dc, &bar, GetSysColorBrush(COLOR_3DFACE));
                let mid = (bar.left + bar.right) / 2 - line_w / 2;
                let line = RECT {
                    left: mid,
                    right: mid + line_w,
                    ..bar
                };
                FillRect(dc, &line, GetSysColorBrush(COLOR_3DSHADOW));
            }
            // A thin line between the toolbar and the panes, as in Explorer.
            let edge = RECT {
                left: 0,
                top: top - line_w,
                right: rc.right,
                bottom: top,
            };
            FillRect(dc, &edge, GetSysColorBrush(COLOR_3DLIGHT));
            // The address and search boxes: a thin grey border around white.
            for frame in [self.address_box(), self.search_frame()] {
                FillRect(dc, &frame, GetSysColorBrush(COLOR_3DSHADOW));
                let inner = RECT {
                    left: frame.left + 1,
                    top: frame.top + 1,
                    right: frame.right - 1,
                    bottom: frame.bottom - 1,
                };
                FillRect(dc, &inner, GetSysColorBrush(COLOR_WINDOW));
            }
            self.paint_search_button(dc);
            if !self.editing_address.get() {
                self.paint_crumbs(dc);
            }
            EndPaint(hwnd, &ps);
        }
    }

    // ---- Search ----

    fn searching(&self) -> bool {
        self.search.borrow().is_some()
    }

    /// Whether the list has items from different folders, which are named by their full paths:
    /// search results, or the files on the Home page.
    fn gathered(&self) -> bool {
        self.searching() || self.at_home()
    }

    /// The columns the details view shows now.
    fn columns(&self) -> Columns {
        self.columns_of(self.options.get())
    }

    /// The same, if the options were these.
    fn columns_of(&self, options: Options) -> Columns {
        match self.page_kind.get() {
            Page::Network => return Columns::for_network(),
            Page::Server => return Columns::for_server(),
            _ => {}
        }
        if self.at_home() {
            Columns::for_home()
        } else if self.showing_drives() {
            options.drive_columns
        } else {
            let own = self.look.get().map(|look| look.columns);
            own.unwrap_or(options.columns)
                .for_page(self.searching(), self.in_cloud.get())
        }
    }

    /// Whether the place being shown always has the same columns, whose widths aren't saved.
    fn has_fixed_columns(&self) -> bool {
        let page = self.page_kind.get();
        matches!(page, Page::Home | Page::Network | Page::Server)
    }

    /// What a column is called in the place being shown.
    fn title_of(&self, column: Column) -> &'static str {
        match (column, self.page_kind.get()) {
            (Column::Folder, Page::Home) => "File location",
            (Column::Type, Page::Network) => "Category",
            _ => column.title(),
        }
    }

    /// How wide the options have the columns shown now.
    fn widths_of(&self, options: Options) -> Widths {
        if self.showing_drives() {
            options.drive_widths
        } else if self.showing_network() {
            Widths::default()
        } else {
            let own = self.look.get().map(|look| look.widths);
            own.unwrap_or(options.widths)
        }
    }

    /// The columns to choose from in the place being shown.
    fn column_choices(&self) -> &'static [Column] {
        match self.showing_drives() {
            true => &Column::FOR_DRIVES,
            // Without Folder path, which isn't a choice.
            false => Column::choices(false),
        }
    }

    /// Shows the Choose Details dialog, and does what is picked in it.
    fn choose_details(&self) {
        let focus = unsafe { GetFocus() };
        // It starts with the widths as they are now.
        self.save_column_widths();
        let mut options = self.options.get();
        self.options_open.set(true);
        let picked = details::choose(
            self.main,
            self.columns(),
            self.column_choices(),
            self.widths_of(options),
            self.scale.get(),
        );
        self.options_open.set(false);
        unsafe { SetFocus(focus) };
        let Some((columns, widths)) = picked else {
            return;
        };
        if self.showing_drives() {
            (options.drive_columns, options.drive_widths) = (columns, widths);
        } else if self.look.get().is_some() {
            self.change_columns(columns, widths);
            return;
        } else {
            (options.columns, options.widths) = (columns, widths);
        }
        self.change_options(options);
    }

    /// Picks which columns to show in places like this one, and saves that.
    fn pick_columns(&self, columns: Columns) {
        let mut options = self.options.get();
        if self.showing_drives() {
            options.drive_columns = columns;
        } else if let Some(look) = self.look.get() {
            self.change_columns(columns, look.widths);
            return;
        } else {
            options.columns = columns;
        }
        self.change_options(options);
    }

    /// Gives the folder being shown, which has columns of its own, other ones, and saves that.
    fn change_columns(&self, columns: Columns, widths: Widths) {
        let Some(look) = self.look.get() else {
            return;
        };
        let (old, old_widths) = (self.columns(), look.widths);
        self.set_look(FolderLook {
            columns,
            widths,
            ..look
        });
        if self.view.get() == View::Details {
            self.update_columns(old, old_widths);
        } else {
            self.columns_changed();
        }
    }

    /// Notes how the folder being shown looks now, and saves that. What is changed while its search
    /// results are shown is only for those.
    fn set_look(&self, look: FolderLook) {
        let Some(old) = self.look.replace(Some(look)) else {
            return;
        };
        if look != old && self.saves_look() {
            let folder = self.current.borrow().clone();
            let share = self.options.get().share;
            folder_views::save(&folder, share, look, old, &|| self.likely_type());
        }
    }

    /// Whether what is shown has a look of its own that is saved.
    fn saves_look(&self) -> bool {
        let folder = self.current.borrow().clone();
        // Neither the drives, which a search can be of, nor the Linux distributions are in a folder.
        let is_folder = !folder.as_os_str().is_empty() && !fs_model::is_linux_root(&folder);
        // What a folder that can't be read has saved isn't known, so it mustn't be replaced.
        let known = self.address_error.borrow().is_empty();
        self.look.get().is_some() && is_folder && known && !self.searching()
    }

    /// What Explorer would probably take the folder being shown for.
    fn likely_type(&self) -> &'static str {
        let (shown, left_out) = (self.entries.borrow(), self.filtered_out.borrow());
        folder_views::likely_type(shown.iter().chain(left_out.iter()))
    }

    /// Apply to Folders and Reset Folders on the View tab of Options, and whether they can be used.
    fn set_folder_views(&self, what: usize) -> bool {
        if !self.saves_look() {
            return false;
        }
        if what == options::VIEWS_ASK {
            return true;
        }
        // Any that were just dragged are part of the look.
        self.save_column_widths();
        let folder = self.current.borrow().clone();
        let options = self.options.get();
        let usual = FolderLook {
            view: View::default(),
            sort: (Column::Name, true),
            group_by: None,
            columns: Columns::default(),
            widths: Widths::default(),
        };
        let look = match what {
            options::VIEWS_APPLY => self.look.get(),
            // With settings of its own, the app would otherwise start with File Explorer's again.
            _ if !options.share => Some(usual),
            _ => None,
        };
        folder_views::set_all(&folder, options.share, look, &|| self.likely_type());
        if what == options::VIEWS_RESET {
            // What folders without a look of their own get.
            options::save_view(usual.view);
            self.change_options(Options {
                columns: usual.columns,
                widths: usual.widths,
                ..options
            });
            self.take_look(Some(&|| self.likely_type()));
            self.show_folder(folder);
        }
        true
    }

    /// The view, sorting or grouping was changed: saves it if each folder has its own.
    fn look_changed(&self) {
        if let Some(look) = self.look.get() {
            self.set_look(FolderLook {
                view: self.view.get(),
                sort: self.sort.get(),
                group_by: self.group_by.get(),
                ..look
            });
        }
    }

    /// Has the contents pane show things as the folder in `current` was last shown, if each has a
    /// look of its own. The caller then fills it. `likely` tells what Explorer would probably take the
    /// folder for. It is None for one that couldn't be read, for which asking Windows could take long.
    fn take_look(&self, likely: Option<&dyn Fn() -> &'static str>) {
        let options = self.options.get();
        let (old, old_widths) = (self.columns(), self.widths_of(options));
        let look = (options.folder_views && self.page_kind.get() == Page::Folder).then(|| {
            let usual = FolderLook {
                view: options::load_view(),
                sort: (Column::Name, true),
                group_by: None,
                columns: options.columns,
                widths: options.widths,
            };
            let folder = self.current.borrow().clone();
            let none = folder.as_os_str().is_empty() || fs_model::is_linux_root(&folder);
            match likely {
                Some(likely) if !none => folder_views::load(&folder, options.share, usual, likely),
                _ => usual,
            }
        });
        self.look.set(look);
        if let Some(look) = look {
            let grouped = look.group_by.is_some() != self.group_by.get().is_some();
            if look.view != self.view.get() || look.view == View::List && grouped {
                // Emptied in the old view, as in `set_page`.
                self.scroll_to_top();
                self.show_entries(Vec::new(), false);
                self.view.set(look.view);
                self.sort.set(look.sort);
                self.group_by.set(look.group_by);
                self.show_view();
                return;
            }
            self.sort.set(look.sort);
            self.group_by.set(look.group_by);
        }
        if self.at_home() || self.view.get() != View::Details {
            return;
        }
        if (old, old_widths) != (self.columns(), self.widths_of(options)) {
            self.update_columns(old, old_widths);
        } else {
            self.update_headings();
        }
    }

    /// Whether the search box has a cross at its end: while there is a search, or something in
    /// the box to clear.
    fn has_search_cross(&self) -> bool {
        self.searching() || unsafe { GetWindowTextLengthW(self.search_box) } > 0
    }

    /// Draws the magnifying glass at the end of the search box, or a cross.
    fn paint_search_button(&self, dc: HDC) {
        let mut place = self.search_frame();
        place.left = (place.right - self.px(SEARCH_BUTTON)).max(place.left);
        let glyph = if self.has_search_cross() {
            w!("\u{E711}")
        } else {
            w!("\u{E721}")
        };
        unsafe {
            let saved = SaveDC(dc);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, GetSysColor(COLOR_GRAYTEXT));
            SelectObject(dc, self.fonts.get().icon);
            let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            DrawTextW(dc, glyph, 1, &mut place, format);
            RestoreDC(dc, saved);
        }
    }

    fn in_search_frame(&self, x: i32, y: i32) -> bool {
        unsafe { PtInRect(&self.search_frame(), POINT { x, y }) != 0 }
    }

    /// A click beside the search box's text: the cross ends the search, and anywhere else
    /// starts typing.
    fn search_click(&self, x: i32) {
        let on_button = x >= self.search_frame().right - self.px(SEARCH_BUTTON);
        if on_button && self.has_search_cross() {
            self.cancel_search();
        } else {
            self.begin_search();
        }
    }

    /// Puts the keyboard in the search box, with what is in it selected.
    fn begin_search(&self) {
        unsafe { SetFocus(self.search_box) };
        send(self.search_box, EM_SETSEL, 0, -1);
    }

    /// Enter in the search box: searches for what was typed or, if that is nothing, goes back
    /// to the folder.
    fn search_enter(&self) {
        let typed = window_text(self.search_box);
        match typed.trim() {
            "" => self.close_search(),
            text => {
                let saved = options::load_search();
                let mut options = saved;
                let last = self.place().search;
                let text = options.apply(text, last.as_ref().map(|last| last.text.as_str()));
                if options != saved {
                    options::save_search(options);
                }
                // This PC itself has only drives, Linux only distributions, and Home and Network
                // aren't folders.
                let nowhere = self.at_home() || fs_model::is_network_root(&self.current.borrow());
                let everywhere = nowhere || self.showing_roots();
                let subfolders = options.subfolders || everywhere;
                let query = Query { text, subfolders };
                if nowhere {
                    // It searches This PC. Back returns to Home or Network.
                    let this_pc = Path::new("");
                    self.record_history(this_pc);
                    let moving = self.moving_through_history.replace(true);
                    self.go_to(this_pc);
                    self.start_search(query);
                    self.moving_through_history.set(moving);
                    self.update_buttons();
                } else {
                    self.start_search(query);
                }
            }
        }
    }

    /// The cross in the search box, or Escape there. While a search is running, only stops it,
    /// as what it has found may be enough. After that, closes it.
    fn cancel_search(&self) {
        // Also finishes a name being typed.
        unsafe { SetFocus(self.list) };
        let running = matches!(&*self.search.borrow(), Some(search) if search.running.is_some());
        if running {
            self.stop_search();
        } else {
            unsafe { SetWindowTextW(self.search_box, w!("")) };
            self.close_search();
        }
    }

    /// Stops the search that is running. What it found stays until `close_search`, or until
    /// going somewhere else.
    fn stop_search(&self) {
        // Shows what it had found up to now, and may find that it has just finished.
        self.update_search();
        let running = match self.search.borrow_mut().as_mut() {
            Some(search) => search.running.take(),
            None => None,
        };
        if running.is_none() {
            return;
        }
        drop(running);
        unsafe { KillTimer(self.main, TIMER_SEARCH) };
        if let Some(search) = self.search.borrow_mut().as_mut() {
            search.stopped = true;
        }
        send(self.list, LVM_RESETEMPTYTEXT, 0, 0);
        self.update_status();
    }

    fn invalidate_search_box(&self) {
        unsafe { InvalidateRect(self.main, &self.search_frame(), 0) };
    }

    /// From the results of a search back to the folder.
    fn close_search(&self) {
        if self.searching() {
            let folder = self.current.borrow().clone();
            self.go_to(&folder);
        }
    }

    /// Searches the folder being shown and shows what is found instead of what the folder holds.
    fn start_search(&self, query: Query) {
        let previous = self.place();
        // Searching for the same again isn't somewhere new.
        let is_new = previous.search.as_ref() != Some(&query);
        if is_new && !self.moving_through_history.get() {
            self.back.borrow_mut().push(previous);
            self.forward.borrow_mut().clear();
        }
        self.clear_filters();
        if self.showing_drives() || self.showing_network() {
            // What is found in them are files and folders.
            self.save_column_widths();
            self.set_page(Page::Folder);
            self.take_look(None);
        }
        unsafe { SetWindowTextW(self.search_box, wide(&query.text).as_ptr()) };
        let folder = self.current.borrow().clone();
        let running = search::Running::start(
            &query.text,
            &folder,
            query.subfolders,
            self.options.get().explorer.hidden_items(),
        );
        self.set_search(Some(Search {
            query,
            running: Some(running),
            stopped: false,
            cut_short: false,
            in_archives: false,
            gone: Vec::new(),
        }));
        self.address_error.borrow_mut().clear();
        self.show_entries(Vec::new(), false);
        self.invalidate_address();
        self.update_title();
        self.update_buttons();
        unsafe { SetTimer(self.main, TIMER_SEARCH, 100, None) };
    }

    /// Changes whether search results are shown, and gives the list the columns for that. Returns the
    /// search before it, which is stopped unless that is kept.
    fn set_search(&self, search: Option<Search>) -> Option<Search> {
        self.save_column_widths();
        let old = self.columns();
        let last = self.search.replace(search);
        if old != self.columns() && self.view.get() == View::Details {
            self.update_columns(old, self.widths_of(self.options.get()));
        }
        for command in [CMD_SEARCH_SEPARATOR, CMD_SEARCH_OPTIONS, CMD_CLOSE_SEARCH] {
            let hide = !self.searching() as isize;
            send(self.command_bar, TB_HIDEBUTTON, command as usize, hide);
        }
        self.fit_command_bar();
        self.invalidate_search_box();
        last
    }

    /// Ends the search, if there is one, for a folder that is about to be shown. It is stopped unless
    /// what this returns is kept.
    fn end_search(&self) -> Option<Search> {
        if !self.searching() {
            return None;
        }
        unsafe { KillTimer(self.main, TIMER_SEARCH) };
        self.clear_filters();
        // Only search results have it.
        if self.sort.get().0 == Column::Folder {
            self.sort.set((Column::Name, true));
        }
        if let Some((Column::Folder, _)) = self.group_by.get() {
            self.set_group_by(None);
        }
        let search = self.set_search(None);
        self.update_headings();
        unsafe { SetWindowTextW(self.search_box, w!("")) };
        search
    }

    /// Notes whether the folder about to be shown is in OneDrive or the like, and gives the list
    /// the Status column if so.
    fn set_in_cloud(&self, folder: &Path) {
        let in_cloud = cloud::holding(&self.clouds.borrow(), folder).is_some();
        if in_cloud == self.in_cloud.get() {
            return;
        }
        self.save_column_widths();
        let old = self.columns();
        self.in_cloud.set(in_cloud);
        if old != self.columns() && self.view.get() == View::Details {
            self.update_columns(old, self.widths_of(self.options.get()));
        }
    }

    /// Adds what the search has found since the last time, keeping the selection and scroll
    /// position. Called when `TIMER_SEARCH` goes off.
    fn update_search(&self) {
        if self.items_in_use() {
            return;
        }
        let news = match self.search.borrow().as_ref() {
            Some(Search {
                running: Some(running),
                ..
            }) => running.take(),
            _ => {
                unsafe { KillTimer(self.main, TIMER_SEARCH) };
                return;
            }
        };
        let started = Instant::now();
        if !news.found.is_empty() {
            if news.found.iter().any(|entry| entry.in_archive)
                && let Some(search) = self.search.borrow_mut().as_mut()
            {
                search.in_archives = true;
            }
            let mut all = self.entries.borrow().clone();
            all.append(&mut self.filtered_out.borrow_mut());
            all.extend(news.found);
            self.replace_entries(self.prepare_entries(all));
        }
        if let Some(end) = news.end {
            unsafe { KillTimer(self.main, TIMER_SEARCH) };
            if let Some(search) = self.search.borrow_mut().as_mut() {
                search.running = None;
                search.cut_short = end == search::End::CutShort;
            }
            if let search::End::Failed(code) = end {
                *self.address_error.borrow_mut() =
                    format!("(Windows couldn't search here. Error {code:X})");
                self.invalidate_address();
            }
            send(self.list, LVM_RESETEMPTYTEXT, 0, 0);
        } else {
            // At most about a tenth of the time goes on sorting what was found.
            let delay = (started.elapsed().as_millis() as u32).saturating_mul(10);
            let delay = delay.clamp(FOLDER_CHANGED_DELAY, 30_000);
            unsafe { SetTimer(self.main, TIMER_SEARCH, delay, None) };
        }
        self.update_status();
    }

    /// Looks at the search results on the disk again: what was changed is updated, what is gone
    /// is taken out, and what came back is put back. Doesn't look for new ones. As there
    /// can be very many results, only looks in `changed`, the folders that had items added,
    /// changed or taken away.
    fn refresh_results(&self, changed: &[PathBuf]) {
        let gone = match self.search.borrow_mut().as_mut() {
            Some(search) => std::mem::take(&mut search.gone),
            None => return,
        };
        let mut shown = self.entries.borrow().clone();
        shown.append(&mut self.filtered_out.borrow_mut());
        let hidden_items = self.options.get().explorer.hidden_items();
        let (found, gone) = fs_model::reread_found(shown, gone, changed, hidden_items);
        if let Some(search) = self.search.borrow_mut().as_mut() {
            search.gone = gone;
        }
        self.replace_entries(self.prepare_entries(found));
    }

    /// Gives the search results that were renamed, or that are in a folder that was, their new
    /// paths.
    fn rename_results(&self, from: &Path, to: &Path) {
        let rename = |entry: &mut Entry| {
            if let Some(path) = fs_model::moved_path(Path::new(&entry.name), from, to) {
                entry.name = path.to_string_lossy().into_owned();
            }
        };
        if let Some(search) = self.search.borrow_mut().as_mut() {
            search.gone.iter_mut().for_each(rename);
        }
        self.filtered_out.borrow_mut().iter_mut().for_each(rename);
        // The pictures and icons kept by the old names are asked for again.
        self.entries.borrow_mut().iter_mut().for_each(rename);
        let folders = [from, to].map(|path| path.parent().unwrap_or(path).to_path_buf());
        self.refresh_results(&folders);
    }

    /// "Open file location": goes to the folder that a search result is in, and selects it
    /// there. For one in a ZIP file or the like, that file is selected.
    fn open_location(&self, index: i32) {
        let Some(mut path) = self.target_path(Target::Item(index)) else {
            return;
        };
        if self.is_in_archive(index)
            && let Some(archive) = fs_model::archive_of(&path)
        {
            path = archive.to_path_buf();
        }
        if let (Some(folder), Some(name)) = (path.parent(), path.file_name()) {
            self.go_to(folder);
            self.select_entry(&name.to_string_lossy());
        }
    }

    // ---- Address bar ----

    fn invalidate_address(&self) {
        let rect = self.address_box();
        unsafe { InvalidateRect(self.main, &rect, 1) };
    }

    /// Gives the address bar its parts for the folder being shown. In OneDrive or the like they
    /// start there, with its icon, as in Explorer, and not at the drive. Home has a house before
    /// it, Network a globe, and nearly everything else a computer.
    fn set_crumbs(&self) {
        let current = self.current.borrow();
        let clouds = self.clouds.borrow();
        let holding = clouds
            .iter()
            .filter_map(|cloud| Some((cloud, fs_model::names_under(&current, &cloud.path)?)))
            // In case one is in another.
            .min_by_key(|(_, names)| names.len());
        self.crumbs_icon.set(match &holding {
            Some((cloud, _)) => CrumbsIcon::Cloud(cloud.icon),
            None if fs_model::is_home(&current) => CrumbsIcon::Home,
            None if fs_model::has_network_icon(&current) => CrumbsIcon::Network,
            None => CrumbsIcon::Computer,
        });
        *self.crumbs.borrow_mut() = match holding {
            Some((cloud, names)) => fs_model::cloud_crumbs(&cloud.name, &cloud.path, names)
                .into_iter()
                .map(|(label, path)| Crumb { label, path })
                .collect(),
            None => build_crumbs(&current),
        };
        self.crumb_hover.set(None);
        self.invalidate_address();
    }

    /// Lays out the path's parts left to right, each followed by its arrow. If they don't
    /// fit, the first ones are left out behind "«", as in Explorer.
    fn layout_crumbs(&self, dc: HDC) -> Vec<CrumbBox> {
        let bar = self.address_box();
        let (top, bottom) = (bar.top + 2, bar.bottom - 2);
        let pad = self.px(CRUMB_PAD);
        let icon_end = bar.left + self.px(CRUMB_ICON_LEFT) + self.icon_size();
        let (left, right) = (icon_end + self.px(CRUMB_ICON_GAP), bar.right - self.px(4.0));
        let arrow_w = self.px(CRUMB_ARROW);
        let crumbs = self.crumbs.borrow();
        let widths: Vec<i32> = crumbs
            .iter()
            .map(|crumb| {
                let text = wide(&crumb.label);
                let mut size = SIZE { cx: 0, cy: 0 };
                unsafe {
                    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut size)
                };
                size.cx + 2 * pad + arrow_w
            })
            .collect();
        let mut hidden = 0;
        while hidden + 1 < crumbs.len()
            && widths[hidden..].iter().sum::<i32>() + if hidden > 0 { arrow_w } else { 0 }
                > right - left - arrow_w
        {
            hidden += 1;
        }
        self.crumbs_hidden.set(hidden);
        let mut boxes = Vec::new();
        let mut x = left;
        let mut push = |x: &mut i32, w: i32, part| {
            let rect = RECT {
                left: *x,
                top,
                right: (*x + w).min(right),
                bottom,
            };
            *x += w;
            if rect.right > rect.left {
                boxes.push(CrumbBox { rect, part });
            }
        };
        push(&mut x, arrow_w, CrumbPart::Start);
        if hidden > 0 {
            push(&mut x, arrow_w, CrumbPart::Overflow);
        }
        for (i, width) in widths.iter().enumerate().skip(hidden) {
            push(&mut x, width - arrow_w, CrumbPart::Folder(i));
            // Home has no subfolders to list.
            if !fs_model::is_home(&crumbs[i].path) {
                push(&mut x, arrow_w, CrumbPart::Arrow(i));
            }
        }
        boxes
    }

    /// Draws the icon at the start of the address bar.
    fn paint_crumbs_icon(&self, dc: HDC) {
        let mut place = self.address_box();
        place.left += self.px(CRUMB_ICON_LEFT);
        place.right = place.left + self.icon_size();
        let glyph = match self.crumbs_icon.get() {
            CrumbsIcon::Home => w!("\u{E80F}"),
            CrumbsIcon::Computer => w!("\u{E7F4}"),
            CrumbsIcon::Network => w!("\u{EC27}"), // a globe and a computer
            CrumbsIcon::Cloud(icon) => {
                let icons = self.row_icons.get();
                let (mut w, mut h) = (0, 0);
                unsafe {
                    ImageList_GetIconSize(icons, &mut w, &mut h);
                    let y = (place.top + place.bottom - h) / 2;
                    let icon = self.row_icon(icon);
                    ImageList_Draw(icons, icon, dc, place.left, y, ILD_TRANSPARENT);
                }
                return;
            }
        };
        unsafe {
            SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
            let old_font = SelectObject(dc, self.fonts.get().icon);
            let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP;
            DrawTextW(dc, glyph, 1, &mut place, format);
            SelectObject(dc, old_font);
        }
    }

    fn paint_crumbs(&self, dc: HDC) {
        unsafe {
            let old_font = SelectObject(dc, self.fonts.get().text);
            SetBkMode(dc, TRANSPARENT as i32);
            let boxes = self.layout_crumbs(dc);
            self.paint_crumbs_icon(dc);
            let hover_brush = CreateSolidBrush(0x00FF_F3E5); // light blue, as in Explorer
            let pressed_brush = CreateSolidBrush(0x00FF_E8CC);
            let crumbs = self.crumbs.borrow();
            for b in &boxes {
                let part = Some(b.part);
                if self.crumb_pressed.get() == part {
                    FillRect(dc, &b.rect, pressed_brush);
                } else if self.crumb_hover.get() == part {
                    FillRect(dc, &b.rect, hover_brush);
                }
                let fonts = self.fonts.get();
                let (text, font) = match b.part {
                    CrumbPart::Folder(i) => (crumbs[i].label.as_str(), fonts.text),
                    // From the icon font, as the text font's "›" is small and sits low.
                    CrumbPart::Start | CrumbPart::Arrow(_) => ("\u{E76C}", fonts.crumb_arrow),
                    CrumbPart::Overflow => ("\u{00AB}", fonts.text),
                };
                SelectObject(dc, font);
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                let mut rect = b.rect;
                let mut text = wide(text);
                DrawTextW(
                    dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
            SelectObject(dc, self.fonts.get().text);
            // Why the folder couldn't be read, after the path.
            let error = self.address_error.borrow();
            if !error.is_empty() {
                let bar = self.address_box();
                let mut rect = RECT {
                    left: boxes.last().map_or(bar.left, |b| b.rect.right) + self.px(6.0),
                    top: bar.top,
                    right: bar.right - self.px(4.0),
                    bottom: bar.bottom,
                };
                SetTextColor(dc, GetSysColor(COLOR_GRAYTEXT));
                let mut text = wide(&error);
                DrawTextW(
                    dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
            DeleteObject(hover_brush);
            DeleteObject(pressed_brush);
            SelectObject(dc, old_font);
            *self.crumb_boxes.borrow_mut() = boxes;
        }
    }

    fn in_address_box(&self, x: i32, y: i32) -> bool {
        let bar = self.address_box();
        x >= bar.left && x < bar.right && y >= bar.top && y < bar.bottom
    }

    fn crumb_at(&self, x: i32, y: i32) -> Option<CrumbPart> {
        let boxes = self.crumb_boxes.borrow();
        boxes
            .iter()
            .find(|b| x >= b.rect.left && x < b.rect.right && y >= b.rect.top && y < b.rect.bottom)
            .map(|b| b.part)
    }

    fn crumb_hover_at(&self, x: i32, y: i32) {
        let part = if self.editing_address.get() {
            None
        } else {
            self.crumb_at(x, y)
        };
        if part != self.crumb_hover.get() {
            self.crumb_hover.set(part);
            self.invalidate_address();
        }
        if part.is_some() {
            hear_leaving(self.main);
        }
    }

    /// A click in the address bar: a folder goes there, an arrow lists its subfolders, and
    /// anywhere else starts typing a path, as in Explorer.
    fn address_click(&self, x: i32, y: i32) {
        if self.editing_address.get() {
            return;
        }
        match self.crumb_at(x, y) {
            Some(CrumbPart::Start) => self.start_menu(),
            Some(CrumbPart::Folder(i)) => {
                let path = self.crumbs.borrow()[i].path.clone();
                self.go_to(&path);
            }
            Some(part @ CrumbPart::Arrow(i)) => {
                let (folder, next) = {
                    let crumbs = self.crumbs.borrow();
                    let next = crumbs.get(i + 1).map(|c| c.path.clone());
                    (crumbs[i].path.clone(), next)
                };
                let choices: Vec<(String, PathBuf)> = if next.as_ref() == Some(&folder) {
                    // "OneDrive", which has the folders of its accounts under it.
                    let clouds = self.clouds.borrow();
                    let accounts = clouds.iter().filter(|c| fs_model::is_onedrive(&c.path));
                    accounts.map(|c| (c.name.clone(), c.path.clone())).collect()
                } else {
                    self.read_folder(&folder, true)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|e| {
                            let path = fs_model::child_path(&folder, &e.name);
                            // "Local Disk (C:)", not "C:\".
                            let is_drive = fs_model::is_drive_root(&e.name);
                            (if is_drive { self.label(&e) } else { e.name }, path)
                        })
                        .collect()
                };
                self.crumb_menu(part, choices, next);
            }
            Some(part @ CrumbPart::Overflow) => {
                let choices = {
                    let crumbs = self.crumbs.borrow();
                    crumbs[..self.crumbs_hidden.get()]
                        .iter()
                        .rev()
                        .map(|c| (c.label.clone(), c.path.clone()))
                        .collect()
                };
                self.crumb_menu(part, choices, None);
            }
            None => self.begin_address_edit(),
        }
    }

    /// The menu of the arrow after the icon: the outermost places in the navigation pane, with
    /// the one that holds the folder being shown in bold.
    fn start_menu(&self) {
        let mut choices = vec![("Home".to_owned(), PathBuf::from(fs_model::HOME))];
        for cloud in self.clouds.borrow().iter() {
            choices.push((cloud.name.clone(), cloud.path.clone()));
        }
        choices.push(("This PC".to_owned(), PathBuf::new()));
        if self.network() != 0 {
            choices.push(("Network".to_owned(), PathBuf::from(fs_model::NETWORK)));
        }
        if self.linux() != 0 {
            choices.push(("Linux".to_owned(), PathBuf::from(linux::root())));
        }
        let holding = {
            let current = self.current.borrow();
            match self.crumbs_icon.get() {
                CrumbsIcon::Home => PathBuf::from(fs_model::HOME),
                CrumbsIcon::Cloud(_) => self.crumbs.borrow()[0].path.clone(),
                CrumbsIcon::Computer if fs_model::linux_path(&current).is_some() => {
                    PathBuf::from(linux::root())
                }
                _ if fs_model::network_crumbs(&current).is_some() => {
                    PathBuf::from(fs_model::NETWORK)
                }
                CrumbsIcon::Network | CrumbsIcon::Computer => PathBuf::new(),
            }
        };
        self.crumb_menu(CrumbPart::Start, choices, Some(holding));
    }

    /// Shows a menu of folders under a part of the address bar, and goes to the one picked.
    /// `current` (the next folder in the path) is shown in bold.
    fn crumb_menu(
        &self,
        part: CrumbPart,
        choices: Vec<(String, PathBuf)>,
        current: Option<PathBuf>,
    ) {
        if choices.is_empty() {
            return;
        }
        let Some(rect) = self
            .crumb_boxes
            .borrow()
            .iter()
            .find(|b| b.part == part)
            .map(|b| b.rect)
        else {
            return;
        };
        self.crumb_pressed.set(Some(part));
        self.invalidate_address();
        let picked = unsafe {
            UpdateWindow(self.main);
            let menu = CreatePopupMenu();
            for (i, (name, path)) in choices.iter().enumerate() {
                let text = wide(&name.replace('&', "&&"));
                AppendMenuW(menu, MF_STRING, i + 1, text.as_ptr());
                if current
                    .as_deref()
                    .is_some_and(|c| recycle::same_path(c, path))
                {
                    SetMenuDefaultItem(menu, (i + 1) as u32, 0);
                }
            }
            let mut pt = POINT {
                x: rect.left,
                y: self.address_box().bottom,
            };
            ClientToScreen(self.main, &mut pt);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                0,
                self.main,
                null(),
            );
            DestroyMenu(menu);
            command
        };
        self.crumb_pressed.set(None);
        self.crumb_hover.set(None);
        self.invalidate_address();
        if picked > 0
            && let Some((_, path)) = choices.get(picked as usize - 1)
        {
            self.go_to(path);
        }
    }

    /// Switches the address bar to an edit box holding the full path, selected, so a path
    /// can be typed or pasted (a click on empty space, Ctrl+L, Alt+D or F4).
    fn begin_address_edit(&self) {
        let text = if self.at_home() {
            "Home".to_owned()
        } else if fs_model::is_network_root(&self.current.borrow()) {
            "Network".to_owned()
        } else {
            self.current.borrow().display().to_string()
        };
        self.editing_address.set(true);
        self.crumb_hover.set(None);
        self.invalidate_address();
        unsafe {
            SetWindowTextW(self.address, wide(&text).as_ptr());
            ShowWindow(self.address, SW_SHOW);
            SetFocus(self.address);
        }
        send(self.address, EM_SETSEL, 0, -1);
    }

    /// Back to the clickable path, when the edit box loses the keyboard.
    fn end_address_edit(&self) {
        if !self.editing_address.replace(false) {
            return;
        }
        unsafe { ShowWindow(self.address, SW_HIDE) };
        self.invalidate_address();
    }

    /// Escape while typing: puts the path back and leaves the address bar.
    fn cancel_address_edit(&self) {
        unsafe { SetFocus(self.list) };
        self.end_address_edit();
    }

    /// Enter while typing: goes to the folder typed. A file is opened with its usual app and
    /// the folder being shown stays, as in Explorer; a path that doesn't exist gets
    /// Explorer's message and can be corrected.
    fn address_enter(&self) {
        let typed = window_text(self.address);
        let at_network = fs_model::is_network_root(&self.current.borrow());
        let current = if self.at_home() || at_network {
            PathBuf::new()
        } else {
            self.current.borrow().clone()
        };
        let Some(path) = fs_model::parse_typed_path(&expand_environment(&typed), &current) else {
            self.cancel_address_edit();
            if !at_network && typed.trim().eq_ignore_ascii_case("Network") {
                self.go_to(Path::new(fs_model::NETWORK));
            }
            return;
        };
        let reached = {
            let _busy = BusyCursor::for_folder(&path);
            self.reach(&path)
        };
        if reached == Err(ERROR_CANCELLED) {
            self.cancel_address_edit();
            return;
        }
        if path.is_dir() || fs_model::holds_only_roots(&path) && reached.is_ok() {
            self.cancel_address_edit();
            self.go_to(&path);
        } else if path.is_file() {
            self.cancel_address_edit();
            self.open_file(&path);
        } else if typed.trim().eq_ignore_ascii_case("Network") {
            self.cancel_address_edit();
            self.go_to(Path::new(fs_model::NETWORK));
        } else {
            let typed = typed.trim();
            let text = wide(&match reached {
                Ok(()) => {
                    format!("Windows can't find '{typed}'. Check the spelling and try again.")
                }
                Err(error) => format!(
                    "Windows can't access '{typed}'. Check the spelling of the name. Otherwise, \
                     there might be a problem with your network.\n\n{}",
                    std::io::Error::from_raw_os_error(error as i32)
                ),
            });
            unsafe {
                MessageBoxW(
                    self.main,
                    text.as_ptr(),
                    w!("RS File Explorer"),
                    MB_OK | MB_ICONERROR,
                )
            };
            // The message box took the keyboard, which put the path back: reopen the edit
            // box with what was typed, to be corrected.
            self.editing_address.set(true);
            self.invalidate_address();
            unsafe {
                ShowWindow(self.address, SW_SHOW);
                SetFocus(self.address);
            }
            send(self.address, EM_SETSEL, 0, -1);
        }
    }

    // ---- Tree ----

    /// The item that holds the drives.
    fn this_pc(&self) -> HTREEITEM {
        self.root(THIS_PC_ROOT)
    }

    /// Whether the contents pane is showing "This PC", or the results of a search of it.
    fn showing_this_pc(&self) -> bool {
        self.current.borrow().as_os_str().is_empty()
    }

    /// The root of the tree that holds the Linux distributions, or 0 if there are none.
    fn linux(&self) -> HTREEITEM {
        self.root(LINUX_ROOT)
    }

    /// Whether the contents pane lists the Linux distributions.
    fn showing_linux(&self) -> bool {
        fs_model::is_linux_root(&self.current.borrow()) && !self.searching()
    }

    /// Whether the contents pane lists the drives.
    fn showing_drives(&self) -> bool {
        self.page_kind.get() == Page::Drives
    }

    /// The root of the tree that holds the computers on the network, or 0 if the user has taken it
    /// out of Explorer's.
    fn network(&self) -> HTREEITEM {
        self.root(NETWORK_ROOT)
    }

    /// Whether the contents pane lists what is in Network or what a computer there shares.
    fn showing_network(&self) -> bool {
        matches!(self.page_kind.get(), Page::Network | Page::Server)
    }

    /// Whether the contents pane lists the drives, the Linux distributions or what is in Network.
    /// Those can't be renamed, deleted and so on, and nothing can be put beside them.
    fn showing_roots(&self) -> bool {
        self.showing_this_pc() && !self.searching()
            || self.showing_linux()
            || self.showing_network()
    }

    /// Puts "This PC", open, with the drives in it, and a line above it, under what else is there.
    fn add_this_pc(&self) {
        self.insert_line(TVI_LAST, TREE_LINE);
        let icon = self.row_icon(stock_icon(SIID_DESKTOPPC).unwrap_or(self.folder_icon));
        let root = THIS_PC_ROOT;
        let item = tree_insert(self.tree, TVI_ROOT, TVI_LAST, "This PC", icon, icon, root);
        self.sync_drives();
        send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, item);
        self.sync_network();
        self.sync_linux();
    }

    /// Brings "Network" in the tree up to date with the computers that are known, leaving the
    /// branches under them open.
    fn sync_network(&self) {
        let mut item = self.network();
        if network::is_unpinned() {
            if item != 0 {
                send(self.tree, TVM_DELETEITEM, 0, item);
            }
            return;
        }
        if item == 0 {
            let icon = network::icon().or_else(|| stock_icon(SIID_MYNETWORK));
            let icon = self.row_icon(icon.unwrap_or(self.folder_icon));
            let after = self.this_pc();
            let root = NETWORK_ROOT;
            item = tree_insert(self.tree, TVI_ROOT, after, "Network", icon, icon, root);
        }
        let computers = self.computers();
        self.sync_item(item, Path::new(fs_model::NETWORK), &computers);
    }

    /// The computers that Network has in the tree, by their names alone.
    fn computers(&self) -> Vec<Entry> {
        let neighbours = self.neighbours.borrow();
        let found = neighbours.iter().filter(|found| found.is_computer());
        let mut names: Vec<String> = found
            .map(|found| found.path.trim_start_matches('\\').to_owned())
            .collect();
        for name in self.visited.borrow().iter() {
            if !names.iter().any(|found| found.eq_ignore_ascii_case(name)) {
                names.push(name.clone());
            }
        }
        names.sort_by_key(|name| name.to_lowercase());
        let entry = |name| Entry {
            name,
            is_dir: true,
            ..Entry::default()
        };
        names.into_iter().map(entry).collect()
    }

    /// Has a computer that is gone to in the tree, even if Network doesn't have it.
    fn add_visited(&self, path: &Path) {
        let Some(name) = fs_model::network_path(path).map(|mut names| names.swap_remove(0)) else {
            return;
        };
        let is_it = |other: &str| other.eq_ignore_ascii_case(&name);
        let known = self.computers().iter().any(|entry| is_it(&entry.name));
        // Also if Network has it, as it may not be found the next time.
        if !self.visited.borrow().iter().any(|visited| is_it(visited)) {
            self.visited.borrow_mut().push(name.clone());
        }
        if !known && self.network() != 0 {
            self.sync_network();
        }
    }

    /// Whether Network is being looked through and more may be found.
    fn is_looking(&self) -> bool {
        self.looking.borrow().is_some() && !self.looking_again.get()
    }

    /// Looks through the network. What was known of it shows until then.
    fn look_for_neighbours(&self) {
        self.looking_again.set(false);
        self.start_looking();
        self.update_status();
    }

    /// Looks for what has changed since. Called when `TIMER_LOOK_NETWORK` goes off, and when the user
    /// comes back from another program, as nothing is looked for while that is used.
    fn look_again_for_neighbours(&self) {
        if self.page_kind.get() != Page::Network {
            unsafe { KillTimer(self.main, TIMER_LOOK_NETWORK) };
            return;
        }
        let in_use = unsafe { GetForegroundWindow() } == self.main;
        if in_use && self.looking.borrow().is_none() {
            self.looking_again.set(true);
            self.start_looking();
        }
    }

    fn start_looking(&self) {
        unsafe { KillTimer(self.main, TIMER_LOOK_NETWORK) };
        self.neighbours_seen.borrow_mut().clear();
        // Stops the last search first.
        self.looking.take();
        *self.looking.borrow_mut() = Some(Looking::start(self.main));
    }

    /// Shows what was found in Network. Called when `TIMER_NETWORK` goes off, which it does again if
    /// this returns early.
    fn show_neighbours(&self) {
        if self.items_in_use() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_NETWORK) };
        let Some(news) = self.looking.borrow().as_ref().map(Looking::take) else {
            return;
        };
        if news.sharing.is_some() {
            let notice = self.notice_text();
            self.sharing.set(news.sharing);
            if self.notice_text() != notice {
                self.layout();
                let selected = self.selected_tree_item();
                if selected != 0 {
                    // The bar can have pushed it out of sight.
                    send(self.tree, TVM_ENSUREVISIBLE, 0, selected);
                }
            }
        }
        for found in news.found {
            self.neighbours_seen.borrow_mut().push(found.path.clone());
            self.note_neighbour(&found);
            let mut neighbours = self.neighbours.borrow_mut();
            match neighbours.iter_mut().find(|old| old.path == found.path) {
                Some(old) => *old = found,
                None => neighbours.push(found),
            }
        }
        if news.done {
            self.looking.take();
            let seen = self.neighbours_seen.take();
            if news.complete {
                let asked = self.refreshing.take();
                let now = Instant::now();
                let mut known = self.neighbours.borrow_mut();
                fs_model::forget_missing(&mut known, &seen, asked, now);
            }
        }
        let done = news.done;
        self.set_neighbour_details();
        // Taking the selected item from the tree would select, and show, another one.
        let selected = self.selected_tree_item();
        let quiet = self.quiet_select.replace(true);
        self.sync_network();
        let network = self.network();
        if self.network_opening.get() && !self.computers().is_empty() {
            self.network_opening.set(false);
            // Which the control may not ask for, as it did when it was opened.
            self.fill_branch(network);
            send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, network);
        }
        if done {
            self.network_opening.set(false);
            if self.page_kind.get() == Page::Network {
                let every = LOOK_NETWORK_EVERY;
                unsafe { SetTimer(self.main, TIMER_LOOK_NETWORK, every, None) };
            }
        }
        if selected != 0 && self.selected_tree_item() != selected {
            let current = self.current.borrow().clone();
            self.select_tree_item(self.open_tree_to(&current).0);
        }
        self.quiet_select.set(quiet);
        if self.page_kind.get() == Page::Network {
            self.replace_entries(self.prepare_entries(self.neighbour_entries()));
            unsafe { InvalidateRect(self.list, null(), 1) };
            send(self.list, LVM_RESETEMPTYTEXT, 0, 0);
            self.get_device_menu_ready();
        }
        self.update_status();
    }

    /// Has a process get ready for the menu of a device in Network, if there are any and none is. It
    /// is also called after each menu, as picking something from that uses it up.
    fn get_device_menu_ready(&self) {
        if self.page_kind.get() != Page::Network {
            return;
        }
        let neighbours = self.neighbours.borrow();
        // Windows takes as long for the first menu of each.
        let devices: Vec<PathBuf> = (neighbours.iter())
            .filter_map(|found| fs_model::device_path(&found.path))
            .map(PathBuf::from)
            .collect();
        let is_running = (self.device_menu.borrow().as_ref()).is_some_and(Ready::is_running);
        let ready_for = self.device_menu_for.borrow();
        // While they are still being found, there would be a new process for each.
        let is_enough = self.looking.borrow().is_some()
            || devices.iter().all(|device| ready_for.contains(device));
        if is_running && is_enough {
            return;
        }
        drop(ready_for);
        *self.device_menu_for.borrow_mut() = devices.clone();
        let devices: Vec<PathBuf> = (devices.iter())
            .map(|path| self.with_id_list(path))
            .collect();
        let ready = (!devices.is_empty()).then(|| classic_menu::make_ready(&devices));
        *self.device_menu.borrow_mut() = ready.flatten();
    }

    /// Replaces what is known of the items that `which` holds for, by their names.
    fn set_details(&self, which: fn(&str) -> bool, details: Vec<Drive>) {
        let mut all = self.drives.borrow_mut();
        all.retain(|item| !which(&item.root));
        all.extend(details);
    }

    /// Has the columns of Network show what is known of each item there.
    fn set_neighbour_details(&self) {
        let neighbours = self.neighbours.borrow();
        let details = neighbours.iter().map(Neighbour::details).collect();
        self.set_details(|root| !fs_model::is_drive_root(root), details);
    }

    /// What Network holds, as the contents of it.
    fn neighbour_entries(&self) -> Vec<Entry> {
        self.neighbours
            .borrow()
            .iter()
            .map(Neighbour::entry)
            .collect()
    }

    /// Notes the icon and category of something in Network for the contents pane.
    fn note_neighbour(&self, found: &Neighbour) {
        let (file, index) = &found.icon;
        let icon = match file.is_empty() {
            true => -1,
            false => unsafe { Shell_GetCachedImageIndexW(wide(file).as_ptr(), *index, 0) },
        };
        let icon = (icon >= 0)
            .then_some(icon)
            .or_else(|| stock_icon(SIID_SERVER));
        let category = found.category.clone();
        self.set_kind(
            found.path.clone(),
            icon.unwrap_or(self.folder_icon),
            category,
        );
    }

    /// The icon of a computer for the tree, in the system image list.
    fn server_icon(&self, name: &str) -> i32 {
        let kinds = self.kind_by_ext.borrow();
        let is_it = |path: &str| {
            path.strip_prefix("\\\\")
                .is_some_and(|path| path.eq_ignore_ascii_case(name))
        };
        let known = kinds.iter().find(|(path, _)| is_it(path));
        match known {
            Some((_, &kind)) => self.kinds.borrow()[kind as usize].system_icon,
            None => stock_icon(SIID_SERVER).unwrap_or(self.folder_icon),
        }
    }

    /// What a computer shares, as the contents of it. The tree only has the folders, and no
    /// details.
    fn server_entries(&self, server: &str, for_tree: bool) -> std::io::Result<Vec<Entry>> {
        let shares = network::shares(server)
            .map_err(|error| std::io::Error::from_raw_os_error(error as i32))?;
        if !for_tree {
            let details = shares.iter().map(|share| Drive {
                root: share.name.clone(),
                comments: share.comment.clone(),
                ..Drive::default()
            });
            // Those of another computer can have the same names.
            self.set_details(|root| !root.contains('\\'), details.collect());
        }
        let entry = |share: network::Share| Entry {
            name: share.name,
            is_dir: !share.is_printer,
            ..Entry::default()
        };
        let entries = shares.into_iter().map(entry);
        Ok(entries.filter(|e| e.is_dir || !for_tree).collect())
    }

    /// Checks that a computer in Network, or a folder that it shares, can be opened, and has the
    /// user sign in if that is what it takes. Fails with Windows' error. Anywhere else is fine.
    fn reach(&self, path: &Path) -> Result<(), u32> {
        let Some(names) = fs_model::network_path(path) else {
            return Ok(());
        };
        let open = || match names.as_slice() {
            [server] => network::shares(server).map(|_| ()),
            [server, share, ..] => {
                let share = PathBuf::from(format!("\\\\{server}\\{share}\\"));
                let error = |err: std::io::Error| err.raw_os_error().unwrap_or_default() as u32;
                std::fs::read_dir(share).map(|_| ()).map_err(error)
            }
            [] => Ok(()),
        };
        let error = match open() {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        // It was the computer or the shared folder that was tried.
        let place = names[..names.len().min(2)].join("\\");
        let place = PathBuf::from(format!("\\\\{place}"));
        if !fs_model::wants_sign_in(&place, error as i32) {
            return Err(error);
        }
        network::sign_in(self.main, &names)?;
        open()
    }

    // ---- The bar above Network ----

    /// What the bar says, if it is to be there: while Network or something in it is shown.
    fn notice_text(&self) -> Option<&'static str> {
        let shown = self.page_kind.get() == Page::Network && !self.notice_closed.get();
        shown.then(|| self.sharing.get()?.notice()).flatten()
    }

    fn notice_height(&self) -> i32 {
        self.notice_text().map_or(0, |_| self.px(NOTICE_HEIGHT))
    }

    /// Puts the bar where it goes, under the toolbar, if there is something to say.
    fn place_notice(&self, width: i32) {
        let text = self.notice_text();
        let height = self.notice_height();
        let top = self.panes_top() - height;
        let cross = if text.is_some() { height } else { 0 };
        unsafe {
            if let Some(text) = text {
                SetWindowTextW(self.notice, wide(text).as_ptr());
                MoveWindow(self.notice, 0, top, (width - cross).max(0), height, 1);
                MoveWindow(
                    self.notice_close,
                    (width - cross).max(0),
                    top,
                    cross,
                    height,
                    1,
                );
            }
            let show = if text.is_some() { SW_SHOWNA } else { SW_HIDE };
            for part in [self.notice, self.notice_close] {
                if show == SW_HIDE && GetFocus() == part {
                    SetFocus(self.list);
                }
                ShowWindow(part, show);
            }
        }
    }

    /// Draws the bar or its cross, in Explorer's colours: yellow, and light blue under the mouse.
    fn paint_notice(&self, draw: &NMCUSTOMDRAW) {
        let hot = draw.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
        let dc = draw.hdc;
        let mut place = draw.rc;
        let fonts = self.fonts.get();
        let is_cross = draw.hdr.hwndFrom == self.notice_close;
        unsafe {
            let saved = SaveDC(dc);
            // Not blue if other colours are in use, as with a contrast theme.
            let ordinary = GetSysColor(COLOR_WINDOW) == 0x00FF_FFFF;
            let (back, front) = match (hot, ordinary) {
                (true, true) => (0x00FB_EFD9, GetSysColor(COLOR_INFOTEXT)),
                (true, false) => (
                    GetSysColor(COLOR_HIGHLIGHT),
                    GetSysColor(COLOR_HIGHLIGHTTEXT),
                ),
                _ => (GetSysColor(COLOR_INFOBK), GetSysColor(COLOR_INFOTEXT)),
            };
            SetDCBrushColor(dc, back);
            FillRect(dc, &place, GetStockObject(DC_BRUSH));
            let line = RECT {
                top: place.bottom - 1,
                ..place
            };
            FillRect(dc, &line, GetSysColorBrush(COLOR_BTNSHADOW));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, front);
            let one_line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            if is_cross {
                SelectObject(dc, fonts.group_arrow);
                DrawTextW(dc, w!("\u{E711}"), -1, &mut place, one_line | DT_CENTER);
            } else {
                SelectObject(dc, fonts.text);
                place.left += self.px(8.0);
                let text = wide(self.notice_text().unwrap_or_default());
                DrawTextW(dc, text.as_ptr(), -1, &mut place, one_line | DT_LEFT);
            }
            RestoreDC(dc, saved);
        }
    }

    /// A click on the bar: a menu with what can be done about it, as in Explorer.
    fn notice_menu(&self) {
        const TURN_ON: usize = 1;
        const SETTINGS: usize = 2;
        unsafe { SetFocus(self.list) };
        let Some(sharing) = self.sharing.get() else {
            return;
        };
        if !sharing.connected {
            self.open_place(w!("ms-settings:network"));
            return;
        }
        let mut menu_icons = MenuIcons::new(self.icon_size());
        let picked = unsafe {
            let menu = CreatePopupMenu();
            let text = w!("&Turn on network discovery and file sharing");
            let shield = MenuPicture::Glyph(w!("\u{E7EF}"));
            menu_icons.append(menu, TURN_ON as i32, text, shield, true);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let text = w!("&Open Network and Sharing Center");
            let settings = MenuPicture::Glyph(w!("\u{E713}"));
            menu_icons.append(menu, SETTINGS as i32, text, settings, true);
            let mut place = POINT::default();
            GetCursorPos(&mut place);
            let how = TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN;
            let picked = TrackPopupMenu(menu, how, place.x, place.y, 0, self.main, null());
            DestroyMenu(menu);
            picked as usize
        };
        match picked {
            TURN_ON => {
                if let Some(reach) = self.ask_reach(sharing) {
                    network::turn_on(self.main, reach);
                }
            }
            SETTINGS => self.open_sharing_center(),
            _ => {}
        }
    }

    /// For which networks to turn it on. On a public one Explorer asks, in these words. None to not
    /// do it after all.
    fn ask_reach(&self, sharing: Sharing) -> Option<Reach> {
        if !sharing.public {
            return Some(Reach::Current);
        }
        const PRIVATE: i32 = 101;
        const PUBLIC: i32 = 102;
        let buttons = [
            TASKDIALOG_BUTTON {
                nButtonID: PRIVATE,
                pszButtonText: w!(
                    "No, make the network that I am connected to a private network\nNetwork discovery and file sharing will be turned on for private networks, such as those in homes and workplaces."
                ),
            },
            TASKDIALOG_BUTTON {
                nButtonID: PUBLIC,
                pszButtonText: w!(
                    "Yes, turn on network discovery and file sharing for all public networks"
                ),
            },
        ];
        let question = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: self.main,
            dwFlags: TDF_USE_COMMAND_LINKS
                | TDF_ALLOW_DIALOG_CANCELLATION
                | TDF_POSITION_RELATIVE_TO_WINDOW,
            dwCommonButtons: TDCBF_CANCEL_BUTTON,
            pszWindowTitle: w!("Network discovery and file sharing"),
            pszMainInstruction: w!(
                "Do you want to turn on network discovery and file sharing for all public networks?"
            ),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: PRIVATE,
            ..Default::default()
        };
        let mut picked = 0;
        unsafe { TaskDialogIndirect(&question, &mut picked, null_mut(), null_mut()) };
        match picked {
            PRIVATE => Some(Reach::Private),
            PUBLIC => Some(Reach::Public),
            _ => None,
        }
    }

    /// Says that network discovery couldn't be turned on. Called when `TIMER_SHARING` goes off.
    fn say_sharing_failed(&self) {
        unsafe { KillTimer(self.main, TIMER_SHARING) };
        let error = std::io::Error::from_raw_os_error(self.sharing_error.get() as i32);
        let text = wide(&format!(
            "Network discovery and file sharing couldn't be turned on.\n\n{error}"
        ));
        let title = w!("RS File Explorer");
        unsafe { MessageBoxW(self.main, text.as_ptr(), title, MB_OK | MB_ICONERROR) };
    }

    fn open_sharing_center(&self) {
        self.run_windows_tool("control.exe", "/name Microsoft.NetworkAndSharingCenter");
    }

    /// Opens one of Windows' own places, such as a page of its settings.
    fn open_place(&self, place: PCWSTR) {
        unsafe {
            ShellExecuteW(self.main, w!("open"), place, null(), null(), SW_SHOWNORMAL);
        }
    }

    /// Brings "Linux" in the tree up to date with the distributions that are installed, leaving
    /// the branches under them open. As in Explorer, it is only there if there are any, and
    /// the user hasn't taken it out.
    fn sync_linux(&self) {
        let distributions = linux_entries();
        let mut item = self.linux();
        if distributions.is_empty() || linux::is_unpinned() {
            if item != 0 {
                send(self.tree, TVM_DELETEITEM, 0, item);
            }
            return;
        }
        if item == 0 {
            let icon = linux::icon().unwrap_or_else(|| self.distribution_icon());
            let icon = self.row_icon(icon);
            item = tree_insert(
                self.tree, TVI_ROOT, TVI_LAST, "Linux", icon, icon, LINUX_ROOT,
            );
        }
        self.sync_item(item, Path::new(linux::root()), &distributions);
    }

    /// The icon of a Linux distribution, in the system image list: that of a network share,
    /// which is what it is to Windows.
    fn distribution_icon(&self) -> i32 {
        stock_icon(SIID_SERVERSHARE).unwrap_or(self.folder_icon)
    }

    /// Brings the drives in the tree up to date, leaving the branches under them open.
    fn sync_drives(&self) {
        let this_pc = self.this_pc();
        let mask = unsafe { GetLogicalDrives() };
        let hide_empty = self.options.get().explorer.hide_empty_drives;
        // The drives in the tree are in order of their letters.
        let mut next = tree_next(self.tree, TVGN_CHILD, this_pc);
        let mut after = TVI_FIRST;
        for i in 0..26u8 {
            let letter = b'A' + i;
            let mut item = 0;
            if next != 0 && tree_item(self.tree, next).1 == letter as isize {
                item = next;
                next = tree_next(self.tree, TVGN_NEXT, item);
            }
            let root = format!("{}:\\", letter as char);
            if mask & (1 << i) == 0 || hide_empty && is_empty_drive(&root) {
                if item != 0 {
                    send(self.tree, TVM_DELETEITEM, 0, item);
                }
                continue;
            }
            let (name, info) = drive_info(&root);
            let icon = self.row_icon(info.iIcon);
            if item == 0 {
                item = tree_insert(
                    self.tree,
                    this_pc,
                    after,
                    &name,
                    icon,
                    icon,
                    letter as isize,
                );
            } else {
                self.set_drive_item(item, &name, icon);
            }
            after = item;
            self.set_kind(root, info.iIcon, from_wide(&info.szTypeName));
        }
        tree_set_has_children(self.tree, this_pc, after != TVI_FIRST);
    }

    fn set_drive_item(&self, item: HTREEITEM, name: &str, icon: i32) {
        let mut text = wide(name);
        let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
        tv.mask = TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE;
        tv.hItem = item;
        tv.pszText = text.as_mut_ptr();
        tv.iImage = icon;
        tv.iSelectedImage = icon;
        send(self.tree, TVM_SETITEMW, 0, &tv as *const _ as isize);
    }

    /// Looks up the icon and name of the drive that a path is on again, if it is a network drive.
    /// Its icon has a red cross while it isn't connected, and Windows doesn't tell when it is again.
    fn update_network_drive(&self, path: &Path) {
        let Some(root) = fs_model::drive_root(path).filter(|root| drives::is_network(root)) else {
            return;
        };
        let letter = root.as_bytes()[0].to_ascii_uppercase() as isize;
        let mut item = tree_next(self.tree, TVGN_CHILD, self.this_pc());
        while item != 0 && tree_item(self.tree, item).1 != letter {
            item = tree_next(self.tree, TVGN_NEXT, item);
        }
        if item == 0 || self.naming_in_tree() {
            return;
        }
        let root = root.to_ascii_uppercase();
        let (name, info) = drive_info(&root);
        self.set_drive_item(item, &name, self.row_icon(info.iIcon));
        self.set_kind(root, info.iIcon, from_wide(&info.szTypeName));
        if self.showing_drives() {
            self.redraw_drives();
        }
    }

    /// Shows that a drive came or went. Called when `TIMER_DRIVES_CHANGED` goes off, which it does
    /// again if this returns early.
    fn update_drives(&self) {
        if self.items_in_use() || self.options_open.get() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_DRIVES_CHANGED) };
        // Another disk may have its letter now.
        self.drive_commands.borrow_mut().clear();
        let current = self.current.borrow().clone();
        let mask = unsafe { GetLogicalDrives() };
        if fs_model::is_on_missing_drive(&current, mask) {
            // Not recorded for Back, which would only lead to the missing drive.
            let moving = self.moving_through_history.replace(true);
            self.go_to(Path::new(""));
            self.moving_through_history.set(moving);
        }
        self.show_drives();
    }

    /// Brings the drives up to date in both panes, without going anywhere.
    fn show_drives(&self) {
        // Removing the selected item from the tree would select, and show, another one.
        self.quiet_select.set(true);
        self.sync_drives();
        self.quiet_select.set(false);
        if self.showing_drives() {
            self.read_drives();
            self.redraw_drives();
        }
        // They can have the name of a drive that was renamed.
        self.set_crumbs();
        self.update_title();
        self.rows_changed();
    }

    /// Has the contents pane show what is now known of the drives, keeping the selection.
    fn redraw_drives(&self) {
        self.replace_entries(self.prepare_entries(self.drive_entries()));
        // The names and sizes aren't in the entries.
        unsafe { InvalidateRect(self.list, null(), 1) };
    }

    /// Finds out how full the drives are. What was known of them shows until then.
    fn read_drives(&self) {
        let old = self.drives.take();
        let drives = self.drive_entries().into_iter().map(|entry| {
            let known = old.iter().find(|drive| drive.root == entry.name).cloned();
            known.unwrap_or_else(|| Drive {
                is_network: drives::is_network(&entry.name),
                root: entry.name,
                ..Drive::default()
            })
        });
        let drives: Vec<Drive> = drives.collect();
        let roots: Vec<String> = drives.iter().map(|drive| drive.root.clone()).collect();
        *self.drives.borrow_mut() = drives;
        // It may only be passing through This PC then.
        if !self.opening.get() {
            roots.into_iter().for_each(|root| self.read_drive(root));
        }
    }

    fn read_drive(&self, root: String) {
        let mut readings = self.drive_readings.borrow_mut();
        // One that doesn't answer isn't asked over and over.
        if let Some(reading) = readings.iter_mut().find(|reading| reading.root == root) {
            reading.again = true;
            return;
        }
        let columns = self.options.get().drive_columns;
        let texts = [
            Column::Comments,
            Column::NetworkLocation,
            Column::DriveStatus,
        ];
        let texts = texts.into_iter().any(|column| columns.contains(column));
        readings.push(DriveReading {
            root: root.clone(),
            again: false,
        });
        drives::start_reading(self.main, root, texts);
    }

    /// Shows what was read of the drives. Called when `TIMER_DRIVES_READ` goes off, which it does
    /// again if this returns early.
    fn show_drives_read(&self) {
        if self.items_in_use() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_DRIVES_READ) };
        let mut changed = false;
        let mut came_or_went = Vec::new();
        for read in self.drives_read.take() {
            let mut readings = self.drive_readings.borrow_mut();
            let reading = readings.iter().position(|r| r.root == read.root);
            let again = reading.is_some_and(|i| readings.swap_remove(i).again);
            drop(readings);
            if again && self.showing_drives() {
                self.read_drive(read.root.clone());
            }
            let mut drives = self.drives.borrow_mut();
            // It may be gone since.
            if let Some(drive) = drives.iter_mut().find(|drive| drive.root == read.root)
                && *drive != read
            {
                if drive.space.is_some() != read.space.is_some() {
                    // It is connected now, or no longer.
                    came_or_went.push(PathBuf::from(&read.root));
                }
                *drive = read;
                changed = true;
            }
        }
        for drive in came_or_went {
            self.update_network_drive(&drive);
        }
        if changed {
            self.request_status_update();
        }
        if changed && self.showing_drives() {
            self.redraw_drives();
        }
    }

    /// Notes the icon, in the system image list, and type name of a drive, or of something in
    /// Network, for the contents pane. Each has its own.
    fn set_kind(&self, name: String, icon: i32, type_name: String) {
        let kind = Kind {
            icon: self.row_icon(icon),
            system_icon: icon,
            type_name,
            own_icons: false,
            extension: ExtensionShown::Always,
        };
        let mut kinds = self.kinds.borrow_mut();
        let mut kind_by_ext = self.kind_by_ext.borrow_mut();
        if let Some(&k) = kind_by_ext.get(&name) {
            kinds[k as usize] = kind;
        } else {
            kind_by_ext.insert(name, kinds.len() as u32);
            kinds.push(kind);
        }
    }

    /// The drives in the tree, as the contents of "This PC". Each is named by its root
    /// ("C:\\"), so that joining the name to the empty path of "This PC" gives its path.
    fn drive_entries(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        let mut item = tree_next(self.tree, TVGN_CHILD, self.this_pc());
        while item != 0 {
            let letter = tree_item(self.tree, item).1 as u8 as char;
            entries.push(Entry {
                name: format!("{letter}:\\"),
                is_dir: true,
                ..Entry::default()
            });
            item = tree_next(self.tree, TVGN_NEXT, item);
        }
        entries
    }

    /// The tree item of the drive a path starts with, or 0 if it isn't on one.
    fn find_drive(&self, prefix: std::path::PrefixComponent) -> HTREEITEM {
        let letter = prefix.as_os_str().to_string_lossy().chars().next();
        let letter = letter.map(|c| c.to_ascii_uppercase() as isize);
        let mut item = tree_next(self.tree, TVGN_CHILD, self.this_pc());
        while item != 0 && Some(tree_item(self.tree, item).1) != letter {
            item = tree_next(self.tree, TVGN_NEXT, item);
        }
        item
    }

    /// Fills a tree branch with its subfolders the first time it is opened.
    fn fill_branch(&self, item: HTREEITEM) {
        if tree_next(self.tree, TVGN_CHILD, item) != 0 {
            return;
        }
        let path = self.item_path(item);
        let is_network = item == self.network();
        let is_known = self.sharing.get().is_some() && !self.computers().is_empty();
        if is_network && !is_known && !self.is_looking() {
            self.look_for_neighbours();
        }
        let _busy = BusyCursor::for_folder(&path);
        let folders = self.read_folder(&path, true);
        if folders.is_err() && fs_model::is_server(&path) {
            // It may be reached the next time, once it is on or the user has signed in.
            return;
        }
        let folders = folders.unwrap_or_default();
        if is_network && folders.is_empty() {
            // It is opened when the first computer is found.
            self.network_opening.set(true);
            return;
        }
        if folders.is_empty() {
            tree_set_has_children(self.tree, item, false);
            return;
        }
        send(self.tree, WM_SETREDRAW, 0, 0);
        for folder in &folders {
            self.insert_folder(item, &path, folder);
        }
        send(self.tree, WM_SETREDRAW, 1, 0);
        self.branches_changed();
    }

    /// Adds a subfolder of `parent` (whose path is `path`) to the tree.
    fn insert_folder(&self, parent: HTREEITEM, path: &Path, folder: &Entry) {
        let (name, hidden) = (folder.name.as_str(), folder.hidden);
        let icons = if parent == self.linux() {
            (self.distribution_icon(), self.distribution_icon())
        } else if fs_model::is_network_root(path) {
            let icon = self.server_icon(name);
            (icon, icon)
        } else if fs_model::is_server(path) {
            let icon = stock_icon(SIID_SERVERSHARE).unwrap_or(self.folder_icon);
            (icon, icon)
        } else if let Some(own) = own_folder_icon(&path.join(name), folder.attributes) {
            (own, own)
        } else {
            (self.folder_icon, self.folder_open_icon)
        };
        let icons = (self.row_icon(icons.0), self.row_icon(icons.1));
        let child = tree_insert(
            self.tree,
            parent,
            TVI_LAST,
            name,
            icons.0,
            icons.1,
            hidden as isize,
        );
        // A cut folder shows faded when its branch is opened later, too.
        if hidden || self.is_cut(&fs_model::child_path(path, name)) {
            tree_set_faded(self.tree, child, true);
        }
    }

    /// Rebuilds the folder path of a tree item from the item and its parents. "This PC" has an
    /// empty path, as have Home and the links, which aren't folders in the tree.
    fn item_path(&self, mut item: HTREEITEM) -> PathBuf {
        let mut names = Vec::new();
        let mut drive = 0;
        while item != 0 {
            let (text, param) = tree_item(self.tree, item);
            let parent = tree_next(self.tree, TVGN_PARENT, item);
            if parent == 0 {
                let mut path = match param {
                    THIS_PC_ROOT if drive == 0 => return PathBuf::new(),
                    THIS_PC_ROOT => {
                        // The last name is the drive's label.
                        names.pop();
                        PathBuf::from(format!("{}:\\", drive as u8 as char))
                    }
                    LINUX_ROOT => PathBuf::from(linux::root()),
                    NETWORK_ROOT if names.is_empty() => PathBuf::from(fs_model::NETWORK),
                    NETWORK_ROOT => {
                        names.reverse();
                        return PathBuf::from(format!("\\\\{}", names.join("\\")));
                    }
                    _ => {
                        let clouds = self.clouds.borrow();
                        let index = usize::try_from(CLOUD_LINK.wrapping_sub(param)).ok();
                        let cloud = index.and_then(|index| clouds.get(index));
                        cloud.map_or(PathBuf::new(), |cloud| cloud.path.clone())
                    }
                };
                path.extend(names.iter().rev());
                return path;
            }
            names.push(text);
            // Only used if it turns out to be one.
            drive = param;
            item = parent;
        }
        PathBuf::new()
    }

    /// The outermost item that an item is in, by its lParam. 0 is a link, or no item.
    fn root_of(&self, mut item: HTREEITEM) -> isize {
        loop {
            match tree_next(self.tree, TVGN_PARENT, item) {
                0 if item == 0 => return 0,
                0 => return tree_item(self.tree, item).1,
                parent => item = parent,
            }
        }
    }

    /// Whether an item is This PC, Network, Linux or something in them, and not in the part above
    /// them.
    fn is_under_line(&self, item: HTREEITEM) -> bool {
        let root = self.root_of(item);
        matches!(root, THIS_PC_ROOT | NETWORK_ROOT | LINUX_ROOT)
    }

    fn caret(&self) -> HTREEITEM {
        tree_next(self.tree, TVGN_CARET, 0)
    }

    /// The selected item if it is This PC, Linux or something in them, or 0.
    fn selected_tree_item(&self) -> HTREEITEM {
        let item = self.caret();
        if self.is_under_line(item) { item } else { 0 }
    }

    /// Selects an item of the tree, or none if it is 0.
    fn select_item(&self, item: HTREEITEM) {
        let nested = self.selecting.replace(true);
        send(self.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
        self.selecting.set(nested);
    }

    fn select_tree_item(&self, item: HTREEITEM) {
        self.select_item(item);
        if item != 0 {
            send(self.tree, TVM_ENSUREVISIBLE, 0, item);
        }
    }

    fn find_child(&self, parent: HTREEITEM, name: &str) -> HTREEITEM {
        let mut child = tree_next(self.tree, TVGN_CHILD, parent);
        let mut found = 0;
        while child != 0 {
            let text = tree_item(self.tree, child).0;
            if text == name {
                return child;
            }
            // Linux can have both "Notes" and "notes" in a folder, so go on looking.
            if found == 0 && text.eq_ignore_ascii_case(name) {
                found = child;
            }
            child = tree_next(self.tree, TVGN_NEXT, child);
        }
        found
    }

    /// The tree item that a path starts from, and the names under it that lead to the folder.
    /// The item is 0 if the tree doesn't have it.
    fn tree_start(&self, path: &Path) -> (HTREEITEM, Vec<String>) {
        use std::path::Component;
        if let Some((_, names)) = fs_model::linux_path(path) {
            return (self.linux(), names);
        }
        if fs_model::is_network_root(path) {
            return (self.network(), Vec::new());
        }
        if let Some(names) = fs_model::network_path(path) {
            return (self.network(), names);
        }
        // An empty path is "This PC"; any other starts with a drive.
        let mut item = self.this_pc();
        let mut names = Vec::new();
        for component in path.components() {
            match component {
                Component::Prefix(prefix) => item = self.find_drive(prefix),
                Component::Normal(name) => names.push(name.to_string_lossy().into_owned()),
                _ => {}
            }
        }
        (item, names)
    }

    /// Finds a folder's item in the tree, opening branches on the way. Returns the item and
    /// whether it is the folder itself; if the tree doesn't have the folder (a hidden one,
    /// say, or one that no longer exists), the deepest folder on its path that it does have.
    fn open_tree_to(&self, path: &Path) -> (HTREEITEM, bool) {
        self.add_visited(path);
        self.open_branches(self.tree_start(path))
    }

    /// `open_tree_to`, from an item, which can be a cloud's, and the names under it.
    fn open_branches(&self, (mut item, names): (HTREEITEM, Vec<String>)) -> (HTREEITEM, bool) {
        if item == 0 {
            return (0, false);
        }
        for name in names {
            send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, item);
            let child = self.find_child(item, &name);
            if child == 0 {
                return (item, false);
            }
            item = child;
        }
        (item, true)
    }

    /// The cloud above This PC that a path is in: its place in `App::clouds`, its
    /// item, and the names under it that lead to the folder.
    fn panel_start(&self, path: &Path) -> Option<(usize, HTREEITEM, Vec<String>)> {
        let clouds = self.clouds.borrow();
        let pinned = clouds.iter().enumerate().filter(|(_, cloud)| cloud.pinned);
        let (index, names) = pinned
            .filter_map(|(index, cloud)| Some((index, fs_model::names_under(path, &cloud.path)?)))
            // In case one is in another.
            .min_by_key(|(_, names)| names.len())?;
        drop(clouds);
        let item = self.root(CLOUD_LINK - index as isize);
        (item != 0).then_some((index, item, names))
    }

    /// The outermost item with an lParam, or 0.
    fn root(&self, param: isize) -> HTREEITEM {
        let mut item = tree_next(self.tree, TVGN_ROOT, 0);
        while item != 0 && tree_item(self.tree, item).1 != param {
            item = tree_next(self.tree, TVGN_NEXT, item);
        }
        item
    }

    /// Whether the way to a folder is through its cloud's branch, under Home, as in
    /// Explorer, and not through This PC. That has it too, under its drive, and someone who
    /// is in the cloud's folder there stays there.
    fn goes_in_panel(&self, path: &Path) -> bool {
        let Some((cloud, ..)) = self.panel_start(path) else {
            return false;
        };
        let in_tree = self.selected_tree_item() != 0
            && (self.panel_start(&self.current.borrow())).is_some_and(|(now, ..)| now == cloud);
        !in_tree
    }

    /// Goes to a folder in a cloud's branch, under Home, opening it as far as
    /// needed. Returns false if it can't be opened.
    fn go_in_panel(&self, path: &Path) -> bool {
        if !self.can_open(path) {
            self.leave_link();
            return false;
        }
        self.record_history(path);
        self.select_in_panel(path);
        if !recycle::same_path(&self.current.borrow(), path) || self.searching() {
            self.show_folder(path.to_path_buf());
        }
        self.update_buttons();
        true
    }

    /// Selects a folder in its cloud's branch, or the nearest one above
    /// it that is there.
    fn select_in_panel(&self, path: &Path) {
        if let Some((_, item, names)) = self.panel_start(path) {
            let (item, _) = self.open_branches((item, names));
            self.select_tree_item(item);
        }
    }

    /// Goes to a folder, or "This PC" for an empty path (from the address bar, Back, Forward or
    /// Up): selects it in the tree, which shows it and records it for Back. A folder the tree
    /// doesn't have, such as a hidden one or a network share, is shown directly, with its
    /// nearest ancestor in the tree selected. If it can't be opened, the user is told why, as in
    /// Explorer, everything stays as it was, and this returns false.
    fn go_to(&self, path: &Path) -> bool {
        if fs_model::is_home(path) {
            self.go_home();
            true
        } else if self.goes_in_panel(path) {
            self.go_in_panel(path)
        } else {
            self.go_to_in_tree(path)
        }
    }

    /// Whether a folder can be opened, before going there. If not, the user is told once the app
    /// is done with what it is doing, unless they gave up signing in. A folder that is shown
    /// already is left as it is, also if it can't be read any more.
    fn can_open(&self, path: &Path) -> bool {
        if self.looked_at.get()
            || !(fs_model::holds_files(path) || fs_model::is_server(path))
            || recycle::same_path(&self.current.borrow(), path)
        {
            return true;
        }
        let _busy = BusyCursor::for_folder(path);
        let look = || match fs_model::network_path(path).as_deref() {
            Some([server]) => network::shares(server).map(|_| ()),
            // This only reads the start of what is in it.
            _ => std::fs::read_dir(path)
                .map(|_| ())
                .map_err(|err| err.raw_os_error().unwrap_or_default() as u32),
        };
        let mut result = look();
        if let Err(error) = result
            && fs_model::wants_sign_in(path, error as i32)
            && let Some(names) = fs_model::network_path(path)
        {
            result = network::sign_in(self.main, &names).and_then(|()| look());
        }
        match result {
            Ok(()) => return true,
            Err(ERROR_CANCELLED) => {}
            Err(error) => {
                *self.unreachable.borrow_mut() = Some((path.to_path_buf(), error));
                unsafe { SetTimer(self.main, TIMER_UNREACHABLE, 1, None) };
            }
        }
        false
    }

    /// After a link or a cloud's folder was clicked that can't be opened: selects where we still are.
    fn leave_link(&self) {
        let caret = self.caret();
        if caret != 0 && !self.is_under_line(caret) {
            let quiet = self.quiet_select.replace(true);
            self.select_item(0);
            self.quiet_select.set(quiet);
            self.select_quick_link();
        }
    }

    /// Says why a folder couldn't be opened. A drive that is a folder on another computer is first
    /// connected again, by which Windows says itself what is wrong, as it does in Explorer. Called
    /// when `TIMER_UNREACHABLE` goes off, which it does again if this returns early.
    fn say_unreachable(&self) {
        if self.items_in_use() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_UNREACHABLE) };
        let Some((path, error)) = self.unreachable.take() else {
            return;
        };
        if let Some(root) = fs_model::drive_root(&path).filter(|root| drives::is_network(root)) {
            match network::reconnect(self.main, &root) {
                Err(ERROR_CANCELLED) => {
                    self.update_network_drive(&path);
                    return;
                }
                Ok(()) if std::fs::read_dir(&path).is_ok() => {
                    self.go_to(&path);
                    return;
                }
                _ => {}
            }
        }
        let text = wide(&fs_model::unreachable_text(&path, error as i32));
        let title = w!("RS File Explorer");
        unsafe { MessageBoxW(self.main, text.as_ptr(), title, MB_OK | MB_ICONERROR) };
    }

    /// `go_to` for a folder that the tree is to show.
    fn go_to_in_tree(&self, path: &Path) -> bool {
        if !self.can_open(path) {
            self.leave_link();
            return false;
        }
        let (item, exact) = self.open_tree_to(path);
        let selected = self.selected_tree_item();
        if exact && item != selected {
            let looked_at = self.looked_at.replace(true);
            self.select_tree_item(item);
            self.looked_at.set(looked_at);
            return true;
        }
        if recycle::same_path(&self.current.borrow(), path) && !self.searching() {
            return true;
        }
        self.record_history(path);
        if item != 0 && item != selected {
            self.quiet_select.set(true);
            self.select_tree_item(item);
            self.quiet_select.set(false);
        }
        self.show_folder(path.to_path_buf());
        self.update_buttons();
        true
    }

    /// Goes to the Home page. It isn't in the tree, which has nothing selected meanwhile.
    fn go_home(&self) {
        if self.at_home() {
            return;
        }
        let home = PathBuf::from(fs_model::HOME);
        self.record_history(&home);
        self.quiet_select.set(true);
        self.select_tree_item(0);
        self.quiet_select.set(false);
        self.show_folder(home);
        self.update_buttons();
    }

    /// Where we are now, for Back and Forward.
    fn place(&self) -> Place {
        let search = self.search.borrow();
        Place {
            path: self.current.borrow().clone(),
            search: search.as_ref().map(|search| search.query.clone()),
        }
    }

    /// Before going to `next`, puts the folder or search being left on the Back list.
    fn record_history(&self, next: &Path) {
        if self.moving_through_history.get() {
            return;
        }
        let previous = self.place();
        if previous.search.is_some() || !recycle::same_path(&previous.path, next) {
            self.back.borrow_mut().push(previous);
            self.forward.borrow_mut().clear();
        }
    }

    /// Back or Forward: `from` is the list to take a folder from, `to` the one the current
    /// folder goes onto.
    fn move_through_history(&self, back: bool) {
        let (from, to) = if back {
            (&self.back, &self.forward)
        } else {
            (&self.forward, &self.back)
        };
        let Some(place) = from.borrow_mut().pop() else {
            return;
        };
        to.borrow_mut().push(self.place());
        self.moving_through_history.set(true);
        if !self.go_to(&place.path) {
            self.moving_through_history.set(false);
            to.borrow_mut().pop();
            from.borrow_mut().push(place);
            return;
        }
        if let Some(query) = place.search {
            self.start_search(query);
        }
        self.moving_through_history.set(false);
        self.update_buttons();
    }

    fn go_back(&self) {
        self.move_through_history(true);
    }

    fn go_forward(&self) {
        self.move_through_history(false);
    }

    /// Greys out the buttons that have nowhere to go.
    fn update_buttons(&self) {
        let current = self.current.borrow().clone();
        let states = [
            (CMD_BACK, !self.back.borrow().is_empty()),
            (CMD_FORWARD, !self.forward.borrow().is_empty()),
            (CMD_UP, fs_model::up_from(&current).is_some()),
            (CMD_REFRESH, true),
        ];
        for (command, enabled) in states {
            send(
                self.toolbar,
                TB_ENABLEBUTTON,
                command as usize,
                enabled as isize,
            );
        }
    }

    /// Enables the toolbar's buttons that have something to act on.
    fn update_commands(&self) {
        let in_folder = !self.showing_roots();
        // Nothing can be put in the results of a search, or among the files on the Home page.
        let gathered = self.gathered();
        // Drives can't be cut or deleted. Nor can what is in a ZIP file, or be copied or renamed.
        let selected = in_folder
            && send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) > 0
            && !self.archived_selected();
        let can_rename = selected
            || self.showing_this_pc()
                && !self.searching()
                && send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) > 0;
        let can_copy = can_rename || self.shares_selected();
        let can_paste =
            in_folder && !gathered && unsafe { IsClipboardFormatAvailable(CF_HDROP as u32) } != 0;
        for (command, enabled) in [
            (CMD_NEW, in_folder && !gathered),
            (CMD_CUT, selected),
            (CMD_COPY, can_copy),
            (CMD_PASTE, can_paste),
            (CMD_RENAME, can_rename),
            (CMD_DELETE, selected),
            (CMD_SORT, !self.showing_linux() && !self.at_home()),
        ] {
            send(
                self.command_bar,
                TB_ENABLEBUTTON,
                command as usize,
                enabled as isize,
            );
        }
    }

    /// A click on the toolbar. As in Explorer, it acts on the contents pane, even if the
    /// keyboard is in the tree: on the selected items, or for Paste the folder being shown.
    fn run_command(&self, command: i32) {
        // Also finishes a name or path being typed, which may change the selection.
        unsafe { SetFocus(self.list) };
        if command == CMD_PASTE {
            if let Some(folder) = self.paste_destination(Target::CurrentFolder) {
                self.paste(&folder);
            }
            return;
        }
        let Some(target) = self.selected_target() else {
            return;
        };
        match command {
            CMD_CUT => self.copy(target, true),
            CMD_COPY => self.copy(target, false),
            CMD_RENAME => self.start_rename(target),
            CMD_DELETE => self.delete(target),
            _ => {}
        }
    }

    /// What the toolbar acts on: the selected items, by one of them. None if nothing is selected.
    fn selected_target(&self) -> Option<Target> {
        match self.list_target() {
            // The item the keyboard is on isn't selected, but others may be.
            Target::CurrentFolder => {
                let first = send(
                    self.list,
                    LVM_GETNEXTITEM,
                    usize::MAX,
                    LVNI_SELECTED as isize,
                );
                if first >= 0 {
                    Some(Target::Item(first as i32))
                } else {
                    self.selected_tile()
                }
            }
            target => Some(target),
        }
    }

    /// Where a button is on the toolbar.
    fn command_rect(&self, command: i32) -> RECT {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        send(
            self.command_bar,
            TB_GETRECT,
            command as usize,
            &mut rc as *mut _ as isize,
        );
        rc
    }

    /// Draws what is on the New, Sort, View, Search options or Close search button, over the
    /// background the toolbar gives it: an icon, the words and, if it drops down a menu, an
    /// arrow, as in Explorer. A toolbar draws all its text in one font, and these need three.
    fn paint_word_button(&self, draw: &NMCUSTOMDRAW, glyph: PCWSTR, text: PCWSTR) {
        let color = if draw.uItemState & CDIS_DISABLED != 0 {
            COLOR_GRAYTEXT
        } else {
            COLOR_BTNTEXT
        };
        let mut rect = draw.rc;
        // The Details button can be too narrow for its word.
        let has_word = rect.right - rect.left > self.px(COMMAND_WIDTH);
        rect.left += self.px(DROP_PAD);
        let icon = (self.fonts.get().icon, glyph, self.px(DROP_ICON));
        let word = (
            self.fonts.get().text,
            text,
            text_width(self.fonts.get().text, text),
        );
        let arrow = (self.fonts.get().arrow, w!("\u{E70D}"), self.px(DROP_ARROW));
        let drops_down = !matches!(draw.dwItemSpec as i32, CMD_CLOSE_SEARCH | CMD_DETAILS);
        let parts = [
            Some(icon),
            has_word.then_some(word),
            drops_down.then_some(arrow),
        ];
        if draw.dwItemSpec as i32 == CMD_DETAILS {
            let size = self.px(DROP_ICON);
            let top = (rect.top + rect.bottom - size) / 2;
            draw_icon(draw.hdc, &icons::DETAILS_PANE, rect.left, top, size);
        }
        unsafe {
            let saved = SaveDC(draw.hdc);
            SetBkMode(draw.hdc, TRANSPARENT as i32);
            SetTextColor(draw.hdc, GetSysColor(color));
            for (font, text, width) in parts.into_iter().flatten() {
                SelectObject(draw.hdc, font);
                DrawTextW(
                    draw.hdc,
                    text,
                    -1,
                    &mut rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP,
                );
                rect.left += width + self.px(DROP_GAP);
            }
            RestoreDC(draw.hdc, saved);
        }
    }

    /// The Sort button's menu: every column, shown or not, and the two directions, with a
    /// dot by the ones in use. As in Explorer, only the first columns are on the menu itself,
    /// and the others are under More. Group by has the same choices for the groups.
    fn sort_menu(&self) {
        // Finishes a name being typed, as sorting moves the items.
        unsafe { SetFocus(self.list) };
        let picked = unsafe {
            let menu = CreatePopupMenu();
            self.add_sorting(menu, 0);
            let groups = CreatePopupMenu();
            self.add_grouping(groups, 0);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_POPUP, groups as usize, w!("&Group by"));
            self.drop_menu(CMD_SORT, menu)
        };
        self.pick_sorting(picked);
    }

    /// The columns to sort by, and how many of them are on the menu itself. The first are Name, Date
    /// modified and Type or, for drives, Explorer's four columns. In Network there are no more than
    /// those.
    fn sorting_columns(&self) -> (&'static [Column], usize) {
        match self.page_kind.get() {
            Page::Network => (&Column::FOR_NETWORK[..], 4),
            Page::Server => (&Column::FOR_SERVER[..], 3),
            Page::Drives => (&Column::FOR_DRIVES[..], 4),
            _ => (Column::choices(self.searching()), 3),
        }
    }

    /// Adds what is on Sort by to a menu. `first` is added to the numbers that `pick_sorting` takes.
    unsafe fn add_sorting(&self, menu: HMENU, first: usize) {
        let (by, ascending) = self.sort.get();
        let (columns, on_menu) = self.sorting_columns();
        let has_more = columns.len() > on_menu;
        unsafe {
            let more = CreatePopupMenu();
            for (i, &column) in columns.iter().enumerate() {
                let menu = if i < on_menu { menu } else { more };
                let id = first + column as usize + 1;
                AppendMenuW(menu, MF_STRING, id, wide(self.title_of(column)).as_ptr());
            }
            if has_more {
                // Destroyed with the menu it is on.
                AppendMenuW(menu, MF_POPUP, more as usize, w!("&More"));
            } else {
                DestroyMenu(more);
            }
            // A column under More has a dot there, and More has one too.
            let used = columns.iter().position(|&column| column == by);
            let used = used.unwrap_or_default() as u32;
            let under_more = on_menu as u32;
            let last = under_more - !has_more as u32;
            CheckMenuRadioItem(menu, 0, last, used.min(under_more), MF_BYPOSITION);
            if used >= under_more {
                let last = columns.len() as u32 - 1 - under_more;
                CheckMenuRadioItem(more, 0, last, used - under_more, MF_BYPOSITION);
            }
            if has_more {
                // Here it can be found in every view, as only one has headings with a menu.
                AppendMenuW(more, MF_SEPARATOR, 0, null());
                let text = w!("&Choose details...");
                AppendMenuW(more, MF_STRING, first + CHOOSE_DETAILS, text);
            }
            let directions = (first + SORT_ASCENDING, first + SORT_DESCENDING);
            add_directions(menu, directions, Some(ascending));
        }
    }

    /// `add_sorting` for Group by.
    unsafe fn add_grouping(&self, menu: HMENU, first: usize) {
        let group_by = self.group_by.get();
        let first_group = first + GROUP;
        let none = first + GROUP_NONE;
        unsafe {
            for &column in self.sorting_columns().0 {
                let id = first_group + column as usize;
                AppendMenuW(menu, MF_STRING, id, wide(self.title_of(column)).as_ptr());
            }
            AppendMenuW(menu, MF_STRING, none, w!("(&None)"));
            let used = group_by.map_or(none, |(column, _)| first_group + column as usize);
            CheckMenuRadioItem(
                menu,
                first_group as u32,
                none as u32,
                used as u32,
                MF_BYCOMMAND,
            );
            let directions = (first + GROUP_ASCENDING, first + GROUP_DESCENDING);
            add_directions(menu, directions, group_by.map(|(_, ascending)| ascending));
        }
    }

    /// Does what was picked from Sort by or Group by, if anything was.
    fn pick_sorting(&self, picked: usize) {
        let (by, _) = self.sort.get();
        let group_by = self.group_by.get();
        match picked {
            0 => {}
            SORT_ASCENDING => self.sort_by(by, true),
            SORT_DESCENDING => self.sort_by(by, false),
            CHOOSE_DETAILS => self.choose_details(),
            GROUP_NONE => self.set_group_by(None),
            GROUP_ASCENDING | GROUP_DESCENDING => {
                let ascending = picked == GROUP_ASCENDING;
                self.set_group_by(group_by.map(|(column, _)| (column, ascending)));
            }
            GROUP.. => {
                let column = Column::ALL[picked - GROUP];
                if group_by.is_none_or(|(used, _)| used != column) {
                    self.set_group_by(Some((column, !column.starts_descending())));
                }
            }
            // The column it is already sorted by keeps its direction.
            _ => {
                let column = Column::ALL[picked - 1];
                if column != by {
                    self.sort_by(column, !column.starts_descending());
                }
            }
        }
    }

    /// The right-click menu of the empty space on the page of Network or of a computer there, which
    /// Explorer has these for. `in_old_style` is for Show more options, which Windows has nothing for:
    /// in Explorer it comes from the window. `by_keyboard` is for `menu_keys`.
    fn network_page_menu(&self, place: POINT, in_old_style: bool, by_keyboard: bool) {
        const MORE: i32 = 1;
        const UNDO: i32 = 2;
        const REFRESH: i32 = 3;
        const PASTE: i32 = 4;
        const VIEWS: usize = 100;
        const SORTING: usize = 200;
        let path = match self.page_kind.get() {
            Page::Network => PathBuf::from(network::SHELL_FOLDER),
            _ => self.current.borrow().clone(),
        };
        let kinds = vec![MenuItemKind::Background];
        let extensions = Extensions::ask(vec![path], kinds, self.icon_size());
        let undo = (self.history.borrow().last_done()).map(|last| last.menu_text());
        let mut menu_icons = MenuIcons::new(self.icon_size());
        let command = unsafe {
            let menu = CreatePopupMenu();
            let mut add_submenu = |text, glyph, fill: &dyn Fn(HMENU, &mut MenuIcons)| {
                let submenu = CreatePopupMenu();
                fill(submenu, &mut menu_icons);
                let position = GetMenuItemCount(menu) as u32;
                AppendMenuW(menu, MF_POPUP, submenu as usize, text);
                if !in_old_style {
                    menu_icons.add_unmarked(menu, position, MenuPicture::Glyph(glyph), true);
                }
            };
            add_submenu(w!("&View"), w!("\u{E8A9}"), &|menu, menu_icons| {
                self.add_views(menu, menu_icons, VIEWS)
            });
            add_submenu(w!("S&ort by"), w!("\u{E8CB}"), &|menu, _| {
                self.add_sorting(menu, SORTING)
            });
            add_submenu(w!("Grou&p by"), w!("\u{F168}"), &|menu, _| {
                self.add_grouping(menu, SORTING)
            });
            if in_old_style {
                AppendMenuW(menu, MF_STRING, REFRESH as usize, w!("R&efresh"));
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                AppendMenuW(menu, MF_STRING | MF_GRAYED, PASTE as usize, w!("&Paste"));
            }
            if let Some(text) = undo {
                if in_old_style {
                    AppendMenuW(menu, MF_STRING, UNDO as usize, text);
                } else {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    let picture = MenuPicture::Glyph(w!("\u{E7A7}"));
                    menu_icons.append(menu, UNDO, text, picture, true);
                }
            }
            let count = GetMenuItemCount(menu);
            extensions.add_to(menu, "", &mut || {});
            if GetMenuItemCount(menu) > count {
                InsertMenuW(menu, count as u32, MF_BYPOSITION | MF_SEPARATOR, 0, null());
            }
            if !in_old_style {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                let text = w!("Sho&w more options");
                let picture = MenuPicture::Glyph(w!("\u{E712}"));
                menu_icons.append(menu, MORE, text, picture, true);
            }
            let command = if in_old_style {
                let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
                TrackPopupMenu(menu, flags, place.x, place.y, 0, self.main, null())
            } else {
                let style = self.menu_style();
                menu_row::track(menu, MENU_ROW, vec![], style, place, self.main, by_keyboard)
            };
            extensions.run(command);
            DestroyMenu(menu);
            command
        };
        let above = |first: usize| usize::try_from(command).ok()?.checked_sub(first);
        match command {
            MORE => self.network_page_menu(place, true, false),
            UNDO => self.undo(),
            REFRESH => self.reload(),
            _ => {
                if let Some(picked) = above(SORTING).filter(|&picked| picked <= GROUP_DESCENDING) {
                    self.pick_sorting(picked);
                } else if let Some(view) = above(VIEWS).and_then(|n| View::from_number(n as u64)) {
                    self.set_view(view);
                }
            }
        }
    }

    /// The New button's menu. It is Windows' own, and so runs what is picked from it.
    fn show_new_menu(&self) {
        // Finishes a name being typed.
        unsafe { SetFocus(self.list) };
        let Some(new_menu) = self.new_menu_here() else {
            return;
        };
        unsafe {
            // It comes as a submenu.
            let menu = CreatePopupMenu();
            let submenu = new_menu.add_to(menu, 0);
            if !submenu.is_null() {
                *self.new_menu.borrow_mut() = Some(new_menu.clone());
                let command = self.track_under(CMD_NEW, submenu);
                new_menu.run(self.main, command);
                self.new_menu.take();
            }
            DestroyMenu(menu);
        }
    }

    /// Windows' New menu for the folder being shown, if things can be made there.
    fn new_menu_here(&self) -> Option<Rc<NewMenu>> {
        if self.gathered() {
            return None;
        }
        let folder = self.target_path(Target::CurrentFolder)?;
        fs_model::holds_files(&folder).then(|| NewMenu::new(&folder, on_new_item).map(Rc::new))?
    }

    /// Ctrl+Shift+N: makes a folder in the one being shown.
    fn new_folder(&self) {
        if let Some(new_menu) = self.new_menu_here() {
            new_menu.make_folder(self.main);
        }
    }

    /// Shows what was just made from the New menu, and starts naming it.
    fn show_new_item(&self) {
        let Some((path, edit)) = self.new_item.take() else {
            return;
        };
        if !path.exists() {
            return;
        }
        // A shortcut isn't to be named here, as Windows' wizard goes on to do that, or removes
        // it if cancelled. So there is no telling what Undo would have to take away.
        if edit {
            self.history.borrow_mut().did(UndoAction::Create {
                path: path.clone(),
                deleted: 0,
            });
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let made_in = self.new_in.take();
        if made_in.is_some_and(|folder| recycle::same_path(&folder, parent)) {
            // It was made from that folder's menu in the tree, perhaps while showing another folder.
            self.go_to(parent);
        }
        let folder = self.current.borrow().clone();
        if !recycle::same_path(&folder, parent) {
            return;
        }
        let Ok(entries) = self.read_folder(&folder, false) else {
            return;
        };
        self.sync_branch(&folder, &entries);
        self.replace_entries(self.prepare_entries(entries));
        let name = name.to_string_lossy();
        let mut index = self.select_entry(&name);
        if index.is_none() && !self.filters.borrow().is_empty() {
            // The filters leave it out, but it has to be seen to be named.
            self.clear_filters();
            self.apply_filters();
            index = self.select_entry(&name);
        }
        if let Some(index) = index
            && edit
        {
            self.start_rename(Target::Item(index as i32));
        }
    }

    /// Shows a menu under one of the toolbar's buttons, and destroys it. Returns the command
    /// picked, or 0 if none was.
    fn drop_menu(&self, under: i32, menu: HMENU) -> usize {
        let command = self.track_under(under, menu);
        unsafe { DestroyMenu(menu) };
        command
    }

    /// `drop_menu`, without destroying the menu.
    fn track_under(&self, under: i32, menu: HMENU) -> usize {
        let mut button = self.command_rect(under);
        unsafe {
            MapWindowPoints(
                self.command_bar,
                null_mut(),
                &mut button as *mut _ as *mut POINT,
                2,
            );
            // Or the button's tooltip could come up over the menu.
            let tooltips = send(self.command_bar, TB_GETTOOLTIPS, 0, 0) as HWND;
            send(tooltips, TTM_ACTIVATE, 0, 0);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
                button.left,
                button.bottom,
                0,
                self.main,
                null(),
            );
            send(tooltips, TTM_ACTIVATE, 1, 0);
            // A click on the button while its menu is open closes the menu, and would then
            // get to the button and open it again.
            let mut msg: MSG = std::mem::zeroed();
            if command <= 0
                && PeekMessageW(
                    &mut msg,
                    self.command_bar,
                    WM_LBUTTONDOWN,
                    WM_LBUTTONDOWN,
                    PM_NOREMOVE,
                ) != 0
                && PtInRect(&button, msg.pt) != 0
            {
                PeekMessageW(
                    &mut msg,
                    self.command_bar,
                    WM_LBUTTONDOWN,
                    WM_LBUTTONDOWN,
                    PM_REMOVE,
                );
            }
            command.max(0) as usize
        }
    }

    /// The Search options button's menu, with dots by where the results are from and by the
    /// filters in what was searched for. Picking another searches again, and is saved for later
    /// searches. File contents and System files are Windows' own settings, shared with Explorer.
    fn search_options_menu(&self) {
        const SUBFOLDERS: usize = 1;
        const FOLDER_ONLY: usize = 2;
        const FILE_CONTENTS: usize = 3;
        const SYSTEM_FILES: usize = 4;
        const INDEXED_LOCATIONS: usize = 5;
        // A hundred for each of `SEARCH_FILTERS`: not using it, and then its choices.
        const FILTER: usize = 100;
        // Finishes a name being typed.
        unsafe { SetFocus(self.list) };
        let Some(query) = self.place().search else {
            return;
        };
        let used = if query.subfolders {
            SUBFOLDERS
        } else {
            FOLDER_ONLY
        };
        let contents = options::FILE_CONTENTS.is_on();
        let system_files = options::SYSTEM_FILES.is_on();
        let mark = |on| if on { Mark::Dot } else { Mark::None };
        let mut menu_icons = MenuIcons::new(self.icon_size());
        let picked = unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, SUBFOLDERS, w!("&All subfolders"));
            menu_icons.add(menu, 0, &icons::ALL_SUBFOLDERS, mark(query.subfolders));
            // This PC itself has only drives, and Linux only distributions. (Those aren't what
            // is shown now, but where the search is.)
            let folder = self.current.borrow().clone();
            let has_files = !folder.as_os_str().is_empty() && !fs_model::is_linux_root(&folder);
            let grey = if !has_files { MF_GRAYED } else { 0 };
            AppendMenuW(menu, MF_STRING | grey, FOLDER_ONLY, w!("&Current folder"));
            menu_icons.add(menu, 1, &icons::CURRENT_FOLDER, mark(!query.subfolders));
            let (first, last) = (SUBFOLDERS as u32, FOLDER_ONLY as u32);
            CheckMenuRadioItem(menu, first, last, used as u32, MF_BYCOMMAND);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let icons = [&icons::DATE_MODIFIED, &icons::KIND, &icons::FILE_SIZE];
            for (i, (filter, icon)) in SEARCH_FILTERS.iter().zip(icons).enumerate() {
                let choices = CreatePopupMenu();
                let first = FILTER * (i + 1);
                let labels = filter.choices.iter().map(|(label, _)| *label);
                for (id, label) in (first..).zip([filter.any].into_iter().chain(labels)) {
                    AppendMenuW(choices, MF_STRING, id, wide(label).as_ptr());
                }
                // Something else can have been typed.
                let unused = filter.remove(&query.text) == query.text;
                let chosen = filter.chosen(&query.text).map(|choice| choice + 1);
                if let Some(chosen) = chosen.or(unused.then_some(0)) {
                    let last = first + filter.choices.len();
                    let chosen = first + chosen;
                    let [first, last, chosen] = [first, last, chosen].map(|id| id as u32);
                    CheckMenuRadioItem(choices, first, last, chosen, MF_BYCOMMAND);
                }
                let title = wide(filter.title);
                AppendMenuW(menu, MF_POPUP, choices as usize, title.as_ptr());
                menu_icons.add(menu, 3 + i as u32, icon, Mark::None);
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let settings = [
                (
                    FILE_CONTENTS,
                    w!("&File contents"),
                    &icons::FILE_CONTENTS,
                    contents,
                ),
                (
                    SYSTEM_FILES,
                    w!("S&ystem files"),
                    &icons::SYSTEM_FILES,
                    system_files,
                ),
            ];
            for (position, (id, label, icon, on)) in (7..).zip(settings) {
                let (checked, mark) = if on {
                    (MF_CHECKED, Mark::Tick)
                } else {
                    (MF_UNCHECKED, Mark::None)
                };
                AppendMenuW(menu, MF_STRING | checked, id, label);
                menu_icons.add(menu, position, icon, mark);
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let label = w!("C&hange indexed locations");
            AppendMenuW(menu, MF_STRING, INDEXED_LOCATIONS, label);
            menu_icons.add(menu, 10, &icons::INDEXED_LOCATIONS, Mark::None);
            self.drop_menu(CMD_SEARCH_OPTIONS, menu)
        };
        let setting = match picked {
            FILE_CONTENTS => Some((options::FILE_CONTENTS, !contents)),
            SYSTEM_FILES => Some((options::SYSTEM_FILES, !system_files)),
            _ => None,
        };
        if let Some((setting, on)) = setting {
            // Not worth a message if it can't be changed: the tick shows that it wasn't.
            if setting.set(on) {
                self.reload();
            }
            return;
        }
        if picked == INDEXED_LOCATIONS {
            self.run_windows_tool("control.exe", "/name Microsoft.IndexingOptions");
            return;
        }
        let mut options = options::load_search();
        let mut new = query.clone();
        match picked {
            0 => return,
            SUBFOLDERS | FOLDER_ONLY => {
                new.subfolders = picked == SUBFOLDERS;
                options.subfolders = new.subfolders;
            }
            _ => {
                let (index, choice) = (picked / FILTER - 1, (picked % FILTER).checked_sub(1));
                let filter = &SEARCH_FILTERS[index];
                new.text = match choice {
                    Some(choice) => filter.choose(&query.text, choice),
                    None => filter.remove(&query.text),
                };
                options.choices[index] = choice.map(|choice| choice as u8);
            }
        }
        options::save_search(options);
        if new.text.is_empty() {
            // The filter was all there was to search for.
            self.close_search();
            return;
        }
        if new != query {
            self.start_search(new);
        }
    }

    /// Adds the views to a menu, with a dot by the one in use. `first` is added to their numbers.
    unsafe fn add_views(&self, menu: HMENU, menu_icons: &mut MenuIcons, first: usize) {
        let shown = self.shown_view();
        // The Home page has only two, as in Explorer.
        let home = [View::Tiles, View::Content];
        let views = View::ALL.into_iter();
        let views = views.filter(|view| !self.at_home() || home.contains(view));
        unsafe {
            for (view, position) in views.zip(0..) {
                let text = wide(view.title());
                AppendMenuW(menu, MF_STRING, first + view as usize, text.as_ptr());
                let mark = if view == shown { Mark::Dot } else { Mark::None };
                menu_icons.add(menu, position, &icons::for_view(view), mark);
            }
            CheckMenuRadioItem(
                menu,
                (first + View::ALL[0] as usize) as u32,
                (first + View::ALL.len()) as u32,
                (first + shown as usize) as u32,
                MF_BYCOMMAND,
            );
        }
    }

    /// The View button's menu: Explorer's views, with a dot by the one in use, and what parts
    /// of the window to show, with a tick by those that are.
    fn view_menu(&self) {
        // The views' own numbers are far below these.
        const NAVIGATION_PANE: usize = 100;
        const COMPACT: usize = 101;
        const DETAILS_PANE: usize = 102;
        // Finishes a name being typed, as changing the view moves the items.
        if !self.at_home() || !self.files_closed() {
            unsafe { SetFocus(self.list) };
        }
        let options = self.options.get();
        let mut menu_icons = MenuIcons::new(self.icon_size());
        let picked = unsafe {
            let menu = CreatePopupMenu();
            self.add_views(menu, &mut menu_icons, 0);
            let show = CreatePopupMenu();
            let ticked = |on| if on { MF_CHECKED } else { MF_UNCHECKED };
            let tick = |on| if on { Mark::Tick } else { Mark::None };
            let pane = MF_STRING | ticked(options.navigation_pane);
            AppendMenuW(show, pane, NAVIGATION_PANE, w!("&Navigation pane"));
            menu_icons.add(
                show,
                0,
                &icons::NAVIGATION_PANE,
                tick(options.navigation_pane),
            );
            let details = MF_STRING | ticked(options.details_pane);
            AppendMenuW(
                show,
                details,
                DETAILS_PANE,
                w!("&Details pane\tAlt+Shift+P"),
            );
            menu_icons.add(show, 1, &icons::DETAILS_PANE, tick(options.details_pane));
            AppendMenuW(show, MF_SEPARATOR, 0, null());
            let compact = MF_STRING | ticked(options.explorer.compact);
            AppendMenuW(show, compact, COMPACT, w!("&Compact view"));
            menu_icons.add(show, 3, &icons::COMPACT, tick(options.explorer.compact));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            // Show has no icon in Explorer either.
            AppendMenuW(menu, MF_POPUP, show as usize, w!("S&how"));
            self.drop_menu(CMD_VIEW, menu)
        };
        if picked == DETAILS_PANE {
            self.toggle_details_pane();
            return;
        }
        if matches!(picked, NAVIGATION_PANE | COMPACT) {
            // The other options are saved with it.
            self.save_column_widths();
            let mut options = self.options.get();
            if picked == COMPACT {
                options.explorer.compact = !options.explorer.compact;
            } else {
                options.navigation_pane = !options.navigation_pane;
            }
            self.change_options(options);
            return;
        }
        if let Some(view) = View::from_number(picked as u64) {
            self.set_view(view);
        }
    }

    /// The See more button's menu, as Explorer has it. What it offers depends on what is
    /// selected in the contents pane; with nothing selected, it is for the folder being shown.
    fn more_menu(&self) {
        const UNDO: usize = 1;
        const REDO: usize = 2;
        const PIN: usize = 3;
        const COPY_PATH: usize = 4;
        const SELECT_ALL: usize = 5;
        const SELECT_NONE: usize = 6;
        const INVERT: usize = 7;
        const PROPERTIES: usize = 8;
        const OPTIONS: usize = 9;
        const CLEANUP: usize = 10;
        const OPTIMIZE: usize = 11;
        const ABOUT: usize = 12;
        // Finishes a name being typed, which may change the selection and what can be undone.
        unsafe { SetFocus(self.list) };
        let selected = self.selected_target();
        let target = selected.unwrap_or(Target::CurrentFolder);
        let pin_choice = self.pin_choice(target);
        let (can_undo, can_redo) = {
            let history = self.history.borrow();
            (history.last_done().is_some(), history.can_redo())
        };
        let any_items = !self.entries.borrow().is_empty();

        // Each part of the menu: its items' commands, texts and icons, and whether they can be
        // picked. A part with nothing in it is left out.
        let glyph = MenuPicture::Glyph;
        let drawn = MenuPicture::Drawn;
        let pin = pin_choice.as_ref().map(|choice| {
            let (text, picture) = pin_text(choice);
            (PIN, text, glyph(picture), true)
        });
        // Nor has Explorer it for a computer or a device in Network.
        let has_path = selected.filter(|&target| !self.has_only_shell_menu(target));
        let copy_path = has_path.map(|_| {
            let text = w!("Copy p&ath\tCtrl+Shift+C");
            (COPY_PATH, text, drawn(&icons::COPY_PATH), true)
        });
        let drive = self.drive_of(target);
        let tools = drive.as_deref().map_or((false, false), drive_tools);
        let cleanup = (CLEANUP, w!("&Cleanup"), glyph(w!("\u{EA99}")), true);
        let optimize = (OPTIMIZE, w!("Op&timize"), glyph(w!("\u{E9F5}")), true);
        let parts = [
            vec![
                (UNDO, w!("&Undo\tCtrl+Z"), glyph(w!("\u{E7A7}")), can_undo),
                (REDO, w!("&Redo\tCtrl+Y"), glyph(w!("\u{E7A6}")), can_redo),
            ],
            pin.into_iter().collect(),
            copy_path.into_iter().collect(),
            (tools.0.then_some(cleanup).into_iter())
                .chain(tools.1.then_some(optimize))
                .collect(),
            vec![
                (
                    SELECT_ALL,
                    w!("&Select all\tCtrl+A"),
                    drawn(&icons::SELECT_ALL),
                    any_items,
                ),
                (
                    SELECT_NONE,
                    w!("Select &none"),
                    drawn(&icons::SELECT_NONE),
                    selected.is_some(),
                ),
                (
                    INVERT,
                    w!("&Invert selection"),
                    drawn(&icons::INVERT_SELECTION),
                    any_items,
                ),
            ],
            vec![(
                PROPERTIES,
                w!("&Properties\tAlt+Enter"),
                glyph(w!("\u{E90F}")),
                (selected.is_some() || !self.at_home())
                    && !self.is_linux(target)
                    && !self.is_server(target),
            )],
            vec![
                (OPTIONS, w!("&Options"), glyph(w!("\u{E713}")), true),
                (ABOUT, w!("A&bout"), glyph(w!("\u{E946}")), true),
            ],
        ];
        let mut menu_icons = MenuIcons::new(self.icon_size());
        let picked = unsafe {
            let menu = CreatePopupMenu();
            let mut position = 0;
            for part in parts.into_iter().filter(|part| !part.is_empty()) {
                if position > 0 {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    position += 1;
                }
                for (command, text, picture, enabled) in part {
                    let flags = if enabled { MF_ENABLED } else { MF_GRAYED };
                    AppendMenuW(menu, MF_STRING | flags, command, text);
                    menu_icons.add_unmarked(menu, position, picture, enabled);
                    position += 1;
                }
            }
            self.drop_menu(CMD_MORE, menu)
        };
        match picked {
            UNDO => self.undo(),
            REDO => self.redo(),
            PIN => {
                if let Some(choice) = pin_choice {
                    self.change_pins(choice);
                }
            }
            COPY_PATH => self.copy_as_path(target),
            CLEANUP => {
                if let Some(drive) = drive {
                    // It takes "C:", without the backslash.
                    let arg = format!("/d {}", drive.trim_end_matches('\\'));
                    self.run_windows_tool("cleanmgr.exe", &arg);
                }
            }
            // Its window lists every drive, and can't be told which one to select.
            OPTIMIZE => self.run_windows_tool("dfrgui.exe", ""),
            SELECT_ALL => self.select_all(),
            SELECT_NONE => self.select_none(),
            INVERT => self.invert_selection(),
            PROPERTIES => self.show_properties(target),
            OPTIONS => self.show_options(),
            ABOUT => self.show_about(),
            _ => {}
        }
    }

    /// The root (`C:\`) of the one drive that a target is, if it is one.
    fn drive_of(&self, target: Target) -> Option<String> {
        if send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) > 1 {
            return None;
        }
        let path = self.target_path(target)?.to_string_lossy().into_owned();
        fs_model::is_drive_root(&path).then_some(path)
    }

    /// Starts one of the programs in Windows' System32 folder. Windows says so if it can't.
    fn run_windows_tool(&self, name: &str, arg: &str) {
        let program = wide(&expand_environment(&format!(
            "%SystemRoot%\\System32\\{name}"
        )));
        let arg = wide(arg);
        unsafe {
            ShellExecuteW(
                self.main,
                w!("open"),
                program.as_ptr(),
                arg.as_ptr(),
                null(),
                SW_SHOWNORMAL,
            )
        };
    }

    fn go_up(&self) {
        let parent = fs_model::up_from(&self.current.borrow());
        if let Some(parent) = parent {
            self.go_to(&parent);
        }
    }

    /// F5: searches again or, if there is no search, reads the folder again.
    fn reload(&self) {
        self.update_clouds();
        let search = self.place().search;
        match search {
            Some(query) => self.start_search(query),
            None => {
                self.refreshing.set(self.page_kind.get() == Page::Network);
                self.refresh()
            }
        }
    }

    /// Re-reads the folder being shown, both its branch in the tree and the contents pane. If
    /// that has the results of a search it is left alone: `refresh_results` is for those.
    fn refresh(&self) {
        if self.at_home() {
            // `show_quick_links` follows, and keeps the selection.
            self.read_quick_links();
            return;
        }
        let path = self.current.borrow().clone();
        let selected = self.selected_tree_item();
        if selected != 0 {
            self.reload_branch(selected);
        }
        // It can be in a cloud's branch too or, if it was opened there or from its link only (see
        // `open_quick_link`), not be selected in the tree, which may have it.
        for item in self.find_items(&path) {
            if item != selected {
                self.reload_branch(item);
            }
        }
        if !self.searching() {
            // The tree has gone elsewhere if this was Linux and its last distribution is gone.
            let path = self.current.borrow().clone();
            self.read_and_show(path, true);
        }
    }

    /// `refresh` after items came or went, with nothing selected: what was could be taken for them.
    fn refresh_unselected(&self) {
        self.refresh();
        if !self.at_home() {
            self.select_none();
        }
    }

    /// Re-reads a tree item's subfolders, keeping it open if it was. For "This PC", Linux and
    /// Network, looks for drives, distributions and computers that came or went.
    fn reload_branch(&self, item: HTREEITEM) {
        if item != 0 && item == self.network() {
            self.look_for_neighbours();
            return;
        }
        if item == self.this_pc() || item == self.linux() {
            self.sync_drives();
            self.sync_linux();
            return;
        }
        let was_open = tree_is_open(self.tree, item);
        send(
            self.tree,
            TVM_EXPAND,
            (TVE_COLLAPSE | TVE_COLLAPSERESET) as usize,
            item,
        );
        tree_set_has_children(self.tree, item, true);
        if was_open {
            // An open branch that had lost all its subfolders isn't closed above, and so
            // doesn't ask to be filled when it is opened.
            self.fill_branch(item);
            send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, item);
        }
        self.rows_changed();
    }

    /// After files changed in `folder`, updates whatever shows it: the contents pane if it
    /// is the folder being shown, and its branch in the tree. Returns false if the branch
    /// was left alone because the selected folder is inside it (re-reading it would move
    /// the selection).
    fn folder_changed(&self, folder: &Path) -> bool {
        let current = self.current.borrow().clone();
        if recycle::same_path(&current, folder) {
            self.refresh_unselected();
            return true;
        }
        if current.starts_with(folder) {
            return false;
        }
        for item in self.find_items(folder) {
            self.reload_branch(item);
        }
        true
    }

    // ---- Contents pane ----

    fn kind_for(&self, entry: &Entry) -> u32 {
        let page = self.page_kind.get();
        let key = if fs_model::is_drive_root(&entry.name) || page == Page::Network {
            // Noted by `sync_drives` or `note_neighbour`.
            entry.name.clone()
        } else if self.showing_linux() {
            "\\linux".to_owned()
        } else if page == Page::Server {
            if entry.is_dir { "\\share" } else { "\\printer" }.to_owned()
        } else if entry.is_dir {
            "\\folder".to_owned()
        } else {
            entry.extension()
        };
        if let Some(&k) = self.kind_by_ext.borrow().get(&key) {
            return k;
        }
        // USEFILEATTRIBUTES: the shell answers from the extension alone, without touching the disk.
        let (sample, attributes) = if entry.is_dir {
            (wide("folder"), FILE_ATTRIBUTE_DIRECTORY)
        } else {
            (wide(&format!("file.{key}")), FILE_ATTRIBUTE_NORMAL)
        };
        let mut info = shell_info(
            &sample,
            attributes,
            SHGFI_USEFILEATTRIBUTES | SHGFI_TYPENAME,
        );
        let mut type_name = from_wide(&info.szTypeName);
        match key.as_str() {
            "\\linux" => info.iIcon = self.distribution_icon(),
            "\\share" => {
                info.iIcon = stock_icon(SIID_SERVERSHARE).unwrap_or(self.folder_icon);
                "Share".clone_into(&mut type_name);
            }
            "\\printer" => {
                info.iIcon = stock_icon(SIID_PRINTERNET).unwrap_or(info.iIcon);
                "Printer".clone_into(&mut type_name);
            }
            _ => {}
        }
        if type_name.is_empty() {
            type_name = if key.is_empty() {
                "File".into()
            } else {
                format!("{} File", key.to_uppercase())
            };
        }
        let icon = self.row_icon(info.iIcon);
        let mut kinds = self.kinds.borrow_mut();
        let own_icons = !entry.is_dir && OWN_ICON_EXTENSIONS.contains(&key.as_str());
        kinds.push(Kind {
            icon,
            system_icon: info.iIcon,
            type_name,
            own_icons,
            extension: if entry.is_dir || key.is_empty() || key.starts_with('\\') {
                ExtensionShown::Always
            } else {
                extension_shown(&key)
            },
        });
        let k = (kinds.len() - 1) as u32;
        self.kind_by_ext.borrow_mut().insert(key, k);
        k
    }

    /// Index in `row_icons` of a system icon, copying it over the first time.
    fn row_icon(&self, system_index: i32) -> i32 {
        if let Some(&i) = self.row_icon_index.borrow().get(&system_index) {
            return i;
        }
        let i = unsafe { add_system_icon(system_index, self.icon_size(), self.row_icons.get()) };
        self.row_icon_index.borrow_mut().insert(system_index, i);
        i
    }

    fn read_folder(&self, path: &Path, folders_only: bool) -> std::io::Result<Vec<Entry>> {
        if path.as_os_str().is_empty() {
            return Ok(self.drive_entries());
        }
        if fs_model::is_home(path) {
            return Ok(self.home_files());
        }
        if fs_model::is_linux_root(path) {
            return Ok(linux_entries());
        }
        if fs_model::is_network_root(path) {
            return Ok(match folders_only {
                true => self.computers(),
                false => self.neighbour_entries(),
            });
        }
        if let Some([server]) = fs_model::network_path(path).as_deref() {
            return self.server_entries(server, folders_only);
        }
        fs_model::read_folder(
            path,
            folders_only,
            self.options.get().explorer.hidden_items(),
        )
    }

    /// Gets a new reading of the folder being shown ready to show: looks up its items'
    /// kinds, sets aside those the column filters leave out, and sorts the rest.
    fn prepare_entries(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        for entry in entries.iter_mut() {
            entry.kind = self.kind_for(entry);
        }
        self.filter_entries(entries)
    }

    fn show_folder(&self, path: PathBuf) {
        self.read_and_show(path, false);
    }

    /// `show_folder`, but if `keep_place` and the folder is the one being shown, what is selected and
    /// how far the list is scrolled stay as they are.
    fn read_and_show(&self, path: PathBuf, keep_place: bool) {
        let _busy = BusyCursor::for_folder(&path);
        // Watch before reading, so a change made in between isn't missed.
        self.watch_folder(&path);
        let searched = self.searching();
        self.end_search();
        // The filters are for one folder, as in Explorer, but stay when it is refreshed.
        if !recycle::same_path(&self.current.borrow(), &path) {
            self.clear_filters();
            unsafe { SetWindowTextW(self.search_box, w!("")) };
        }
        let mut result = self.read_folder(&path, false);
        if let Err(err) = &result
            && let Some(error) = err.raw_os_error()
            && fs_model::wants_sign_in(&path, error)
            && let Some(names) = fs_model::network_path(&path)
            && network::sign_in(self.main, &names).is_ok()
        {
            result = self.read_folder(&path, false);
        }
        let mut error = String::new();
        let entries = match result {
            Ok(entries) => entries,
            Err(err) => {
                error = format!("({err})");
                Vec::new()
            }
        };
        // Groups collapsed in another folder don't matter to this one.
        let same_folder = recycle::same_path(&self.current.borrow(), &path);
        let home = fs_model::is_home(&path);
        let page = match home {
            true => Page::Home,
            false if path.as_os_str().is_empty() => Page::Drives,
            false if fs_model::is_network_root(&path) => Page::Network,
            false if fs_model::is_server(&path) => Page::Server,
            false => Page::Folder,
        };
        let notice = self.notice_text();
        let turned = page != self.page_kind.get();
        if turned || !same_folder {
            // While they are still the folder's.
            self.save_column_widths();
        }
        self.set_in_cloud(&path);
        *self.current.borrow_mut() = path;
        if turned {
            self.set_page(page);
        }
        // It may be possible to read the folder now, and not the last time.
        let unknown = !self.address_error.borrow().is_empty();
        if turned || searched || !same_folder || unknown {
            let likely = || folder_views::likely_type(entries.iter());
            self.take_look(error.is_empty().then_some(&likely));
        }
        if page == Page::Drives {
            self.read_drives();
        }
        if page == Page::Network {
            self.set_neighbour_details();
        } else {
            // It comes back the next time.
            self.notice_closed.set(false);
        }
        if self.notice_text() != notice {
            self.layout();
        }
        let stays = same_folder && !turned && !searched && !unknown && error.is_empty();
        // What is in Network is looked for anew.
        if keep_place && stays && page != Page::Network {
            // Files can have other icons and pictures although nothing else about them changed.
            self.forget_pictures();
            self.replace_entries(self.prepare_entries(entries));
            unsafe { InvalidateRect(self.list, null(), 1) };
        } else {
            self.show_entries(entries, same_folder);
        }
        *self.address_error.borrow_mut() = error;
        let folder = self.current.borrow().clone();
        self.update_network_drive(&folder);
        self.set_crumbs();
        self.update_title();
        self.select_quick_link();
        if home && !self.opening.get() {
            // What is shown now may be out of date.
            self.read_quick_links();
        }
        if page == Page::Network && !self.is_looking() {
            self.look_for_neighbours();
        }
    }

    /// Has the icons, pictures and statuses in the list looked up again.
    fn forget_pictures(&self) {
        self.details.forget();
        self.file_icons.borrow_mut().clear();
        self.pictures.clear();
        self.statuses.leave();
        self.redraw_statuses();
    }

    /// Fills the contents pane anew, with nothing selected.
    fn show_entries(&self, entries: Vec<Entry>, keep_collapsed: bool) {
        let entries = self.prepare_entries(entries);
        let count = entries.len();
        let runs = self.group_runs(&entries);
        // Replacing the list frees the previous folder's entries.
        *self.entries.borrow_mut() = entries;
        self.forget_pictures();

        let mut none: LVITEMW = unsafe { std::mem::zeroed() };
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        send(
            self.list,
            LVM_SETITEMSTATE,
            usize::MAX,
            &none as *const _ as isize,
        );
        self.fit_names();
        self.groups.show(runs, keep_collapsed);
        self.groups.set_count(count, 0);
        self.arrange_columns(true);
        if self.at_home() {
            self.fill_page();
        }
        self.scroll_to_top();
        send(self.list, LVM_RESETEMPTYTEXT, 0, 0);
        unsafe { InvalidateRect(self.list, null(), 1) };
        self.update_status();
    }

    // ---- Changes made outside this window ----

    /// Asks the shell to send `message` when any of `events` happens in `folder`, as told by
    /// `sources`, or if `recursive`, in anything in it. Returns the number to stop it with, or 0 if
    /// it can't be watched.
    fn watch(
        &self,
        folder: &Path,
        recursive: bool,
        sources: i32,
        events: u32,
        message: u32,
    ) -> u32 {
        unsafe {
            let pidl = ILCreateFromPathW(wide_path(folder).as_ptr());
            if pidl.is_null() {
                return 0;
            }
            let entry = SHChangeNotifyEntry {
                pidl,
                fRecursive: recursive as i32,
            };
            let id = SHChangeNotifyRegister(
                self.main,
                sources | SHCNRF_NewDelivery,
                events as i32,
                message,
                1,
                &entry,
            );
            ILFree(pidl);
            id
        }
    }

    /// Has the shell say when a folder comes, goes or is renamed in any folder whose branch in the
    /// navigation pane has been read, and no longer in those whose branch is gone. Closed branches
    /// count too, as they aren't read again when they are opened again.
    ///
    /// Only the shell's own changes are asked for, which are those of Explorer, this app and most
    /// programs with windows. For the rest (`SHCNRF_InterruptLevel`) it would keep each folder
    /// open, and Windows then refuses to let other programs rename the folders above.
    /// `check_folders` finds what they did, when the user comes back from them.
    fn watch_branches(&self) {
        self.watching_branches.set(false);
        let mut folders = Vec::new();
        self.add_read_branches(tree_next(self.tree, TVGN_ROOT, 0), &mut folders);
        let mut old = self.branch_watches.take();
        let mut watches: Vec<BranchWatch> = Vec::new();
        for folder in folders {
            // One in a cloud can have two branches.
            if watches.iter().any(|watch| watch.folder == folder) {
                continue;
            }
            let watch = match old.iter().position(|watch| watch.folder == folder) {
                Some(index) => old.swap_remove(index),
                None => BranchWatch {
                    id: self.watch(
                        &folder,
                        false,
                        SHCNRF_ShellLevel,
                        FOLDER_EVENTS,
                        WM_BRANCH_CHANGED,
                    ),
                    change: self.last_change(&folder),
                    folder,
                },
            };
            watches.push(watch);
        }
        self.branch_watches.replace(watches);
        stop_watches(old);
    }

    /// Looks for changes in the branches of the navigation pane that the shell didn't tell of, such
    /// as those made in a command prompt. Called by `check_folders`.
    fn check_branches(&self) {
        let mut changed = Vec::new();
        for watch in self.branch_watches.borrow_mut().iter_mut() {
            let change = self.last_change(&watch.folder);
            if watch.change != change {
                watch.change = change;
                changed.push(watch.folder.clone());
            }
        }
        self.branches_event(changed);
    }

    /// Adds the folders of an item, those after it and those in them, if their branches have been
    /// read. This PC isn't a folder, asking about Linux could start it, and other computers may take
    /// long to answer.
    fn add_read_branches(&self, mut item: HTREEITEM, folders: &mut Vec<PathBuf>) {
        while item != 0 {
            let child = tree_next(self.tree, TVGN_CHILD, item);
            // One that is open without anything in it has lost its last folder.
            let is_elsewhere = item == self.linux() || item == self.network();
            if !is_elsewhere && (child != 0 || tree_is_open(self.tree, item)) {
                let path = self.item_path(item);
                if !path.as_os_str().is_empty() {
                    folders.push(path);
                }
                self.add_read_branches(child, folders);
            }
            item = tree_next(self.tree, TVGN_NEXT, item);
        }
    }

    /// Folders came, went or were renamed in these: update their branches in a moment, together
    /// with what else changes before then.
    fn branches_event(&self, folders: Vec<PathBuf>) {
        let mut changed = self.changed_branches.borrow_mut();
        let waiting = !changed.is_empty();
        for folder in folders {
            if !changed.contains(&folder) {
                changed.push(folder);
            }
        }
        if !waiting && !changed.is_empty() {
            unsafe {
                SetTimer(
                    self.main,
                    TIMER_BRANCHES_CHANGED,
                    FOLDER_CHANGED_DELAY,
                    None,
                )
            };
        }
    }

    /// Brings the branches in which something changed up to date. Called when
    /// `TIMER_BRANCHES_CHANGED` goes off, which it does again if this returns early.
    fn update_branches(&self) {
        if self.items_in_use() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_BRANCHES_CHANGED) };
        let changed = self.changed_branches.take();
        let current = self.current.borrow().clone();
        let above = |folder: &PathBuf| fs_model::names_under(&current, folder).is_some();
        if changed.iter().any(above)
            && let Err(err) = std::fs::metadata(&current)
            && err.kind() == std::io::ErrorKind::NotFound
        {
            self.leave_missing_folder(&current);
        }
        let selected = self.selected_tree_item();
        let in_panel = selected != 0 && !self.is_under_line(selected);
        // Removing the selected folder from the tree would select, and show, another one.
        let quiet = self.quiet_select.replace(true);
        for folder in changed {
            if self.find_items(&folder).is_empty() {
                continue;
            }
            if let Ok(folders) = self.read_folder(&folder, true) {
                self.sync_branch(&folder, &folders);
            }
        }
        if selected != 0 && self.selected_tree_item() != selected {
            // It is still there, but the name of a folder above it now has other capitals, say.
            let current = self.current.borrow().clone();
            if in_panel {
                self.select_in_panel(&current);
            } else {
                self.select_tree_item(self.open_tree_to(&current).0);
            }
        }
        self.quiet_select.set(quiet);
    }

    /// Asks the shell to say when something changes in `folder`, instead of in the folder
    /// watched before. This is what Explorer uses. The shell pauses its watching when it
    /// renames, moves or deletes a folder above, or a drive is ejected, which a directory
    /// handle of our own would block. (Other programs can be refused such a rename, as they
    /// can while Explorer shows the folder.)
    fn watch_folder(&self, folder: &Path) {
        self.stop_watching();
        if fs_model::is_home(folder) || fs_model::holds_only_roots(folder) {
            return;
        }
        let this_pc = folder.as_os_str().is_empty();
        // Of the drives, only that there is more or less free space on one.
        let events = match this_pc {
            true => SHCNE_FREESPACE,
            false => SHCNE_DISKEVENTS | SHCNE_DRIVEREMOVED | SHCNE_MEDIAREMOVED,
        };
        // The folder holding it is watched too, to notice this one being renamed or deleted.
        let sources = SHCNRF_InterruptLevel | SHCNRF_ShellLevel;
        if this_pc {
            let folder = Path::new("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
            let id = self.watch(folder, true, sources, events, WM_FOLDER_CHANGED);
            self.watches.set([id, 0]);
            return;
        }
        let watch = |path: &Path, message: u32| self.watch(path, false, sources, events, message);
        self.watches.set([
            watch(folder, WM_FOLDER_CHANGED),
            folder
                .parent()
                .map_or(0, |parent| watch(parent, WM_PARENT_CHANGED)),
        ]);
        self.shown_change.set(self.last_change(folder));
        self.look_again();
        // The notices aren't enough in OneDrive's folders: a file deleted in Explorer stayed.
        if cloud::holding(&self.clouds.borrow(), folder).is_some() {
            unsafe { SetTimer(self.main, TIMER_CLOUD_CHANGED, CLOUD_CHANGED_EVERY, None) };
        }
    }

    /// `cloud::last_change`, but None for a folder on a network, which may take long to answer,
    /// unless it is a cloud's.
    fn last_change(&self, folder: &Path) -> Option<i64> {
        let in_cloud = cloud::holding(&self.clouds.borrow(), folder).is_some();
        (in_cloud || is_local(folder)).then(|| cloud::last_change(folder))?
    }

    /// Notices a change in the folder being shown that Windows didn't tell of. Called when
    /// `TIMER_CLOUD_CHANGED` goes off, and by `check_folders`.
    fn check_shown_folder(&self) {
        if unsafe { IsIconic(self.main) } != 0 || self.watches.get()[0] == 0 {
            return;
        }
        let change = self.last_change(&self.current.borrow());
        if self.shown_change.replace(change) != change {
            self.folder_event(true);
        }
    }

    /// Notices changes in both panes that Windows didn't tell of.
    fn check_folders(&self) {
        self.check_shown_folder();
        self.check_branches();
    }

    /// Has `check_folders` look a few times in the next seconds. After the shell renames, makes or
    /// deletes something, here or in Explorer, Windows doesn't watch what other programs do for
    /// about three seconds, and can lose what they did meanwhile.
    fn look_again(&self) {
        self.looks_left.set(LOOKS);
        unsafe { SetTimer(self.main, TIMER_LOOK_AGAIN, LOOK_AGAIN_EVERY, None) };
    }

    fn stop_watching(&self) {
        for id in self.watches.replace([0; 2]) {
            if id != 0 {
                unsafe { SHChangeNotifyDeregister(id) };
            }
        }
        unsafe {
            KillTimer(self.main, TIMER_FOLDER_CHANGED);
            KillTimer(self.main, TIMER_CLOUD_CHANGED);
        }
        self.update_waiting.set(false);
        self.contents_changed.set(false);
    }

    /// Something changed in the folder being shown (or, if not `contents`, in the folder
    /// holding it): update in a moment. More changes before then don't put it off, so a
    /// long copy shows its progress.
    fn folder_event(&self, contents: bool) {
        if self.showing_this_pc() || fs_model::holds_only_roots(&self.current.borrow()) {
            // It isn't a folder that can be read again (see `read_drives`). This was about the
            // one shown before.
            return;
        }
        if contents {
            self.contents_changed.set(true);
        }
        if !self.update_waiting.replace(true) {
            // At most about a tenth of the time goes on reading a folder that keeps changing.
            let delay = (self.read_time.get().as_millis() as u32).saturating_mul(10);
            let delay = delay.clamp(FOLDER_CHANGED_DELAY, 30_000);
            unsafe { SetTimer(self.main, TIMER_FOLDER_CHANGED, delay, None) };
        }
    }

    /// Whether a name is being edited or files are being dragged over the window, during
    /// which list positions must not move.
    fn items_in_use(&self) -> bool {
        send(self.list, LVM_GETEDITCONTROL, 0, 0) != 0
            || self.naming_in_tree()
            || !self.drop_files.borrow().is_empty()
    }

    /// Whether the name of a folder in the tree is being edited.
    fn naming_in_tree(&self) -> bool {
        send(self.tree, TVM_GETEDITCONTROL, 0, 0) != 0
    }

    /// Brings the panes up to date after a change made outside this window, keeping the
    /// selection and scroll position. Called when `TIMER_FOLDER_CHANGED` goes off, which it
    /// does again if this returns early.
    fn update_changed_folder(&self) {
        if self.items_in_use() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_FOLDER_CHANGED) };
        self.update_waiting.set(false);
        let contents = self.contents_changed.replace(false);
        let folder = self.current.borrow().clone();
        if let Err(err) = std::fs::metadata(&folder) {
            if err.kind() == std::io::ErrorKind::NotFound {
                self.leave_missing_folder(&folder);
            }
            return;
        }
        if !contents {
            return;
        }
        // Before reading, so that a change made in between isn't missed.
        self.shown_change.set(self.last_change(&folder));
        if self.searching() {
            // Its subfolders aren't watched, so a change made in one by another app isn't seen.
            let started = Instant::now();
            if let Ok(folders) = self.read_folder(&folder, true) {
                self.sync_branch(&folder, &folders);
            }
            self.refresh_results(&[folder]);
            self.read_time.set(started.elapsed());
            return;
        }
        if !self.address_error.borrow().is_empty() {
            // It couldn't be read before; maybe it can now.
            self.show_folder(folder);
            return;
        }
        let started = Instant::now();
        let Ok(entries) = self.read_folder(&folder, false) else {
            return;
        };
        self.read_time.set(started.elapsed());
        self.sync_branch(&folder, &entries);
        self.replace_entries(self.prepare_entries(entries));
        self.refresh_statuses();
    }

    // ---- OneDrive ----

    /// Has the statuses in the Status column looked up again. The cloud's program tells the shell
    /// of changes to them, as it does Explorer.
    fn refresh_statuses(&self) {
        if self.in_cloud.get() || self.shows_tree_states() {
            self.statuses.expire();
            self.redraw_statuses();
        }
    }

    fn redraw_statuses(&self) {
        unsafe {
            if self.in_cloud.get() {
                InvalidateRect(self.list, null(), 0);
            }
            if self.shows_tree_states() {
                InvalidateRect(self.tree, null(), 0);
            }
        }
    }

    /// Whether the navigation pane has the statuses of OneDrive's folders too.
    fn shows_tree_states(&self) -> bool {
        let options = self.options.get();
        options.explorer.cloud_states
            && options.navigation_pane
            && self.clouds.borrow().iter().any(|cloud| cloud.on_demand)
    }

    /// Looks at them again now and then while they are shown, as nothing tells when OneDrive
    /// starts to upload or download something.
    fn watch_tree_states(&self) {
        unsafe {
            if self.shows_tree_states() {
                SetTimer(self.main, TIMER_TREE_STATES, TREE_STATES_EVERY, None);
            } else {
                KillTimer(self.main, TIMER_TREE_STATES);
            }
        }
    }

    /// Shows the statuses that were looked up.
    fn show_statuses(&self) {
        let (changed, syncing) = self.statuses.collect();
        if changed {
            self.redraw_statuses();
        }
        if syncing {
            unsafe { SetTimer(self.main, TIMER_SYNCING, 3000, None) };
        }
    }

    /// Draws an item's status in the Status column, as the icons Explorer has for it.
    fn paint_status(&self, dc: HDC, index: i32, cell: &RECT) {
        let status = {
            let entries = self.entries.borrow();
            let entry = entries.get(index as usize);
            entry.and_then(|entry| self.statuses.get(entry, &self.current.borrow()))
        };
        if let Some(status) = status {
            let left = cell.left + self.px(ITEM_PAD);
            draw_status(
                dc,
                status,
                self.fonts.get().icon,
                RECT { left, ..*cell },
                false,
            );
        }
    }

    /// The items a menu for `target` is about, with their file attributes, if all are in OneDrive
    /// or the like. Empty otherwise.
    fn cloud_items(&self, target: Target) -> Vec<(PathBuf, u32)> {
        let clouds = self.clouds.borrow();
        if clouds.is_empty() {
            return Vec::new();
        }
        let paths = match target {
            Target::Item(_) if self.archived_selected() => return Vec::new(),
            Target::Item(_) => self.selected_list_paths(),
            _ => self.target_path(target).into_iter().collect(),
        };
        if !(paths.iter()).all(|path| cloud::holding(&clouds, path).is_some()) {
            return Vec::new();
        }
        paths
            .into_iter()
            .map(|path| {
                let attributes = cloud::attributes(&path);
                (path, attributes)
            })
            .collect()
    }

    /// Changes whether items in OneDrive are kept on this device. That can take a while for a big
    /// folder, so a thread does it.
    fn keep_on_device(&self, items: Vec<(PathBuf, u32)>, how: Keep) {
        let window = self.main as usize;
        std::thread::spawn(move || {
            let mut all_done = true;
            let mut folders: Vec<PathBuf> = Vec::new();
            for (path, _) in &items {
                all_done &= cloud::keep(path, how);
                if let Some(folder) = path.parent()
                    && !folders.iter().any(|other| other == folder)
                {
                    folders.push(folder.to_path_buf());
                }
            }
            for folder in &folders {
                notify_changed(folder);
            }
            if !all_done {
                unsafe { PostMessageW(window as HWND, WM_KEEP_FAILED, 0, 0) };
            }
        });
    }

    /// Says that `keep_on_device` failed. Called when `TIMER_KEEP_FAILED` goes off, which it does
    /// again if this returns early.
    fn say_keep_failed(&self) {
        if self.items_in_use() || self.options_open.get() {
            return;
        }
        unsafe {
            KillTimer(self.main, TIMER_KEEP_FAILED);
            let text = w!("Windows couldn't change this for every item.");
            let title = w!("RS File Explorer");
            MessageBoxW(self.main, text, title, MB_OK | MB_ICONERROR);
        }
    }

    /// The folder being shown was deleted or renamed: goes to the nearest folder above it
    /// that is still there. If there is none (its drive was unplugged), says so.
    fn leave_missing_folder(&self, folder: &Path) {
        let Some(above) = folder.ancestors().skip(1).find(|p| p.is_dir()) else {
            self.show_folder(folder.to_path_buf());
            return;
        };
        // Not recorded for Back, which would only lead to the missing folder.
        let moving = self.moving_through_history.replace(true);
        self.go_to(above);
        self.moving_through_history.set(moving);
        let entries = self.entries.borrow().clone();
        self.sync_branch(above, &entries);
    }

    /// Shows a new reading of the folder being shown, keeping the selected items, the
    /// focused one (or, if it is gone, the one after it) and the scroll position. Does nothing if
    /// nothing changed.
    fn replace_entries(&self, entries: Vec<Entry>) {
        // Which groups the drives and what is in Network are in depends on more than their entries.
        let more = matches!(self.page_kind.get(), Page::Drives | Page::Network);
        if *self.entries.borrow() == entries && !more {
            return;
        }
        let next = |from: isize, flags: u32| {
            send(self.list, LVM_GETNEXTITEM, from as usize, flags as isize)
        };
        let mut selected = Vec::new();
        let mut index = next(-1, LVNI_SELECTED);
        while index >= 0 {
            selected.push(index as usize);
            index = next(index, LVNI_SELECTED);
        }
        let focused = next(-1, LVNI_FOCUSED);
        // Where a Shift+click selects from.
        let mark = send(self.list, LVM_GETSELECTIONMARK, 0, 0);
        let in_rows = matches!(self.view.get(), View::Details | View::Content);
        let old_count = self.entries.borrow().len();
        let top = if in_rows && old_count > 0 {
            self.first_in_sight(old_count)
        } else {
            0
        };
        let top_place = self.item_rect(top as i32, LVIR_BOUNDS).top;

        let new_place = fs_model::new_positions(&self.entries.borrow(), &entries);
        let moved = |index: isize| {
            let index = usize::try_from(index).ok()?;
            new_place.get(index).copied().flatten()
        };
        let nearest = |index: isize| {
            let index = usize::try_from(index).ok()?;
            fs_model::nearest_left(&new_place, index)
        };
        // A file that changed may have a new icon.
        {
            let old = self.entries.borrow();
            let mut icons = self.file_icons.borrow_mut();
            for (entry, place) in old.iter().zip(&new_place) {
                if place.is_none_or(|i| entries[i] != *entry) {
                    icons.remove(&entry.name);
                    self.pictures.forget(&entry.name);
                }
            }
        }
        let count = entries.len();
        let runs = self.group_runs(&entries);
        *self.entries.borrow_mut() = entries;
        self.fit_names();
        // The control can work out how far it can scroll in any of what follows.
        self.groups.lift(true);
        send(self.list, WM_SETREDRAW, 0, 0);
        self.groups.show(runs, true);
        self.groups
            .set_count(count, LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL);
        self.arrange_columns(true);
        if self.at_home() {
            // The list is as tall as what is in it.
            self.fill_page();
        }

        // The list keeps its selection by position, so it is only wrong if items moved.
        let states = selected
            .iter()
            .map(|&i| (i as isize, LVIS_SELECTED))
            .chain((focused >= 0).then_some((focused, LVIS_FOCUSED)));
        let states: Vec<_> = states.collect();
        if states.iter().any(|&(i, _)| moved(i) != Some(i as usize)) {
            let set = |index: usize, state: u32, mask: u32| {
                let mut item: LVITEMW = unsafe { std::mem::zeroed() };
                item.state = state;
                item.stateMask = mask;
                let item = &item as *const _ as isize;
                send(self.list, LVM_SETITEMSTATE, index, item);
            };
            set(usize::MAX, 0, LVIS_SELECTED | LVIS_FOCUSED);
            for (index, state) in states {
                let place = match state {
                    LVIS_FOCUSED => nearest(index),
                    _ => moved(index),
                };
                if let Some(index) = place {
                    set(index, state, state);
                }
            }
        }
        if mark >= 0 {
            let mark = moved(mark).map_or(-1, |i| i as isize);
            send(self.list, LVM_SETSELECTIONMARK, 0, mark);
        }

        // Keep the same item at the top, unless the list was scrolled all the way up. The
        // views that aren't in rows stay scrolled where they were.
        if top > 0 && count > 0 {
            let wanted = nearest(top as isize).unwrap_or(top).min(count - 1);
            if !self.groups.is_hidden(wanted) {
                let distance = self.item_rect(wanted as i32, LVIR_BOUNDS).top - top_place;
                send(self.list, LVM_SCROLL, 0, distance as isize);
            }
        }
        send(self.list, WM_SETREDRAW, 1, 0);
        self.groups.lift(false);
        unsafe { InvalidateRect(self.list, null(), 1) };
        self.update_status();
    }

    /// Adds and removes subfolders in `folder`'s branch of the tree, if it has been opened,
    /// to match `entries`. Unlike `reload_branch`, leaves the branches under it open.
    fn sync_branch(&self, folder: &Path, entries: &[Entry]) {
        for item in self.find_items(folder) {
            self.sync_item(item, folder, entries);
        }
    }

    /// `sync_branch` for a folder whose tree item is known.
    fn sync_item(&self, item: HTREEITEM, folder: &Path, entries: &[Entry]) {
        // Subfolders the branch doesn't have yet.
        let mut missing: HashMap<&str, &Entry> = entries
            .iter()
            .filter(|e| e.is_dir)
            .map(|e| (e.name.as_str(), e))
            .collect();
        // As in Explorer, Network can always be opened, to look for some.
        let has_branch = !missing.is_empty() || fs_model::is_network_root(folder);
        tree_set_has_children(self.tree, item, has_branch);
        let mut child = tree_next(self.tree, TVGN_CHILD, item);
        if child == 0 && !tree_is_open(self.tree, item) {
            // Not opened yet: `fill_branch` reads it when it is. (One that is open without
            // anything in it had lost all its subfolders, and so shows a new one at once.)
            return;
        }
        while child != 0 {
            let next = tree_next(self.tree, TVGN_NEXT, child);
            let (name, was_hidden) = tree_item(self.tree, child);
            match missing.remove(name.as_str()) {
                None => {
                    send(self.tree, TVM_DELETEITEM, 0, child);
                }
                Some(entry) if entry.hidden as isize != was_hidden => {
                    let hidden = entry.hidden;
                    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
                    tv.mask = TVIF_PARAM;
                    tv.hItem = child;
                    tv.lParam = hidden as isize;
                    send(self.tree, TVM_SETITEMW, 0, &tv as *const _ as isize);
                    tree_set_faded(self.tree, child, hidden || self.is_cut(&folder.join(name)));
                }
                Some(_) => {}
            }
            child = next;
        }
        self.rows_changed();
        if missing.is_empty() {
            return;
        }
        for entry in missing.into_values() {
            self.insert_folder(item, folder, entry);
        }
        send(self.tree, TVM_SORTCHILDREN, 0, item);
    }

    // ---- Quick access ----

    /// Starts or stops showing the Quick access links, as the options say. The links are read
    /// and watched while it is off too, for the taskbar's list (`jump_list`).
    fn update_quick_access(&self) {
        if self.quick_watch.get() == 0 {
            self.quick_watch
                .set(quick::watch(self.main, WM_QUICK_CHANGED));
        }
        self.fill_quick_panel();
        self.read_quick_links();
    }

    /// Looks again at which clouds are set up, and brings the tree up to date with them.
    fn update_clouds(&self) {
        let clouds = cloud::clouds();
        if *self.clouds.borrow() != clouds {
            *self.clouds.borrow_mut() = clouds;
            // Has them put in anew, and not only the links.
            self.remove_roots(|param| matches!(param, HOME_LINK) || is_cloud(param));
            self.fill_quick_panel();
            self.watch_tree_states();
            // The folder being shown may be in one.
            self.set_crumbs();
        }
    }

    /// Starts reading the links again. `show_quick_links` follows.
    fn read_quick_links(&self) {
        unsafe { KillTimer(self.main, TIMER_QUICK_CHANGED) };
        self.files_stale.set(false);
        quick::start_reading(self.main, WM_QUICK_READ, self.options.get().privacy);
    }

    /// Shows the links and files that were read, if they changed. Called when
    /// `TIMER_QUICK_LINKS` goes off.
    fn show_quick_links(&self) {
        // Rows that come or go in the tree would end the naming of one there.
        if self.at_home() && self.items_in_use() || self.naming_in_tree() {
            unsafe { SetTimer(self.main, TIMER_QUICK_LINKS, FOLDER_CHANGED_DELAY, None) };
            return;
        }
        unsafe { KillTimer(self.main, TIMER_QUICK_LINKS) };
        let found = quick::take();
        if let Some(links) = found.links {
            let old = self.quick_links.replace(links);
            let same = quick::keep_dates(&mut self.quick_links.borrow_mut(), &old);
            if same {
                // Only their dates can have changed.
                unsafe { InvalidateRect(self.tiles, null(), 0) };
            } else {
                self.fill_quick_panel();
                self.fill_tiles();
            }
        }
        if let Some(files) = found.files {
            *self.recent.borrow_mut() = files.recent;
            *self.favourites.borrow_mut() = files.favourites;
            self.files_read.set(true);
            if self.at_home() {
                self.replace_entries(self.prepare_entries(self.home_files()));
                send(self.list, LVM_RESETEMPTYTEXT, 0, 0);
            }
        }
    }

    /// Takes away outermost items, by their lParams. If the selected one is among them or in one,
    /// nothing is selected then.
    fn remove_roots(&self, which: fn(isize) -> bool) {
        self.mark_item(0);
        let caret = self.caret();
        if caret != 0 && which(self.root_of(caret)) {
            // Or the control would select another.
            self.select_item(0);
        }
        let mut item = tree_next(self.tree, TVGN_ROOT, 0);
        while item != 0 {
            let next = tree_next(self.tree, TVGN_NEXT, item);
            if which(tree_item(self.tree, item).1) {
                send(self.tree, TVM_DELETEITEM, 0, item);
            }
            item = next;
        }
    }

    /// Adds a row that only has a line across it. Returns its item.
    fn insert_line(&self, after: HTREEITEM, param: isize) -> HTREEITEM {
        let item = tree_insert(self.tree, TVI_ROOT, after, "", 0, 0, param);
        tree_set_has_children(self.tree, item, false);
        item
    }

    /// Puts Home, OneDrive and, unless the options say not to, the Quick access links at the top
    /// of the pane: the pinned ones and then those to folders used often. If they were there
    /// before, only the links are done again, so the branches under OneDrive stay open.
    fn fill_quick_panel(&self) {
        let links = if self.options.get().quick_access {
            self.quick_links.borrow().clone()
        } else {
            Vec::new()
        };
        // What is under them moves: keep the selected folder in sight, unless it had been
        // scrolled out of it. And don't leave Home just out of sight.
        let selected = self.selected_tree_item();
        let in_sight = selected != 0 && self.tree_item_in_sight(selected);
        let first = tree_next(self.tree, TVGN_FIRSTVISIBLE, 0);
        let first_root = (first != 0 && tree_next(self.tree, TVGN_PARENT, first) == 0)
            .then(|| tree_item(self.tree, first).1);
        let at_top = first == tree_next(self.tree, TVGN_ROOT, 0);
        send(self.tree, WM_SETREDRAW, 0, 0);
        self.remove_roots(|param| param == LINE_LINK || param >= 0);
        let mut after = self.root(HOME_LINK);
        if after == 0 {
            let home = self.row_icon(home_icon().unwrap_or(self.folder_icon));
            after = tree_insert(
                self.tree, TVI_ROOT, TVI_FIRST, "Home", home, home, HOME_LINK,
            );
            tree_set_has_children(self.tree, after, false);
            let clouds = self.clouds.borrow().clone();
            for (index, cloud) in clouds.iter().enumerate().filter(|(_, cloud)| cloud.pinned) {
                let icon = self.row_icon(cloud.icon);
                let param = CLOUD_LINK - index as isize;
                after = tree_insert(self.tree, TVI_ROOT, after, &cloud.name, icon, icon, param);
            }
        } else {
            // The last of the clouds, if there are any.
            loop {
                let next = tree_next(self.tree, TVGN_NEXT, after);
                if next == 0 || !is_cloud(tree_item(self.tree, next).1) {
                    break;
                }
                after = next;
            }
        }
        if !links.is_empty() {
            after = self.insert_line(after, LINE_LINK);
        }
        for (index, link) in links.iter().enumerate() {
            let icon = self.row_icon(link.icon);
            let param = index as isize;
            after = tree_insert(self.tree, TVI_ROOT, after, &link.name, icon, icon, param);
            tree_set_has_children(self.tree, after, false);
        }
        self.select_quick_link();
        if self.caret() == 0 {
            // The link that showed where we are may have been unpinned.
            self.select_shown_folder();
        }
        send(self.tree, WM_SETREDRAW, 1, 0);
        // Selecting a link scrolled to it.
        let first = match first_root {
            _ if at_top => tree_next(self.tree, TVGN_ROOT, 0),
            Some(param) => self.root(param),
            None => first,
        };
        if first != 0 {
            send(self.tree, TVM_SELECTITEM, TVGN_FIRSTVISIBLE as usize, first);
        }
        if in_sight {
            send(self.tree, TVM_ENSUREVISIBLE, 0, selected);
        }
        self.rows_changed();
    }

    /// Has the tree drawn anew when it may have got a scroll bar or lost it, which moves the pins.
    fn rows_changed(&self) {
        unsafe { InvalidateRect(self.tree, null(), 1) };
        self.branches_changed();
    }

    /// Has `watch_branches` look at what the tree has now, once this is done with it.
    fn branches_changed(&self) {
        if !self.watching_branches.replace(true) {
            unsafe { PostMessageW(self.main, WM_WATCH_BRANCHES, 0, 0) };
        }
    }

    /// Highlights an item besides the selected one, or none if it is 0: for a folder that has a
    /// link, the other of the two.
    fn mark_item(&self, item: HTREEITEM) {
        let caret = self.caret();
        let set = |item: HTREEITEM, state: u32| {
            let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
            tv.mask = TVIF_STATE;
            tv.hItem = item;
            tv.stateMask = TVIS_SELECTED;
            tv.state = state;
            send(self.tree, TVM_SETITEMW, 0, &tv as *const _ as isize);
        };
        let old = self.marked_item.replace(item);
        if old != 0 && old != item && old != caret {
            set(old, 0);
        }
        if item != 0 && item != caret {
            set(item, TVIS_SELECTED);
        }
    }

    /// Whether all of a tree item is within the visible part of the tree.
    fn tree_item_in_sight(&self, item: HTREEITEM) -> bool {
        let mut pane: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.tree, &mut pane) };
        tree_item_rect(self.tree, item, false)
            .is_some_and(|row| row.top >= 0 && row.bottom <= pane.bottom)
    }

    /// Selects the link to the folder being shown, or else its item in the tree, unless that is
    /// where the user is already. If links are to be shown in the tree, the other of the two is
    /// highlighted as well.
    fn select_quick_link(&self) {
        let current = self.current.borrow().clone();
        let place = {
            let links = self.quick_links.borrow();
            let same = |path: &Path| recycle::same_path(path, &current);
            let link = links.iter().position(|link| same(&link.path));
            let home = fs_model::is_home(&current).then_some(HOME_LINK);
            let clouds = self.clouds.borrow();
            let cloud = clouds
                .iter()
                .position(|cloud| cloud.pinned && same(&cloud.path));
            home.or(cloud.map(|index| CLOUD_LINK - index as isize))
                .or(link.map(|index| index as isize))
        };
        let link = place.map_or(0, |place| self.root(place));
        let caret = self.caret();
        let in_branch = tree_next(self.tree, TVGN_PARENT, caret) != 0
            && recycle::same_path(&self.item_path(caret), &current);
        let stays = self.selected_tree_item() != 0 || caret != 0 && in_branch;
        if !stays {
            let item = match (link, self.nearest_in_panel()) {
                (0, 0) => self.find_tree_item(&current),
                (0, item) => item,
                (link, _) => link,
            };
            let quiet = self.quiet_select.replace(true);
            self.select_item(item);
            self.quiet_select.set(quiet);
        }
        let caret = self.caret();
        let is_quick = link != 0 && tree_item(self.tree, link).1 >= 0;
        let other = if !self.options.get().link_in_tree || link == 0 || caret == link && !is_quick {
            0
        } else if caret == link {
            let items = self.find_items(&current);
            // In its cloud, if it has two.
            items.into_iter().rfind(|&item| item != link).unwrap_or(0)
        } else {
            link
        };
        self.mark_item(other);
    }

    /// Opens the tree, or the branch of OneDrive, to the folder that the selected link leads to.
    /// The pane isn't scrolled so far that the link itself goes out of sight.
    fn show_beside_link(&self, path: &Path) {
        let link = self.caret();
        let first = tree_next(self.tree, TVGN_FIRSTVISIBLE, 0);
        send(self.tree, WM_SETREDRAW, 0, 0);
        let (item, _) = match self.panel_start(path) {
            Some((_, item, names)) => self.open_branches((item, names)),
            None => self.open_tree_to(path),
        };
        send(self.tree, WM_SETREDRAW, 1, 0);
        // Opening a branch can scroll to what is in it.
        send(self.tree, TVM_SELECTITEM, TVGN_FIRSTVISIBLE as usize, first);
        let mut pane: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.tree, &mut pane) };
        let row = |item| tree_item_rect(self.tree, item, false);
        if let (Some(link), Some(folder)) = (row(link), row(item)) {
            let up = (folder.bottom - pane.bottom).max(0);
            let down = (-folder.top).max(0);
            if link.top >= up && link.bottom + down <= pane.bottom {
                send(self.tree, TVM_ENSUREVISIBLE, 0, item);
            }
        }
        self.rows_changed();
    }

    /// The folder being shown in its cloud's branch, or the nearest one above it that
    /// can be seen there without opening anything. 0 if it isn't in a cloud.
    fn nearest_in_panel(&self) -> HTREEITEM {
        let Some((_, mut item, names)) = self.panel_start(&self.current.borrow()) else {
            return 0;
        };
        for name in names {
            let child = match tree_is_open(self.tree, item) {
                true => self.find_child(item, &name),
                false => 0,
            };
            if child == 0 {
                break;
            }
            item = child;
        }
        item
    }

    /// Selects the folder being shown in the tree, if it was only opened from its link, or in its
    /// cloud's branch.
    fn select_shown_folder(&self) {
        let current = self.current.borrow().clone();
        if current.as_os_str().is_empty()
            || fs_model::is_home(&current)
            || self.selected_tree_item() != 0
        {
            return;
        }
        if self.goes_in_panel(&current) {
            self.select_in_panel(&current);
            return;
        }
        self.quiet_select.set(true);
        let (item, _) = self.open_tree_to(&current);
        if item != 0 {
            self.select_tree_item(item);
        }
        self.quiet_select.set(false);
        self.select_quick_link();
    }

    /// The status to show for an item of the tree. None if it isn't in OneDrive or the like, or
    /// the options say not to.
    fn tree_status(&self, item: HTREEITEM) -> Option<CloudStatus> {
        if !self.shows_tree_states() {
            return None;
        }
        let path = self.target_path(self.target_of(item)?)?;
        cloud::holding(&self.clouds.borrow(), &path)?;
        self.statuses.of_folder(path)
    }

    /// Draws the status of a folder in OneDrive over the bottom left corner of its icon, once
    /// the tree has drawn that.
    fn paint_badge(&self, draw: &NMTVCUSTOMDRAW) {
        let item = draw.nmcd.dwItemSpec as HTREEITEM;
        let Some(status) = self.tree_status(item) else {
            return;
        };
        let Some(name) = tree_item_rect(self.tree, item, true) else {
            return;
        };
        let icon = self.icon_size();
        // The tree leaves 3 pixels between an icon and its name.
        let left = name.left - 3 - icon;
        let top = (name.top + name.bottom - icon) / 2;
        // It sticks out from the corner as far as Explorer's does.
        let (size, x, bottom) = (
            self.px(BADGE_SIZE),
            left - self.px(7.0),
            top + self.px(19.0),
        );
        let place = RECT {
            left: x,
            top: bottom - size,
            right: x + size,
            bottom,
        };
        draw_status(draw.nmcd.hdc, status, self.fonts.get().badge, place, true);
    }

    /// Draws the pin of a pinned link at the right-hand end of its row in the tree, once the
    /// tree has drawn the rest.
    fn paint_pin(&self, draw: &NMTVCUSTOMDRAW) {
        let dc = draw.nmcd.hdc;
        let item = draw.nmcd.dwItemSpec as HTREEITEM;
        let pinned = match self.target_of(item) {
            Some(Target::Quick(index)) => {
                (self.quick_links.borrow().get(index)).is_some_and(|link| link.pinned)
            }
            _ => false,
        };
        if !pinned {
            return;
        }
        let mut client: RECT = unsafe { std::mem::zeroed() };
        // Where the row ends when not scrolled sideways, as that moves what is drawn.
        let scrolled = unsafe {
            GetClientRect(self.tree, &mut client);
            GetScrollPos(self.tree, SB_HORZ)
        };
        let row = RECT {
            left: -scrolled,
            right: client.right - scrolled,
            ..draw.nmcd.rc
        };
        let mut space = RECT {
            left: row.right - self.px(PIN_SPACE),
            ..row
        };
        let name_end = tree_item_rect(self.tree, item, true).map_or(0, |name| name.right);
        unsafe {
            if name_end > space.left {
                // Too long a name runs under it: draw the row's background over its end.
                FillRect(dc, &space, GetSysColorBrush(COLOR_WINDOW));
                let on = |state| draw.nmcd.uItemState & state != 0;
                let state = match (on(CDIS_SELECTED), on(CDIS_HOT)) {
                    (true, true) => TREIS_HOTSELECTED,
                    (true, false) if GetFocus() == self.tree => TREIS_SELECTED,
                    (true, false) => TREIS_SELECTEDNOTFOCUS,
                    (false, true) => TREIS_HOT,
                    (false, false) => TREIS_NORMAL,
                };
                let theme = OpenThemeData(self.tree, w!("TreeView"));
                if state != TREIS_NORMAL && theme != 0 {
                    DrawThemeBackground(theme, dc, TVP_TREEITEM, state, &row, &space);
                }
                if theme != 0 {
                    CloseThemeData(theme);
                }
            }
            let old_font = SelectObject(dc, self.fonts.get().pin);
            let old_color = SetTextColor(dc, PIN_COLOR);
            let old_mode = SetBkMode(dc, TRANSPARENT as i32);
            // Explorer's pin is solid. The font has a pin in outline, and what fills its head.
            for glyph in [w!("\u{E841}"), w!("\u{E718}")] {
                let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
                DrawTextW(dc, glyph, 1, &mut space, format);
            }
            SetBkMode(dc, old_mode);
            SetTextColor(dc, old_color);
            SelectObject(dc, old_font);
        }
    }

    /// What an item of the tree is. None for the lines.
    fn target_of(&self, item: HTREEITEM) -> Option<Target> {
        if item == 0 {
            return None;
        }
        if tree_next(self.tree, TVGN_PARENT, item) != 0 {
            return Some(Target::Tree(item));
        }
        match tree_item(self.tree, item).1 {
            HOME_LINK => Some(Target::Home),
            LINE_LINK | TREE_LINE => None,
            THIS_PC_ROOT | NETWORK_ROOT | LINUX_ROOT => Some(Target::Tree(item)),
            param if param <= CLOUD_LINK => Some(Target::Cloud((CLOUD_LINK - param) as usize)),
            index => Some(Target::Quick(index as usize)),
        }
    }

    /// Draws one of the lines between the parts of the tree.
    fn paint_line(&self, draw: &NMTVCUSTOMDRAW) {
        let row = draw.nmcd.rc;
        let y = (row.top + row.bottom) / 2;
        let left = -unsafe { GetScrollPos(self.tree, SB_HORZ) };
        let line = RECT {
            left: left + self.px(8.0),
            top: y,
            right: left + self.split() - self.px(8.0),
            bottom: y + self.px(1.0).max(1),
        };
        unsafe {
            FillRect(draw.nmcd.hdc, &row, GetSysColorBrush(COLOR_WINDOW));
            FillRect(draw.nmcd.hdc, &line, GetSysColorBrush(COLOR_3DLIGHT));
        }
    }

    /// Whether an item shouldn't be selected because it is one of the lines. The arrow
    /// keys go over it to the item on its other side.
    fn passes_line(&self, change: &NMTREEVIEWW) -> bool {
        let line = change.itemNew;
        if !matches!(line.lParam, LINE_LINK | TREE_LINE) {
            return false;
        }
        if change.action == TVC_BYKEYBOARD {
            let top = |item| tree_item_rect(self.tree, item, false).map_or(0, |row| row.top);
            let up = top(change.itemOld.hItem) > top(line.hItem);
            let way = if up {
                TVGN_PREVIOUSVISIBLE
            } else {
                TVGN_NEXTVISIBLE
            };
            let item = tree_next(self.tree, way, line.hItem);
            self.select_item(item);
        }
        true
    }

    /// The item of the tree under a point on the screen, or 0.
    fn tree_item_at(&self, tree: HWND, point: POINT) -> HTREEITEM {
        let mut hit = TVHITTESTINFO {
            pt: point,
            flags: 0,
            hItem: 0,
        };
        unsafe { ScreenToClient(tree, &mut hit.pt) };
        send(tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize)
    }

    /// Goes to a link's folder.
    fn open_quick_link(&self, index: usize) {
        let link = self.quick_links.borrow().get(index).cloned();
        if let Some(link) = link {
            self.open_from_panel(link.path);
        }
    }

    /// Goes to the folder of OneDrive or the like.
    fn open_cloud(&self, index: usize) {
        let path = self.clouds.borrow().get(index).map(|c| c.path.clone());
        if let Some(path) = path {
            self.go_in_panel(&path);
        }
    }

    /// Goes to a folder that has a link in the tree or on the Home page.
    fn open_from_panel(&self, path: PathBuf) {
        if !self.options.get().quick_access {
            // It has no link to select.
            self.go_to(&path);
            return;
        }
        if !self.can_open(&path) {
            self.leave_link();
            return;
        }
        // Leaves the tree as it is, with nothing selected in it but the link.
        self.record_history(&path);
        if self.selected_tree_item() != 0 {
            self.select_item(0);
        }
        if !recycle::same_path(&self.current.borrow(), &path) || self.searching() {
            self.show_folder(path.clone());
        }
        self.update_buttons();
        self.select_quick_link();
        if self.options.get().link_in_tree {
            self.show_beside_link(&path);
            // It may not have been in the tree yet.
            self.select_quick_link();
        }
    }

    /// What the menu for a target can do with Quick access or, for files, with the favourites.
    fn pin_choice(&self, target: Target) -> Option<(Pins, PinChoice)> {
        if let Target::Item(_) = target
            && self.showing_network()
            && !self
                .selected_list_items()
                .iter()
                .all(|&(_, is_folder)| is_folder)
        {
            // Not a device or a printer.
            return None;
        }
        if let Target::Item(_) = target
            && self.has_favourites
            && !self.archived_selected()
        {
            let paths = |entries: &[Entry]| -> Vec<PathBuf> {
                entries.iter().map(|e| PathBuf::from(&e.name)).collect()
            };
            let favourites = paths(&self.favourites.borrow());
            let items = self.selected_list_items();
            if let Some(choice) = fs_model::pin_choice(items, &favourites, false) {
                return Some((Pins::Favourites, choice));
            }
        }
        // While the links aren't shown, what this did couldn't be seen, except on the Home page.
        if !self.options.get().quick_access && !self.at_home() {
            return None;
        }
        let items = match target {
            Target::Home => return None,
            Target::Cloud(_) => vec![(self.target_path(target)?, true)],
            // Nor can "This PC" and Linux be pinned.
            Target::Tree(_) => vec![(self.target_path(target)?, true)],
            Target::Item(_) if self.archived_selected() => return None,
            Target::Item(_) => self.selected_list_items(),
            Target::Quick(index) => {
                let links = self.quick_links.borrow();
                let link = links.get(index)?;
                vec![(link.path.clone(), true)]
            }
            // "This PC" has no path, and can't be pinned.
            Target::CurrentFolder => vec![(self.target_path(target)?, true)],
        };
        let pinned: Vec<PathBuf> = self
            .quick_links
            .borrow()
            .iter()
            .filter(|link| link.pinned)
            .map(|link| link.path.clone())
            .collect();
        let choice = fs_model::pin_choice(items, &pinned, true)?;
        Some((Pins::Folders, choice))
    }

    /// Pins items to Windows' Quick access or adds them to its favourites, or takes them off.
    fn change_pins(&self, (pins, choice): (Pins, PinChoice)) {
        let (items, change): (_, fn(HWND, Pins, &Path) -> bool) = match choice {
            PinChoice::Pin(items) => (items, quick::pin),
            PinChoice::Unpin(items) => (items, quick::unpin),
        };
        let mut all_done = true;
        for path in items {
            all_done &= change(self.main, pins, &path);
        }
        self.read_quick_links();
        if !all_done {
            self.say_pin_failed(pins);
        }
    }

    fn say_pin_failed(&self, pins: Pins) {
        let (title, failed) = match pins {
            Pins::Folders => (
                w!("Quick access"),
                w!("Windows couldn't change this for every folder."),
            ),
            Pins::Favourites => (
                w!("Favourites"),
                w!("Windows couldn't change this for every file."),
            ),
        };
        unsafe { MessageBoxW(self.main, failed, title, MB_OK | MB_ICONERROR) };
    }

    // ---- Home ----

    /// Whether the contents pane is showing the Home page. It can't be searched: that goes to
    /// "This PC".
    fn at_home(&self) -> bool {
        fs_model::is_home(&self.current.borrow())
    }

    /// Whether the files on the Home page are the favourites, and not the recent ones. The options
    /// can say not to show those.
    fn shows_favourites(&self) -> bool {
        self.has_favourites && (self.favourites_picked.get() || !self.options.get().privacy.recent)
    }

    /// The files that the Home page has under Quick access.
    fn home_files(&self) -> Vec<Entry> {
        if self.shows_favourites() {
            self.favourites.borrow().clone()
        } else {
            self.recent.borrow().clone()
        }
    }

    /// Has the Home page list the favourites or the recent files.
    fn pick_home_files(&self, favourites: bool) {
        // A name being typed belongs to the list there was.
        send(self.list, LVM_CANCELEDITLABEL, 0, 0);
        self.favourites_picked.set(favourites);
        self.home_closed.set([self.home_closed.get()[0], false]);
        self.select_none();
        self.replace_entries(self.prepare_entries(self.home_files()));
        send(self.list, LVM_RESETEMPTYTEXT, 0, 0);
        self.layout();
    }

    /// The view that the View menu has as the one in use. On the Home page that is about the Quick
    /// access folders: `view` is the files', which always look the same.
    fn shown_view(&self) -> View {
        match (self.at_home(), self.home_content.get()) {
            (false, _) => self.view.get(),
            (true, false) => View::Tiles,
            (true, true) => View::Content,
        }
    }

    /// Sets the contents pane up for another kind of place: each has a view, sorting and
    /// grouping of its own, and Home has more parts. The caller then fills it.
    fn set_page(&self, page: Page) {
        // Emptied in the old view. A list that is scrolled down in a view with icons can stay so
        // when it turns to details, with too few items to ever scroll back to them.
        self.scroll_to_top();
        self.home_scroll.set(0);
        self.show_entries(Vec::new(), false);
        let look = self.looks[page as usize].get();
        let old = self.page_kind.replace(page);
        if page != Page::Network {
            self.device_menu.take();
        }
        self.looks[old as usize].set(Look {
            view: self.view.replace(look.view),
            sort: self.sort.replace(look.sort),
            group_by: self.group_by.replace(look.group_by),
        });
        if page == Page::Home || old == Page::Home {
            self.fill_tiles();
        }
        self.show_view();
    }

    /// Tells the list of tiles how many there are, with none selected, and makes room for them.
    fn fill_tiles(&self) {
        self.deselect_tiles();
        let count = self.quick_links.borrow().len();
        send(self.tiles, LVM_SETITEMCOUNT, count, 0);
        self.layout();
        unsafe { InvalidateRect(self.tiles, null(), 1) };
        self.request_status_update();
    }

    fn deselect_tiles(&self) {
        let mut none: LVITEMW = unsafe { std::mem::zeroed() };
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        let none = &none as *const _ as isize;
        send(self.tiles, LVM_SETITEMSTATE, usize::MAX, none);
    }

    /// The tile that is selected, if the Home page is shown and one is.
    fn selected_tile(&self) -> Option<Target> {
        let selected = LVNI_SELECTED as isize;
        let index = send(self.tiles, LVM_GETNEXTITEM, usize::MAX, selected);
        (self.at_home() && index >= 0).then_some(Target::Quick(index as usize))
    }

    /// Where a tile is in the list of them, without the gap after it.
    fn tile_rect(&self, index: usize) -> RECT {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        rect.left = LVIR_ICON as i32;
        send(
            self.tiles,
            LVM_GETITEMRECT,
            index,
            &mut rect as *mut _ as isize,
        );
        rect.right = rect.left + self.tile_box.get().0 - self.px(4.0);
        rect
    }

    /// Lays out the Home page, if it is shown. Both lists are as tall as what is in them, and the
    /// contents pane scrolls them together if they need more height than it has.
    fn home_parts(&self) -> Option<HomeParts> {
        if !self.at_home() {
            return None;
        }
        let (width, height) = self.page_size();
        let parts = self.home_parts_in(width, height);
        if parts.height <= height {
            return Some(parts);
        }
        let bar = unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, dpi(self.scale.get())) };
        Some(self.home_parts_in(width - bar, height))
    }

    /// `home_parts` for a page of this width, in a pane of this height.
    fn home_parts_in(&self, width: i32, pane_height: i32) -> HomeParts {
        let part = |left: i32, top: i32, height: i32| RECT {
            left,
            top,
            right: width.max(left),
            bottom: top + height,
        };
        let inner = self.px(HOME_INDENT);
        let (tile, row) = self.tile_spacing(width - inner);
        let rows = if self.home_closed.get()[0] {
            0
        } else {
            fs_model::tile_rows(self.quick_links.borrow().len(), tile, width - inner)
        };
        // The list starts them a little way down.
        let height = match rows * row {
            0 => 0,
            height => height + self.px(4.0),
        };
        let heading = part(0, 0, self.px(HOME_HEADING));
        let tiles = part(inner, heading.bottom, height);
        let second = if self.has_files() {
            part(0, tiles.bottom, self.px(HOME_HEADING))
        } else {
            RECT::default()
        };
        let files = if self.files_closed() {
            RECT::default()
        } else {
            let count = self.entries.borrow().len() as i32;
            let rows = match count * self.list_row() {
                // For the text that says there are none.
                0 => self.px(60.0),
                rows => rows + self.px(4.0),
            };
            let height = self.column_headings() + rows;
            // Down to the end of the pane, as a click on empty space there unselects.
            part(
                inner,
                second.bottom,
                height.max(pane_height - second.bottom),
            )
        };
        HomeParts {
            headings: [heading, second],
            height: tiles.bottom.max(second.bottom).max(files.bottom),
            tiles,
            files,
        }
    }

    /// Where the two of `HOME_BUTTONS` are in the heading of the files, if there is a choice.
    fn home_buttons(&self, heading: &RECT) -> Option<[RECT; 2]> {
        if !self.has_favourites || !self.options.get().privacy.recent {
            return None;
        }
        let (height, gap) = HOME_BUTTON;
        let top = (heading.top + heading.bottom - self.px(height)) / 2;
        // A little before the text of the other heading.
        let mut left = heading.left + self.px(ITEM_PAD + GROUP_ARROW_SPACE + 2.0);
        Some(HOME_BUTTONS.map(|(text, _)| {
            let start = left;
            let text = text_width(self.fonts.get().text, text);
            let right = start + self.px(HOME_BUTTON_PARTS.1) + text + self.px(12.0);
            left = right + self.px(gap);
            RECT {
                left: start,
                top,
                right,
                bottom: top + self.px(height),
            }
        }))
    }

    /// How tall the column headings of the files are, also while the list is hidden.
    fn column_headings(&self) -> i32 {
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        let mut space = RECT {
            left: 0,
            top: 0,
            right: self.px(100.0),
            bottom: self.px(1000.0),
        };
        let mut place: WINDOWPOS = unsafe { std::mem::zeroed() };
        let mut layout = HDLAYOUT {
            prc: &mut space,
            pwpos: &mut place,
        };
        send(header, HDM_LAYOUT, 0, &mut layout as *mut _ as isize);
        place.cy
    }

    /// Scrolls the Home page to this far down, or as far as it goes.
    fn scroll_home(&self, to: i32) {
        let Some(parts) = self.home_parts() else {
            return;
        };
        let to = to.min(parts.height - self.page_size().1).max(0);
        let from = self.home_scroll.replace(to);
        if to == from {
            return;
        }
        let bar = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_POS,
            nPos: to,
            ..Default::default()
        };
        let moved = SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE;
        let everything = RDW_UPDATENOW | RDW_ALLCHILDREN;
        unsafe {
            SetScrollInfo(self.page, SB_VERT, &bar, 1);
            ScrollWindowEx(
                self.page,
                0,
                from - to,
                null(),
                null(),
                null_mut(),
                null_mut(),
                moved,
            );
            RedrawWindow(self.page, null(), null_mut(), everything);
        }
    }

    /// The scroll bar of the Home page was used.
    fn home_scroll_bar(&self, request: i32) {
        let row = self.list_row();
        let height = self.page_size().1;
        let now = self.home_scroll.get();
        self.scroll_home(match request {
            SB_LINEUP => now - row,
            SB_LINEDOWN => now + row,
            SB_PAGEUP => now - (height - row).max(row),
            SB_PAGEDOWN => now + (height - row).max(row),
            SB_TOP => 0,
            SB_BOTTOM => i32::MAX,
            SB_THUMBTRACK | SB_THUMBPOSITION => {
                // The message only has 16 bits of it.
                let mut bar = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                unsafe { GetScrollInfo(self.page, SB_VERT, &mut bar) };
                bar.nTrackPos
            }
            _ => return,
        });
    }

    /// The mouse wheel was turned over the Home page. 120 is one notch.
    fn home_wheel(&self, turn: i32) {
        let mut lines = 3u32;
        let get = SPI_GETWHEELSCROLLLINES;
        unsafe { SystemParametersInfoW(get, 0, &mut lines as *mut _ as *mut _, 0) };
        let step = fs_model::wheel_step(lines, self.list_row(), self.page_size().1);
        let turned = self.home_wheel.get() + turn * step;
        self.home_wheel.set(turned % 120);
        self.scroll_home(self.home_scroll.get() - turned / 120);
    }

    /// Scrolls the Home page, if it is shown, so that an item of one of its lists can be seen. The
    /// heading above the first ones is then too.
    fn show_on_page(&self, pane: HWND, index: usize) {
        let Some(parts) = self.home_parts() else {
            return;
        };
        let tiles = pane == self.tiles;
        let (item, place, heading) = if tiles {
            (self.tile_rect(index), parts.tiles, parts.headings[0])
        } else {
            let item = self.item_rect(index as i32, LVIR_BOUNDS);
            (item, parts.files, parts.headings[1])
        };
        let first = if tiles {
            item.top < self.tile_box.get().1
        } else {
            index == 0
        };
        let top = if first {
            heading.top
        } else {
            place.top + item.top
        };
        let (now, height) = (self.home_scroll.get(), self.page_size().1);
        self.scroll_home(fs_model::scroll_to_show(
            now,
            height,
            top,
            place.top + item.bottom,
        ));
    }

    /// The item with the keyboard in one of the lists.
    fn focused_in(&self, pane: HWND) -> Option<usize> {
        let index = send(pane, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        usize::try_from(index).ok()
    }

    /// How many rows of one of the Home page's lists Page Up and Page Down go over. The lists
    /// themselves would go to their ends, as they are as tall as what is in them.
    fn home_page_rows(&self, pane: HWND) -> i32 {
        let row = if pane == self.tiles {
            self.tile_box.get().1
        } else {
            self.list_row()
        };
        (self.page_size().1 / row.max(1) - 1).max(1)
    }

    /// Whether the Home page has files under Quick access: not if the options say not to show the
    /// recent ones and Windows has no favourites.
    fn has_files(&self) -> bool {
        self.has_favourites || self.options.get().privacy.recent
    }

    /// Whether the files on the Home page can't be seen.
    fn files_closed(&self) -> bool {
        self.home_closed.get()[1] || !self.has_files()
    }

    /// Draws the headings of the Home page, with the arrows that close and open its parts. The
    /// second has buttons that say which files are under it.
    fn paint_home_headings(&self, dc: HDC) {
        let scrolled = self.home_scroll.get();
        let Some(parts) = self.home_parts() else {
            return;
        };
        let files = usize::from(self.shows_favourites());
        let texts = [w!("Quick access"), HOME_BUTTONS[files].0];
        let format = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        for (which, mut place) in parts.headings.into_iter().enumerate() {
            if place.bottom <= place.top {
                continue;
            }
            place.top -= scrolled;
            place.bottom -= scrolled;
            let arrow = if self.home_closed.get()[which] {
                w!("\u{E76C}")
            } else {
                w!("\u{E70D}")
            };
            let buttons = self.home_buttons(&place).filter(|_| which == 1);
            unsafe {
                let saved = SaveDC(dc);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                let right = place.right;
                place.left += self.px(ITEM_PAD);
                place.right = place.left + self.px(GROUP_ARROW_SPACE);
                SelectObject(dc, self.fonts.get().group_arrow);
                DrawTextW(dc, arrow, -1, &mut place, format | DT_CENTER);
                if let Some(buttons) = buttons {
                    for (button, place) in buttons.iter().enumerate() {
                        self.paint_home_button(dc, button, place, button == files);
                    }
                } else {
                    place.left = place.right + self.px(6.0);
                    place.right = right;
                    SelectObject(dc, self.fonts.get().heading);
                    DrawTextW(dc, texts[which], -1, &mut place, format | DT_END_ELLIPSIS);
                }
                RestoreDC(dc, saved);
            }
        }
    }

    /// Draws one of `HOME_BUTTONS`, in Explorer's colours unless there is a contrast theme.
    fn paint_home_button(&self, dc: HDC, button: usize, place: &RECT, picked: bool) {
        let hot = self.home_hover.get() == Some(button);
        let plain = unsafe { GetSysColor(COLOR_WINDOW) } != 0x00FF_FFFF;
        let (fill, color) = match (plain, picked) {
            (false, true) => (options::accent(hot), 0x00FF_FFFF),
            (false, false) if hot => (0x00EA_EAEA, 0),
            (false, false) => (0x00F6_F6F6, 0),
            (true, true) => unsafe {
                (
                    GetSysColor(COLOR_HIGHLIGHT),
                    GetSysColor(COLOR_HIGHLIGHTTEXT),
                )
            },
            (true, false) => unsafe { (GetSysColor(COLOR_BTNFACE), GetSysColor(COLOR_BTNTEXT)) },
        };
        let (text, glyph) = HOME_BUTTONS[button];
        let fonts = self.fonts.get();
        let (icon, start) = HOME_BUTTON_PARTS;
        let format = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP;
        let mut middle = RECT {
            left: place.left + self.px(icon),
            right: place.left + self.px(icon),
            ..*place
        };
        let mut rest = RECT {
            left: place.left + self.px(start),
            ..*place
        };
        fill_pill(dc, place, fill);
        unsafe {
            SetTextColor(dc, color);
            SelectObject(dc, fonts.icon);
            DrawTextW(dc, glyph, -1, &mut middle, format | DT_CENTER);
            SelectObject(dc, fonts.text);
            DrawTextW(dc, text, -1, &mut rest, format);
        }
    }

    /// The one of `HOME_BUTTONS` at a place in the contents pane.
    fn home_button_at(&self, x: i32, y: i32) -> Option<usize> {
        let point = POINT {
            x,
            y: y + self.home_scroll.get(),
        };
        let buttons = self.home_buttons(&self.home_parts()?.headings[1])?;
        let on = |place: &RECT| unsafe { PtInRect(place, point) } != 0;
        buttons.iter().position(on)
    }

    /// The mouse is at this place in the contents pane, or has left it if there is none.
    fn home_hover_at(&self, place: Option<(i32, i32)>) {
        let button = place.and_then(|(x, y)| self.home_button_at(x, y));
        if self.home_hover.replace(button) != button
            && let Some(parts) = self.home_parts()
        {
            let mut heading = parts.headings[1];
            unsafe {
                OffsetRect(&mut heading, 0, -self.home_scroll.get());
                InvalidateRect(self.page, &heading, 1);
            }
        }
        if button.is_some() {
            hear_leaving(self.page);
        }
    }

    /// A click in the contents pane beside the lists: on a button in a heading of the Home page,
    /// shows those files, and on the rest of one, closes or opens what is under it.
    fn home_click(&self, x: i32, y: i32) {
        if let Some(button) = self.home_button_at(x, y) {
            self.pick_home_files(button == 1);
            return;
        }
        let point = POINT {
            x,
            y: y + self.home_scroll.get(),
        };
        let on = |place: &RECT| unsafe { PtInRect(place, point) } != 0;
        let Some(parts) = self.home_parts() else {
            return;
        };
        let Some(which) = parts.headings.iter().position(on) else {
            return;
        };
        // A click that just missed a button isn't for the arrow.
        let buttons = self.home_buttons(&parts.headings[1]);
        if which == 1 && buttons.is_some_and(|buttons| x >= buttons[0].left) {
            return;
        }
        let mut closed = self.home_closed.get();
        closed[which] = !closed[which];
        self.home_closed.set(closed);
        // Nothing should stay selected where it can't be seen.
        self.deselect_tiles();
        self.select_none();
        self.layout();
    }

    /// Draws a tile of the Home page as Explorer does: the folder's icon and, beside it, its
    /// name, where it is and, if it is pinned, a pin.
    fn paint_tile(&self, draw: &NMCUSTOMDRAW) {
        let index = draw.dwItemSpec;
        let Some(link) = self.quick_links.borrow().get(index).cloned() else {
            return;
        };
        let bounds = self.tile_rect(index);
        let state = send(self.tiles, LVM_GETITEMSTATE, index, LVIS_SELECTED as isize) as u32;
        let selected = state & LVIS_SELECTED != 0;
        let hot = draw.uItemState & CDIS_HOT != 0
            || send(self.tiles, LVM_GETHOTITEM, 0, 0) == index as isize;
        let in_use = unsafe { GetFocus() } == self.tiles;
        let dc = draw.hdc;
        let fonts = self.fonts.get();
        let content = self.home_content.get();
        let size = if content {
            self.icon_size()
        } else {
            self.px(HOME_TILE_ICON)
        };
        let top = (bounds.top + bounds.bottom - size) / 2;
        let left = bounds.left + self.px(ITEM_PAD);
        let icon = RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };
        unsafe {
            let saved = SaveDC(dc);
            FillRect(dc, &bounds, GetSysColorBrush(COLOR_WINDOW));
            let plain = paint_item_background(self.tiles, dc, &bounds, (selected, hot, in_use));
            draw_system_icon(dc, link.icon, &icon, false);
            SetBkMode(dc, TRANSPARENT as i32);
            let underlined = match self.underline.get() {
                Underline::No => false,
                Underline::Pointed => hot,
                Underline::All => true,
            };
            let name_font = if underlined {
                fonts.underlined
            } else {
                fonts.text
            };
            let color = |normal| GetSysColor(if plain { COLOR_HIGHLIGHTTEXT } else { normal });
            let format = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            if content {
                // In line with the columns of the files, and without a pin.
                let mut date = [0u16; 80];
                write_filetime(date.as_mut_ptr(), date.len() as i32, link.accessed);
                let [name, accessed, _] = self.file_widths();
                let pad = self.px(6.0);
                SetTextColor(dc, color(COLOR_WINDOWTEXT));
                for (font, text, left, right) in [
                    (name_font, &link.name, icon.right + self.px(1.0), name),
                    (fonts.text, &from_wide(&date), name + pad, name + accessed),
                    (
                        fonts.text,
                        &link.location,
                        name + accessed + pad,
                        bounds.right,
                    ),
                ] {
                    let mut place = RECT {
                        left,
                        right: right - pad,
                        ..bounds
                    };
                    SelectObject(dc, font);
                    DrawTextW(dc, wide(text).as_ptr(), -1, &mut place, format);
                }
                RestoreDC(dc, saved);
                return;
            }
            let mut line = RECT {
                left: icon.right + self.px(ITEM_PAD),
                top: (bounds.top + bounds.bottom - 3 * fonts.text_h) / 2,
                right: bounds.right - self.px(ITEM_PAD),
                bottom: 0,
            };
            line.bottom = line.top + fonts.text_h;
            for (font, color, text) in [
                (name_font, color(COLOR_WINDOWTEXT), &link.name),
                (fonts.text, color(COLOR_GRAYTEXT), &link.location),
            ] {
                SelectObject(dc, font);
                SetTextColor(dc, color);
                DrawTextW(dc, wide(text).as_ptr(), -1, &mut line, format);
                OffsetRect(&mut line, 0, fonts.text_h);
            }
            if link.pinned {
                SelectObject(dc, fonts.pin);
                SetTextColor(dc, PIN_COLOR);
                line.right = line.left + self.px(PIN_SPACE);
                // As in `paint_pin`.
                for glyph in [w!("\u{E841}"), w!("\u{E718}")] {
                    DrawTextW(dc, glyph, 1, &mut line, format | DT_CENTER);
                }
            }
            RestoreDC(dc, saved);
        }
    }

    /// How wide the columns of the files on the Home page are: the name, the date and where each is.
    fn file_widths(&self) -> [i32; 3] {
        // Both lists are as wide, and this one is also right while it is closed.
        let width = self
            .home_parts()
            .map_or(0, |parts| parts.tiles.right - parts.tiles.left);
        let least = self.px(100.0);
        let date = self.px(150.0);
        let name = ((width - date) / 2).max(least);
        [name, date, (width - date - name).max(least)]
    }

    /// Makes the columns of the files on the Home page as wide as the list together.
    fn fit_files(&self) {
        if !self.at_home() {
            return;
        }
        let [name, date, place] = self.file_widths();
        // By the columns' indexes in the control.
        for (index, column) in self.columns().by_index().enumerate() {
            let width = match column {
                Column::Name => name,
                Column::Accessed => date,
                _ => place,
            };
            send(self.list, LVM_SETCOLUMNWIDTH, index, width as isize);
        }
    }

    // ---- Options ----

    /// Options, on the See more menu: shows the dialog, which sends `WM_OPTIONS_PICKED` for
    /// what is picked in it.
    fn show_options(&self) {
        let focus = unsafe { GetFocus() };
        self.options_open.set(true);
        let clouds = self.start_clouds();
        let clouds = clouds.into_iter().map(|cloud| (cloud.name, cloud.class));
        options::show_dialog(self.main, self.options.get(), clouds.collect());
        self.options_open.set(false);
        unsafe { SetFocus(focus) };
    }

    /// The clouds that the app can be opened to: those in the navigation pane.
    fn start_clouds(&self) -> Vec<Cloud> {
        let clouds = self.clouds.borrow();
        clouds.iter().filter(|c| c.pinned).cloned().collect()
    }

    /// Where the options say that new windows and tabs start.
    fn start_place(&self) -> PathBuf {
        let options = self.options.get();
        let clouds = self.start_clouds();
        let classes: Vec<u128> = clouds.iter().map(|cloud| cloud.class).collect();
        match fs_model::start_choice(options.start_at_home, options.start_cloud, &classes) {
            0 => fs_model::HOME.into(),
            1 => PathBuf::new(),
            place => clouds[place - 2].path.clone(),
        }
    }

    /// About, on the See more menu: shows the app's version, which is `Cargo.toml`'s or, in a
    /// release, the one that release.yml put there, and a link to the page of its source code.
    /// This is a task dialog, as a message box can't have links.
    fn show_about(&self) {
        unsafe extern "system" fn on_event(
            dialog: HWND,
            event: u32,
            _: WPARAM,
            _: LPARAM,
            _: isize,
        ) -> HRESULT {
            // There is only one link.
            if event == TDN_HYPERLINK_CLICKED as u32 {
                let page = wide(env!("CARGO_PKG_REPOSITORY"));
                let open = w!("open");
                unsafe {
                    ShellExecuteW(dialog, open, page.as_ptr(), null(), null(), SW_SHOWNORMAL)
                };
            }
            S_OK
        }

        let focus = unsafe { GetFocus() };
        let text = wide(concat!(
            "Version ",
            env!("CARGO_PKG_VERSION"),
            "\n\n<a href=\"",
            env!("CARGO_PKG_REPOSITORY"),
            "\">",
            env!("CARGO_PKG_REPOSITORY"),
            "</a>"
        ));
        let about = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: self.main,
            hInstance: unsafe { GetModuleHandleW(null()) },
            // Without the second, Esc wouldn't close it.
            dwFlags: TDF_ENABLE_HYPERLINKS
                | TDF_ALLOW_DIALOG_CANCELLATION
                | TDF_POSITION_RELATIVE_TO_WINDOW
                | TDF_SIZE_TO_CONTENT,
            dwCommonButtons: TDCBF_OK_BUTTON,
            pszWindowTitle: w!("About RS File Explorer"),
            Anonymous1: TASKDIALOGCONFIG_0 {
                pszMainIcon: 1 as PCWSTR, // the app's icon (see build.rs)
            },
            pszMainInstruction: w!("RS File Explorer"),
            pszContent: text.as_ptr(),
            pfCallback: Some(on_event),
            ..Default::default()
        };
        unsafe {
            TaskDialogIndirect(&about, null_mut(), null_mut(), null_mut());
            SetFocus(focus);
        }
    }

    /// Applies and saves options picked in this window.
    fn change_options(&self, options: Options) {
        let old = self.options.get();
        self.apply_options(options);
        // Both, even if the first fails.
        if !(options.save() & options.save_shared(old)) {
            unsafe {
                MessageBoxW(
                    self.main,
                    w!("The options couldn't be saved, so they only apply to this window."),
                    w!("RS File Explorer"),
                    MB_OK | MB_ICONERROR,
                )
            };
        }
    }

    /// Another window saved the options, or Explorer its settings: use them here too. Called when
    /// `TIMER_OPTIONS_CHANGED` goes off, which it does again if this returns early.
    fn load_options(&self) {
        if self.items_in_use() {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_OPTIONS_CHANGED) };
        // Explorer keeps other things in the same place, so there may be nothing new.
        let options = Options::load();
        if options != self.options.get() {
            self.apply_options(options);
        }
    }

    /// Has the list open items with one click or two, as the options say, and underline them.
    fn set_clicks(&self) {
        let options = self.options.get();
        let underline = options.underline();
        // With one click to open, pointing at an item for a moment selects it.
        let mut style = 0;
        if options.single_click {
            style |= LVS_EX_ONECLICKACTIVATE | LVS_EX_TRACKSELECT;
        }
        if underline != Underline::No {
            style |= LVS_EX_UNDERLINEHOT;
        }
        if underline == Underline::All {
            style |= LVS_EX_UNDERLINECOLD;
        }
        let all = LVS_EX_ONECLICKACTIVATE
            | LVS_EX_TRACKSELECT
            | LVS_EX_UNDERLINEHOT
            | LVS_EX_UNDERLINECOLD;
        let set = LVM_SETEXTENDEDLISTVIEWSTYLE;
        for list in [self.list, self.tiles] {
            send(list, set, all as usize, style as isize);
        }
        if self.underline.replace(underline) != underline {
            unsafe {
                InvalidateRect(self.list, null(), 1);
                InvalidateRect(self.tiles, null(), 1);
            }
        }
    }

    /// Changes the options and brings both panes up to date, keeping the open branches, the
    /// selection and the scroll position. The folder being shown stays, even if it is hidden.
    fn apply_options(&self, options: Options) {
        let old = self.options.replace(options);
        let old_columns = self.columns_of(old);
        // Those of the Home page stay as they are. The rest get theirs when it is left.
        let old_widths = self.widths_of(old);
        let widths = self.widths_of(options);
        if !self.at_home() && (old_columns, old_widths) != (self.columns(), widths) {
            if self.showing_drives() {
                // A column that wasn't there may need something that wasn't asked for.
                self.read_drives();
            }
            if self.view.get() == View::Details {
                self.update_columns(old_columns, old_widths);
            } else {
                // The columns are put right when they are next shown (see `show_view`).
                self.columns_changed();
            }
        }
        let own_look = |options: Options| (options.folder_views, options.share);
        if own_look(old) != own_look(options)
            && self.page_kind.get() == Page::Folder
            && !self.searching()
            && (old.folder_views || options.folder_views)
        {
            self.take_look(Some(&|| self.likely_type()));
            let folder = self.current.borrow().clone();
            self.show_folder(folder);
        }
        if old.quick_access != options.quick_access {
            self.update_quick_access();
        }
        if old.privacy != options.privacy {
            self.layout();
            self.read_quick_links();
        }
        // Without its link to show where we are, the tree has to.
        if !options.quick_access {
            self.select_shown_folder();
        }
        self.select_quick_link();
        let on_link = matches!(self.target_of(self.caret()), Some(Target::Quick(_)));
        if options.link_in_tree && !old.link_in_tree && on_link {
            let current = self.current.borrow().clone();
            self.show_beside_link(&current);
            self.select_quick_link();
        }
        self.set_clicks();
        let (was, now) = (old.explorer, options.explorer);
        for pictures in [&self.pictures, &self.details.pictures] {
            pictures.set_icons_only(now.icons_only, options.share);
        }
        if old.details_pane != options.details_pane {
            self.layout();
            if !options.details_pane {
                // Frees its pictures.
                self.details.show(Default::default(), None);
            }
        }
        // What the details pane says depends on some of the others too.
        self.request_status_update();
        if was.compact != now.compact {
            self.close_filter();
            self.keep_place(|| {
                self.size_rows();
                self.show_view();
            });
            self.layout();
            let selected = self.selected_tree_item();
            if selected != 0 {
                send(self.tree, TVM_ENSUREVISIBLE, 0, selected);
            }
        }
        if old.navigation_pane != options.navigation_pane {
            let focus = unsafe { GetFocus() };
            if !options.navigation_pane && focus == self.tree {
                // Don't leave the keyboard in a pane that is about to be hidden.
                unsafe { SetFocus(self.list) };
            }
            self.layout();
            let selected = self.selected_tree_item();
            if options.navigation_pane && selected != 0 {
                send(self.tree, TVM_ENSUREVISIBLE, 0, selected);
            }
        }
        // Days picked in a calendar that is gone couldn't be seen or changed.
        if !options.calendar && self.filters.borrow_mut().clear_days() {
            self.apply_filters();
        }
        self.watch_tree_states();
        if was.cloud_states != now.cloud_states {
            self.rows_changed();
        }
        if was.status_bar != now.status_bar {
            self.layout();
        }
        if was.full_path != now.full_path {
            self.update_title();
        }
        let by_names = matches!(self.view.get(), View::List | View::SmallIcons);
        if by_names && was.hide_extensions != now.hide_extensions {
            // The columns are as wide as the names, which have changed.
            self.keep_place(|| self.show_view());
        }
        let looks = |options: ExplorerSettings| {
            (options.hide_extensions, options.icons_only, options.color)
        };
        if looks(was) != looks(now) {
            unsafe { InvalidateRect(self.list, null(), 1) };
        }
        if was.hide_empty_drives != now.hide_empty_drives {
            self.show_drives();
        }
        if was.hidden_items() == now.hidden_items() {
            return;
        }
        // Removing the selected folder from the tree would select, and show, another one.
        self.quiet_select.set(true);
        for root in [self.this_pc(), self.network(), self.linux()] {
            // Without Linux or Network that is 0, whose first child would be This PC.
            let mut item = match root {
                0 => 0,
                root => tree_next(self.tree, TVGN_CHILD, root),
            };
            while item != 0 {
                self.reread_branches(item);
                item = tree_next(self.tree, TVGN_NEXT, item);
            }
        }
        let mut item = tree_next(self.tree, TVGN_ROOT, 0);
        while item != 0 {
            if let Some(Target::Cloud(_)) = self.target_of(item) {
                self.reread_branches(item);
            }
            item = tree_next(self.tree, TVGN_NEXT, item);
        }
        self.select_quick_link();
        let current = self.current.borrow().clone();
        // Home shows all of Windows' recent files, as Explorer's does.
        let shown = !current.as_os_str().is_empty() && !self.at_home();
        if shown && self.selected_tree_item() != 0 {
            // The folder being shown may be in the tree now, or no longer.
            let (item, _) = self.open_tree_to(&current);
            if item != 0 && item != self.selected_tree_item() {
                self.select_tree_item(item);
            }
        }
        self.quiet_select.set(false);
        if self.searching() {
            self.reload();
        } else if shown && let Ok(entries) = self.read_folder(&current, false) {
            self.replace_entries(self.prepare_entries(entries));
        }
    }

    /// Adds, removes, reorders and resizes the list's columns to match the options, given
    /// the columns and widths it has now. The order of the items stays, even if the column they are
    /// sorted by is gone.
    fn update_columns(&self, old: Columns, old_widths: Widths) {
        let new = self.columns();
        let widths = self.widths_of(self.options.get());
        let removed: Vec<usize> = old
            .by_index()
            .enumerate()
            .filter(|&(_, column)| !new.contains(column))
            .map(|(index, _)| index)
            .collect();
        for index in removed.into_iter().rev() {
            send(self.list, LVM_DELETECOLUMN, index, 0);
        }
        for (index, column) in new.by_index().enumerate() {
            let width = widths.pixels(column, self.scale.get());
            if !old.contains(column) {
                insert_column(self.list, index, column, width);
            } else if width != old_widths.pixels(column, self.scale.get()) {
                send(self.list, LVM_SETCOLUMNWIDTH, index, width as isize);
            }
        }
        set_column_order(self.list, new);
        self.columns_changed();
    }

    /// Finishes a change to which columns the list has.
    fn columns_changed(&self) {
        let new = self.columns();
        // A filter on a column that is gone couldn't be seen or changed.
        if self.filters.borrow_mut().keep_only(new) {
            self.apply_filters();
        }
        self.update_headings();
        unsafe { InvalidateRect(self.list, null(), 1) };
    }

    /// Saves the columns' widths if the user has changed them.
    fn save_column_widths(&self) {
        if self.view.get() != View::Details || self.has_fixed_columns() {
            return;
        }
        let mut options = self.options.get();
        let mut look = self.look.get();
        let widths = match (self.showing_drives(), &mut look) {
            (true, _) => &mut options.drive_widths,
            (false, Some(look)) => &mut look.widths,
            (false, None) => &mut options.widths,
        };
        for (index, column) in self.columns().by_index().enumerate() {
            let width = send(self.list, LVM_GETCOLUMNWIDTH, index, 0) as i32;
            widths.set_pixels(column, width, self.scale.get());
        }
        if let Some(look) = look {
            self.set_look(look);
        }
        // The list already has these widths, so there is nothing to apply. Not worth a
        // message if they can't be saved.
        if self.options.replace(options) != options {
            options.save();
        }
    }

    /// A column heading was dragged: takes over the order the list now shows, and saves it.
    fn columns_dragged(&self) {
        if self.has_fixed_columns() {
            set_column_order(self.list, self.columns());
            return;
        }
        let mut order = vec![0i32; self.columns().order().len()];
        let read = send(
            self.list,
            LVM_GETCOLUMNORDERARRAY,
            order.len(),
            order.as_mut_ptr() as isize,
        );
        let columns = self.columns().reordered(&order);
        if read != 0 && columns != self.columns() {
            self.pick_columns(columns);
        }
    }

    /// Whether a right-click at a point on the screen, reported for `control`, is on the
    /// list's column headings. They are a control of their own inside the list.
    fn on_column_headings(&self, control: HWND, x: i32, y: i32) -> bool {
        if self.view.get() != View::Details {
            return false;
        }
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        control == header
            || control == self.list
                && unsafe {
                    GetWindowRect(header, &mut rc) != 0 && PtInRect(&rc, POINT { x, y }) != 0
                }
    }

    /// The column whose heading is at a point on the screen, if one is.
    fn column_at(&self, x: i32, y: i32) -> Option<Column> {
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        let mut hit: HDHITTESTINFO = unsafe { std::mem::zeroed() };
        hit.pt = POINT { x, y };
        unsafe { ScreenToClient(header, &mut hit.pt) };
        send(header, HDM_HITTEST, 0, &mut hit as *mut _ as isize);
        self.columns().at(hit.iItem)
    }

    /// Makes a column wide enough for its heading and for the text in it. The list only looks
    /// at the rows in sight, as it does when the edge of a heading is double-clicked. The new
    /// width is then saved like one that was dragged (`TIMER_COLUMNS_RESIZED`).
    fn fit_column(&self, column: Column) {
        let Some(index) = self.columns().by_index().position(|c| c == column) else {
            return;
        };
        let heading = self.heading_width(index);
        // The text of Status is only for screen readers. Its icons are narrower than its heading.
        if column != Column::Status {
            send(
                self.list,
                LVM_SETCOLUMNWIDTH,
                index,
                LVSCW_AUTOSIZE as isize,
            );
            if send(self.list, LVM_GETCOLUMNWIDTH, index, 0) as i32 >= heading {
                return;
            }
        }
        send(self.list, LVM_SETCOLUMNWIDTH, index, heading as isize);
    }

    /// How wide a column must be to show its whole heading, also while the arrow that opens its
    /// filter is there.
    fn heading_width(&self, index: usize) -> i32 {
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        let mut text = [0u16; 64];
        let mut item: HDITEMW = unsafe { std::mem::zeroed() };
        item.mask = HDI_TEXT | HDI_FORMAT;
        item.pszText = text.as_mut_ptr();
        item.cchTextMax = text.len() as i32;
        send(header, HDM_GETITEMW, index, &mut item as *mut _ as isize);
        let mut arrow: RECT = unsafe { std::mem::zeroed() };
        if item.fmt & HDF_SPLITBUTTON != 0 {
            send(
                header,
                HDM_GETITEMDROPDOWNRECT,
                index,
                &mut arrow as *mut _ as isize,
            );
        }
        let font = send(header, WM_GETFONT, 0, 0) as HFONT;
        text_width(font, text.as_ptr()) + 2 * self.px(ITEM_PAD) + arrow.right - arrow.left
    }

    /// The menu on the column headings: sizes the column that was clicked, if one was, or all of
    /// them to fit, and ticks the columns shown, and shows or hides the one picked. Name can't be
    /// hidden, as in Explorer.
    fn columns_menu(&self, x: i32, y: i32) {
        // These come after the numbers of the columns.
        const CHOOSE: usize = 99;
        const FIT: usize = 100;
        const FIT_ALL: usize = 101;
        if self.has_fixed_columns() {
            return;
        }
        let columns = self.columns();
        let clicked = self.column_at(x, y);
        let picked = unsafe {
            let menu = CreatePopupMenu();
            if clicked.is_some() {
                AppendMenuW(menu, MF_STRING, FIT, w!("&Size Column to Fit"));
            }
            AppendMenuW(menu, MF_STRING, FIT_ALL, w!("Size &All Columns to Fit"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            for &column in self.column_choices() {
                let mut flags = MF_STRING;
                if columns.contains(column) {
                    flags |= MF_CHECKED;
                }
                if column == Column::Name {
                    flags |= MF_GRAYED;
                }
                let id = column as usize + 1;
                AppendMenuW(menu, flags, id, wide(column.title()).as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, CHOOSE, w!("&More..."));
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                x,
                y,
                0,
                self.main,
                null(),
            );
            DestroyMenu(menu);
            command as usize
        };
        match picked {
            0 => {}
            CHOOSE => self.choose_details(),
            FIT => clicked.into_iter().for_each(|c| self.fit_column(c)),
            FIT_ALL => columns.by_index().for_each(|c| self.fit_column(c)),
            _ => {
                if let Some(&column) = Column::ALL.get(picked - 1) {
                    self.pick_columns(columns.toggled(column));
                }
            }
        }
    }

    /// Re-reads the subfolders of a tree item and of every opened branch under it.
    fn reread_branches(&self, item: HTREEITEM) {
        let mut child = tree_next(self.tree, TVGN_CHILD, item);
        if child == 0 {
            // Never opened, or opened and found empty, which may no longer be so.
            self.reload_branch(item);
            return;
        }
        let path = self.item_path(item);
        if let Ok(folders) = self.read_folder(&path, true) {
            self.sync_item(item, &path, &folders);
            child = tree_next(self.tree, TVGN_CHILD, item);
        }
        while child != 0 {
            self.reread_branches(child);
            child = tree_next(self.tree, TVGN_NEXT, child);
        }
    }

    /// Names the shown folder in the window title, as Explorer does: "Documents" or
    /// "Local Disk (C:)" (the shell's display name), then the app's name.
    /// What the title bar and the tab say of a place, whose name is `name`.
    fn title_of_place(&self, path: &Path, name: &str) -> String {
        let in_full = self.options.get().explorer.full_path
            && !fs_model::is_home(path)
            && !fs_model::is_network_root(path)
            && !path.as_os_str().is_empty();
        match in_full {
            true => path.display().to_string(),
            false => name.to_owned(),
        }
    }

    /// Names the tab in front and the window after where they are.
    fn update_title(&self) {
        let current = self.current.borrow().clone();
        let elsewhere = fs_model::is_home(&current) || fs_model::is_network_root(&current);
        let name = place_name(&current);
        let title = match &*self.search.borrow() {
            Some(Search { query, .. }) => format!("{} - Search Results in {name}", query.text),
            None => self.title_of_place(&current, &name),
        };
        self.name_tab(&title);
        if self.place_name.replace(name.clone()) != name {
            // The details pane says where we are if nothing is selected.
            self.request_status_update();
        }
        // The search box says what it would search, until something is typed.
        let hint = wide(&format!(
            "Search {}",
            if elsewhere { "This PC" } else { &name }
        ));
        send(self.search_box, EM_SETCUEBANNER, 0, hint.as_ptr() as isize);
    }

    /// Fills in the status bar: "24 items" and, if any are selected, "3 items selected
    /// 1.20 MB" (the size is shown when only files are selected).
    fn update_status(&self) {
        self.status_pending.set(false);
        self.update_commands();
        let (total, selected) = {
            let entries = self.entries.borrow();
            let count = send(self.list, LVM_GETSELECTEDCOUNT, 0, 0).max(0) as usize;
            let mut size = Some(0u64);
            if count > 0 {
                let mut index = -1isize;
                loop {
                    index = send(
                        self.list,
                        LVM_GETNEXTITEM,
                        index as usize,
                        LVNI_SELECTED as isize,
                    );
                    let Some(entry) = (index >= 0).then(|| entries.get(index as usize)).flatten()
                    else {
                        break;
                    };
                    size = if entry.is_dir || self.showing_network() {
                        None
                    } else {
                        size.map(|s| s + entry.size)
                    };
                    if size.is_none() {
                        break;
                    }
                }
            }
            // The tiles on the Home page count too.
            let tiles = if self.at_home() {
                self.quick_links.borrow().len()
            } else {
                0
            };
            let (count, size) = match self.selected_tile() {
                Some(_) => (1, None),
                None => (count, size),
            };
            drop(entries);
            self.update_details(count, size);
            let entries = self.entries.borrow();
            fs_model::status_texts(entries.len() + tiles, count, size)
        };
        // The status bar has no padding setting, so leading spaces keep the text off the
        // window's left edge (and off the divider before the second part), as in Explorer.
        const PAD: &str = "    ";
        let state = match &*self.search.borrow() {
            Some(search) if search.running.is_some() => "Searching\u{2026} ",
            Some(search) if search.cut_short => "First ",
            None if self.page_kind.get() == Page::Network && self.is_looking() => {
                "Searching\u{2026} "
            }
            _ => "",
        };
        let total = format!("{PAD}{state}{total}");
        let selected = format!("{PAD}{selected}");
        unsafe {
            SendMessageW(self.status, SB_SETTEXTW, 0, wide(&total).as_ptr() as isize);
            SendMessageW(
                self.status,
                SB_SETTEXTW,
                1,
                wide(&selected).as_ptr() as isize,
            );
        }
    }

    // ---- Details pane ----

    /// Shows or hides the details pane, here and in the app's other windows.
    fn toggle_details_pane(&self) {
        if self.items_in_use() {
            // Finishes a name being typed, as the items move.
            unsafe { SetFocus(self.list) };
        }
        // The other options are saved with it.
        self.save_column_widths();
        let mut options = self.options.get();
        options.details_pane = !options.details_pane;
        self.change_options(options);
    }

    /// Shows what is selected in the details pane, if that is shown: how many items, and how big
    /// they are together if they are all files.
    fn update_details(&self, selected: usize, size: Option<u64>) {
        if !self.options.get().details_pane {
            return;
        }
        let (content, file) = match selected {
            0 => (self.place_details(), None),
            1 => match self.selected_target() {
                Some(target) => self.item_details(target),
                None => return,
            },
            _ => {
                let next = |index: isize| {
                    let selected = LVNI_SELECTED as isize;
                    send(self.list, LVM_GETNEXTITEM, index as usize, selected)
                };
                let indexes = std::iter::successors(Some(next(-1)), |&index| Some(next(index)));
                let entries = self.entries.borrow();
                let entries: Vec<Entry> = indexes
                    .take_while(|&index| index >= 0)
                    .filter_map(|index| entries.get(index as usize).cloned())
                    .take(3)
                    .collect();
                let size = size.map(|size| ("Size".to_owned(), fs_model::format_bytes(size)));
                let content = details_pane::Content {
                    items: entries.into_iter().map(|e| self.shown_item(e)).collect(),
                    name: format!("{selected} items selected"),
                    rows: size.into_iter().collect(),
                    hint: true,
                    ..Default::default()
                };
                (content, None)
            }
        };
        self.details.show(content, file);
    }

    /// An item of the list, for its picture in the details pane.
    fn shown_item(&self, entry: Entry) -> details_pane::Shown {
        let folder = self.current.borrow().clone();
        details_pane::Shown {
            icon: self.kinds.borrow()[entry.kind as usize].system_icon,
            // Asking for a Linux distribution's would start it.
            has_picture: !fs_model::holds_only_roots(&folder),
            entry,
            folder,
        }
    }

    /// What the details pane has of the one item that is selected, and the file to read more of.
    fn item_details(&self, target: Target) -> (details_pane::Content, Option<details_pane::File>) {
        if let Target::Quick(index) = target {
            let link = self.quick_links.borrow().get(index).cloned();
            return (link.map(|l| self.link_details(l)).unwrap_or_default(), None);
        }
        let entry = match target {
            Target::Item(index) => self.entries.borrow().get(index as usize).cloned(),
            _ => None,
        };
        let Some(entry) = entry else {
            return Default::default();
        };
        let folder = self.current.borrow().clone();
        let name = self.label(&entry);
        let (icon, type_name) = {
            let kinds = self.kinds.borrow();
            let kind = &kinds[entry.kind as usize];
            let own = self.own_icon(&entry, kind).and_then(|own| {
                let icons = self.row_icon_index.borrow();
                icons
                    .iter()
                    .find(|&(_, &row)| row == own)
                    .map(|(&icon, _)| icon)
            });
            (own.unwrap_or(kind.system_icon), kind.type_name.clone())
        };
        let rows = {
            let drives = self.drives.borrow();
            let drive = Drive::of(&entry, &drives);
            fs_model::detail_rows(&entry, &type_name, &folder, drive, &date_text)
        };
        // Reading a file that is online only would download it.
        let readable = !entry.is_dir
            && !entry.in_archive
            && !fs_model::is_online_only(entry.attributes)
            && !fs_model::holds_only_roots(&folder);
        let file = readable.then(|| details_pane::File {
            path: folder.join(&entry.name),
            entry: entry.clone(),
        });
        let content = details_pane::Content {
            name,
            // Devices have one too, as in Explorer, though not folders.
            icon: (!entry.is_dir || fs_model::device_path(&entry.name).is_some()).then_some(icon),
            rows,
            hint: false,
            share: !entry.is_dir && self.can_share(target),
            properties: !self.is_linux(target) && !self.is_server(target),
            items: vec![self.shown_item(entry)],
        };
        (content, file)
    }

    /// The same for a Quick access folder on the Home page.
    fn link_details(&self, link: QuickLink) -> details_pane::Content {
        let mut entry = Entry {
            name: link.path.to_string_lossy().into_owned(),
            is_dir: true,
            ..Entry::default()
        };
        entry.kind = self.kind_for(&entry);
        let type_name = self.kinds.borrow()[entry.kind as usize].type_name.clone();
        // Neither a distribution nor another computer is to be asked for anything yet.
        let has_picture = !entry.name.starts_with(r"\\");
        details_pane::Content {
            name: link.name,
            rows: fs_model::detail_rows(&entry, &type_name, Path::new(""), None, &date_text),
            properties: true,
            items: vec![details_pane::Shown {
                entry,
                folder: PathBuf::new(),
                icon: link.icon,
                has_picture,
            }],
            ..Default::default()
        }
    }

    /// What it has while nothing is selected: the place being shown.
    fn place_details(&self) -> details_pane::Content {
        let folder = self.current.borrow().clone();
        let page = self.page_kind.get();
        // Those that aren't on the disk, as the shell calls them.
        let name = match page {
            Page::Home => "shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}".into(),
            Page::Drives => "::{20d04fe0-3aea-1069-a2d8-08002b30309d}".into(),
            Page::Network => "::{f02c1a0d-be21-4350-88b0-7367fc96ef3c}".into(),
            _ if folder.as_os_str().is_empty() => "::{20d04fe0-3aea-1069-a2d8-08002b30309d}".into(),
            _ => folder.to_string_lossy().into_owned(),
        };
        let icon = match page {
            Page::Server => stock_icon(SIID_SERVER),
            Page::Drives => stock_icon(SIID_DESKTOPPC),
            Page::Network => stock_icon(SIID_MYNETWORK),
            _ if fs_model::is_linux_root(&folder) => Some(self.distribution_icon()),
            _ => None,
        };
        let tiles = match page {
            Page::Home => self.quick_links.borrow().len(),
            _ => 0,
        };
        let count = self.entries.borrow().len() + tiles;
        details_pane::Content {
            name: fs_model::place_and_count(&self.place_name.borrow(), count),
            hint: true,
            items: vec![details_pane::Shown {
                entry: Entry {
                    name,
                    is_dir: true,
                    ..Entry::default()
                },
                folder: PathBuf::new(),
                icon: icon.unwrap_or(self.folder_icon),
                has_picture: page != Page::Server && !fs_model::is_linux_root(&folder),
            }],
            ..Default::default()
        }
    }

    /// Selection changes can come in bursts (one per item), so the status bar and toolbar
    /// are updated once, after the burst.
    fn request_status_update(&self) {
        if !self.status_pending.replace(true) {
            unsafe { PostMessageW(self.main, WM_UPDATE_STATUS, 0, 0) };
        }
    }

    /// Puts items in the order to show them in: by group, if they are grouped, and sorted
    /// within each.
    fn sort_entries(&self, entries: &mut Vec<Entry>) {
        if self.at_home() {
            // Recent files stay as Windows gives them, the latest first.
            return;
        }
        let (by, ascending) = self.sort.get();
        let kinds = self.kinds.borrow();
        let type_name = |e: &Entry| kinds[e.kind as usize].type_name.as_str();
        let drives = self.drives.borrow();
        fs_model::sort_entries(entries, by, ascending, &type_name, &drives);
        if let Some((column, ascending)) = self.grouped_by() {
            self.grouping(&kinds, &drives)
                .sort_groups(entries, column, ascending);
        }
    }

    /// How to group the items shown. Linux distributions aren't grouped, as they have none of the
    /// columns, nor are the files on the Home page.
    fn grouped_by(&self) -> Option<(Column, bool)> {
        self.group_by
            .get()
            .filter(|_| !self.showing_linux() && !self.at_home())
    }

    /// The groups that items sorted by `sort_entries` are in. None if they aren't grouped.
    fn group_runs(&self, entries: &[Entry]) -> Vec<GroupRun> {
        self.grouped_by().map_or(Vec::new(), |(column, _)| {
            let kinds = self.kinds.borrow();
            self.grouping(&kinds, &self.drives.borrow())
                .runs(entries, column)
        })
    }

    /// A click on a column header: sort by that column, or flip the order if it already is.
    fn sort_by_column(&self, index: i32) {
        if self.at_home() {
            return;
        }
        let Some(by) = self.columns().at(index).filter(|by| by.can_sort()) else {
            return;
        };
        let (current, ascending) = self.sort.get();
        // A new column starts ascending, except dates and sizes, which start newest/largest first.
        let ascending = if current == by {
            !ascending
        } else {
            !by.starts_descending()
        };
        self.sort_by(by, ascending);
    }

    fn sort_by(&self, by: Column, ascending: bool) {
        if self.sort.replace((by, ascending)) != (by, ascending) {
            self.look_changed();
            self.order_changed();
        }
    }

    /// Groups the contents by a column, in ascending or descending order, or not at all.
    fn set_group_by(&self, group_by: Option<(Column, bool)>) {
        let old = self.group_by.replace(group_by);
        if old != group_by {
            self.look_changed();
            if self.view.get() == View::List && old.is_some() != group_by.is_some() {
                self.show_view();
            }
            self.order_changed();
            self.scroll_to_top();
        }
    }

    /// Puts the items in order again after the sorting or grouping changed.
    fn order_changed(&self) {
        let mut entries = self.entries.borrow().clone();
        self.sort_entries(&mut entries);
        let count = entries.len();
        let runs = self.group_runs(&entries);
        *self.entries.borrow_mut() = entries;
        self.update_headings();

        let mut none: LVITEMW = unsafe { std::mem::zeroed() };
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        send(
            self.list,
            LVM_SETITEMSTATE,
            usize::MAX,
            &none as *const _ as isize,
        );
        if self.groups.any() || !runs.is_empty() {
            self.groups.show(runs, true);
            self.groups.set_count(count, LVSICF_NOSCROLL);
            self.arrange_columns(true);
        }
        unsafe { InvalidateRect(self.list, null(), 1) };
    }

    /// Shows the up/down arrow on the sorted column's heading and a tick on those of filtered
    /// columns, and clears them from the others. Every heading gets the arrow, seen when the
    /// mouse is over it, that opens its filter.
    fn update_headings(&self) {
        let (by, ascending) = self.sort.get();
        let home = self.at_home();
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        for (index, column) in self.columns().by_index().enumerate() {
            let mut item: HDITEMW = unsafe { std::mem::zeroed() };
            item.mask = HDI_FORMAT;
            send(header, HDM_GETITEMW, index, &mut item as *mut _ as isize);
            item.fmt &= !(HDF_SORTUP | HDF_SORTDOWN | HDF_SPLITBUTTON);
            // The files on the Home page can't be sorted or filtered.
            if !home && column.can_sort() {
                item.fmt |= HDF_SPLITBUTTON;
            }
            if column == by && !home {
                item.fmt |= if ascending { HDF_SORTUP } else { HDF_SORTDOWN };
            }
            let tick = if self.filters.borrow().has(column) {
                " \u{2713}"
            } else {
                ""
            };
            let title = self.title_of(column);
            let mut text = wide(&format!("{title}{tick}"));
            item.mask |= HDI_TEXT;
            item.pszText = text.as_mut_ptr();
            send(header, HDM_SETITEMW, index, &item as *const _ as isize);
        }
    }

    // ---- Column filters ----

    /// How items are grouped in the column filters, as things are now.
    fn grouping<'k>(
        &self,
        kinds: &'k [Kind],
        drives: &'k [Drive],
    ) -> Grouping<'k, impl Fn(&Entry) -> &'k str, impl Fn(u64) -> Option<i64>> {
        Grouping {
            drives,
            type_name: |e: &Entry| kinds[e.kind as usize].type_name.as_str(),
            local_day,
            today: local_day(filetime_now()).unwrap_or_default(),
            first_weekday: first_weekday(),
        }
    }

    /// Splits all of the folder's items into those to show, which are returned sorted, and
    /// those the filters leave out, which are kept in `filtered_out`.
    fn filter_entries(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        let filters = self.filters.borrow();
        let mut rest = Vec::new();
        if !filters.is_empty() {
            let kinds = self.kinds.borrow();
            let drives = self.drives.borrow();
            let grouping = self.grouping(&kinds, &drives);
            (entries, rest) = entries
                .into_iter()
                .partition(|e| filters.allow(e, &grouping));
            entries.shrink_to_fit();
            rest.shrink_to_fit();
        }
        *self.filtered_out.borrow_mut() = rest;
        self.sort_entries(&mut entries);
        entries
    }

    /// Brings the list and headings up to date after the filters changed. Selected items
    /// that are still shown stay selected.
    fn apply_filters(&self) {
        let mut all = self.entries.borrow().clone();
        all.append(&mut self.filtered_out.borrow_mut());
        let entries = self.filter_entries(all);
        self.scroll_to_top();
        self.replace_entries(entries);
        self.update_headings();
    }

    /// Unticks everything in every column, leaving it to the caller to update the list.
    fn clear_filters(&self) {
        self.close_filter();
        if !self.filters.take().is_empty() {
            self.update_headings();
        }
    }

    /// The arrow on a column's heading: drops down the choices to filter it by.
    fn open_filter(&self, index: i32) {
        self.close_filter();
        if self.at_home() {
            return;
        }
        let Some(column) = self.columns().at(index) else {
            return;
        };
        // A click on the arrow while its list is open closes the list, then gets here.
        let just_closed = self.filter_closed.take();
        if self.filter_column.get() == column
            && just_closed.is_some_and(|at| at.elapsed() < Duration::from_millis(200))
        {
            return;
        }
        let choices = {
            let (entries, filtered_out) = (self.entries.borrow(), self.filtered_out.borrow());
            let kinds = self.kinds.borrow();
            let all = entries.iter().chain(filtered_out.iter());
            self.grouping(&kinds, &self.drives.borrow()).choices(
                all,
                column,
                &self.filters.borrow(),
            )
        };
        if choices.is_empty() {
            return;
        }
        let size = self.icon_size();
        // Destroyed by the list that uses it.
        let icons = unsafe { ImageList_Create(size, size, ILC_COLOR32 | ILC_MASK, 8, 8) };
        let rows: Vec<filter::Choice> = {
            let filters = self.filters.borrow();
            let ticked = filters.ticked(column);
            choices
                .iter()
                .map(|group| filter::Choice {
                    text: wide(&group.label),
                    icon: unsafe {
                        add_system_icon(self.choice_icon(column, &group.label), size, icons)
                    },
                    ticked: ticked.contains(group),
                })
                .collect()
        };
        self.filter_column.set(column);
        *self.filter_choices.borrow_mut() = choices;

        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        let mut heading: RECT = unsafe { std::mem::zeroed() };
        send(
            header,
            HDM_GETITEMRECT,
            index as usize,
            &mut heading as *mut _ as isize,
        );
        unsafe { MapWindowPoints(header, null_mut(), &mut heading as *mut _ as *mut POINT, 2) };
        let days = (column.is_date() && self.options.get().calendar)
            .then(|| self.filters.borrow().days(column));
        let popup = filter::open(
            self.main,
            self.fonts.get().text,
            self.scale.get(),
            heading,
            icons,
            &rows,
            days,
        );
        self.filter_popup.set(popup);
        unsafe { SetWindowSubclass(header, Some(hold_highlight_proc), 1, 0) };
    }

    /// The icon beside a choice in a column's filter, in the system image list: a file
    /// type's own, or else Windows' icon for a group of items.
    fn choice_icon(&self, column: Column, label: &str) -> i32 {
        let kinds = self.kinds.borrow();
        let kind = match column {
            Column::Type => kinds.iter().find(|kind| kind.type_name == label),
            Column::Extension => label.strip_prefix('.').and_then(|extension| {
                let index = *self.kind_by_ext.borrow().get(extension)?;
                kinds.get(index as usize)
            }),
            _ => None,
        };
        if let Some(kind) = kind {
            return kind.system_icon;
        }
        stock_icon(SIID_STACK).unwrap_or(self.folder_icon)
    }

    /// A choice in the open list was ticked or unticked.
    fn filter_ticked(&self, index: usize, ticked: bool) {
        if self.filter_popup.get().is_null() {
            return;
        }
        let Some(group) = self.filter_choices.borrow().get(index).cloned() else {
            return;
        };
        let column = self.filter_column.get();
        let changed = self.filters.borrow_mut().set(column, &group, ticked);
        if changed {
            self.apply_filters();
        }
    }

    /// Days were picked in the open list's calendar, or (if `None`) are no longer picked.
    fn filter_days(&self, days: Option<fs_model::Days>) {
        if self.filter_popup.get().is_null() {
            return;
        }
        let column = self.filter_column.get();
        let changed = self.filters.borrow_mut().set_days(column, days);
        if changed {
            self.apply_filters();
        }
    }

    fn close_filter(&self) {
        let popup = self.filter_popup.replace(null_mut());
        if popup.is_null() {
            return;
        }
        self.filter_closed.set(Some(Instant::now()));
        // The heading can lose its highlight now. It gets it back if the mouse is on it.
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        unsafe { RemoveWindowSubclass(header, Some(hold_highlight_proc), 1) };
        send(header, WM_MOUSELEAVE, 0, 0);
        unsafe {
            // Closed from the keyboard: that goes to the list, not wherever Windows picks.
            if GetActiveWindow() == popup {
                SetFocus(self.list);
            }
            DestroyWindow(popup);
        }
    }

    /// The icon of an item in the folder being shown that has its own (a program's icon, or one
    /// picked for a folder), read from the disk the first time its row is drawn.
    fn own_icon(&self, entry: &Entry, kind: &Kind) -> Option<i32> {
        let name = &entry.name;
        // Reading the icon of a file that is online only would download the file.
        let may_have = if entry.is_real_folder() {
            fs_model::may_have_own_icon(entry.attributes)
        } else {
            kind.own_icons && !fs_model::is_online_only(entry.attributes)
        };
        if !may_have {
            return None;
        }
        // -1 remembers an item whose icon couldn't be read, so it isn't tried on every draw.
        if let Some(&icon) = self.file_icons.borrow().get(name) {
            return (icon >= 0).then_some(icon);
        }
        let path = self.current.borrow().join(name);
        let found = if entry.is_dir {
            own_folder_icon(&path, entry.attributes)
        } else {
            Some(shell_info(&wide_path(&path), 0, 0).iIcon).filter(|&icon| icon > 0)
        };
        let icon = found.map_or(-1, |icon| self.row_icon(icon));
        self.file_icons.borrow_mut().insert(name.clone(), icon);
        (icon >= 0).then_some(icon)
    }

    // ---- Views ----

    /// Changes how the contents pane shows its items, and remembers it for the folder or for new
    /// windows.
    fn set_view(&self, view: View) {
        if view == self.shown_view() {
            return;
        }
        if self.at_home() {
            if matches!(view, View::Tiles | View::Content) {
                self.home_content.set(view == View::Content);
                self.layout();
                unsafe { InvalidateRect(self.tiles, null(), 1) };
                options::save_home_content(view == View::Content);
            }
            return;
        }
        self.close_filter();
        self.save_column_widths();
        self.keep_place(|| {
            self.view.set(view);
            self.pictures.clear();
            self.show_view();
        });
        match self.page_kind.get() {
            Page::Drives => options::save_drive_view(view),
            // Only for this window.
            Page::Network | Page::Server => {}
            _ if self.look.get().is_some() => self.look_changed(),
            _ => options::save_view(view),
        }
    }

    /// Makes a change to how the list lays out its items, and scrolls it back to the item in
    /// use, or else to the first one that was in sight.
    fn keep_place(&self, change: impl FnOnce()) {
        let next = |flags: u32| send(self.list, LVM_GETNEXTITEM, usize::MAX, flags as isize);
        let mut keep = next(LVNI_SELECTED | LVNI_FOCUSED);
        if keep < 0 {
            keep = next(LVNI_SELECTED);
        }
        let count = self.entries.borrow().len();
        let hidden = keep >= 0 && self.groups.is_hidden(keep as usize);
        if (keep < 0 || hidden) && count > 0 {
            keep = self.first_in_sight(count) as isize;
        }
        change();
        if keep >= 0 {
            // Scrolling back up to it from the end leaves it at the top.
            self.groups.ensure_visible(count - 1);
            self.groups.ensure_visible(keep as usize);
            if keep == 0 {
                // Its group's heading too.
                self.scroll_to_top();
            }
        }
    }

    /// Scrolls the list all the way up, to the first group's heading if it has groups.
    fn scroll_to_top(&self) {
        self.scroll_home(0);
        if self.entries.borrow().is_empty() {
            return;
        }
        self.groups.ensure_visible(0);
        if self.groups.shown() {
            send(self.list, WM_VSCROLL, SB_TOP as usize, 0);
        }
    }

    /// The first item that isn't scrolled out of sight, of `count`.
    fn first_in_sight(&self, count: usize) -> usize {
        if self.groups.in_columns() {
            let first = (0..count).find(|&i| self.item_rect(i as i32, LVIR_BOUNDS).right > 0);
            return first.unwrap_or(0);
        }
        if self.view.get() == View::List {
            return send(self.list, LVM_GETTOPINDEX, 0, 0).max(0) as usize;
        }
        // The list only knows this for views in rows, so look for it. Each item is level
        // with the one before it or further down.
        let top = if self.view.get() == View::Details {
            let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(header, &mut rc) };
            rc.bottom
        } else {
            0
        };
        let above = |index: i32| self.item_rect(index, LVIR_ICON).bottom <= top;
        if self.groups.shown() {
            // Items in collapsed groups aren't anywhere.
            let open = self.groups.open_items(count);
            let first = open.partition_point(|&index| above(index as i32));
            return open.get(first).or(open.last()).copied().unwrap_or(0);
        }
        let (mut low, mut high) = (0, count - 1);
        while low < high {
            let middle = (low + high) / 2;
            if above(middle as i32) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Sets the list up for the view in use.
    fn show_view(&self) {
        let view = self.view.get();
        let blank = |w, h| unsafe { ImageList_Create(w, h, ILC_COLOR, 0, 1) };
        let size = view.picture_pixels(self.scale.get());
        // The size of an icon as the list sees it, which in the tiles view is the whole
        // tile, and in the content view as tall as a row. The rest of those is ours to draw.
        let blank_icons = match (view, size) {
            (View::Tiles, _) => blank(self.px(TILE_WIDTH), self.px(TILE_HEIGHT)),
            (View::Content, Some(size)) => blank(size, self.px(CONTENT_HEIGHT)),
            (_, Some(size)) => blank(size, size),
            (_, None) => 0,
        };
        let (large, small) = match view {
            View::Content => (0, blank_icons),
            _ => (blank_icons, self.row_icons.get()),
        };
        let columns = view == View::List && self.group_by.get().is_some();
        let columns = self.groups.use_columns(columns);
        let mode = match view {
            View::ExtraLargeIcons | View::LargeIcons | View::MediumIcons | View::Tiles => {
                LV_VIEW_ICON
            }
            View::SmallIcons => LV_VIEW_SMALLICON,
            // The control has no groups in its own list view.
            View::List if columns => LV_VIEW_SMALLICON,
            View::List => LV_VIEW_LIST,
            View::Details | View::Content => LV_VIEW_DETAILS,
        };
        send(self.list, WM_SETREDRAW, 0, 0);
        unsafe {
            let style = GetWindowLongPtrW(self.list, GWL_STYLE);
            let no_headings = LVS_NOCOLUMNHEADER as isize;
            let style = if view == View::Content {
                style | no_headings
            } else {
                style & !no_headings
            };
            // Which groups in columns turn off.
            let style = style | LVS_AUTOARRANGE as isize;
            SetWindowLongPtrW(self.list, GWL_STYLE, style);
        }
        send(self.list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, large);
        send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, small);
        let old_icons = self.blank_icons.replace(blank_icons);
        if old_icons != 0 {
            unsafe { ImageList_Destroy(old_icons) };
        }
        let no_labels = if view == View::Tiles {
            LVS_EX_HIDELABELS
        } else {
            0
        };
        send(
            self.list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            LVS_EX_HIDELABELS as usize,
            no_labels as isize,
        );
        send(self.list, LVM_SETVIEW, mode as usize, 0);
        self.groups.set_indent(self.px(GROUP_INDENT));
        let spacing = match (view, size) {
            (View::Tiles, _) => Some((
                self.px(TILE_WIDTH) + self.px(4.0),
                self.px(TILE_HEIGHT) + self.px(4.0),
            )),
            // Room for two lines of a name under the picture, as wide as Explorer has it.
            (_, Some(size)) if mode == LV_VIEW_ICON => Some((
                (size + self.px(28.0)).max(self.px(100.0)),
                size + 2 * self.fonts.get().text_h + self.px(20.0),
            )),
            _ => None,
        };
        if let Some((x, y)) = spacing {
            send(self.list, LVM_SETICONSPACING, 0, (y << 16 | x) as isize);
        }
        if mode == LV_VIEW_DETAILS {
            self.rebuild_columns();
        }
        self.name_width.set(0);
        self.fit_names();
        if view == View::SmallIcons {
            // Otherwise it can leave an item where it was before the widths were set.
            let count = self.entries.borrow().len();
            self.groups.set_count(count, LVSICF_NOSCROLL);
        }
        self.arrange_columns(true);
        send(self.list, WM_SETREDRAW, 1, 0);
        // The scroll bars and headings may have come or gone too.
        let everything = RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN;
        unsafe { RedrawWindow(self.list, null(), null_mut(), everything) };
    }

    /// Gives the list the columns picked in the options, or in the content view only the
    /// first, as wide as the list.
    fn rebuild_columns(&self) {
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        // The first is always Name, and stays.
        for index in (1..send(header, HDM_GETITEMCOUNT, 0, 0)).rev() {
            send(self.list, LVM_DELETECOLUMN, index as usize, 0);
        }
        if self.view.get() == View::Content {
            self.fit_content();
            return;
        }
        let columns = self.columns();
        let widths = self.widths_of(self.options.get());
        for (index, column) in columns.by_index().enumerate() {
            let width = widths.pixels(column, self.scale.get());
            if index == 0 {
                send(self.list, LVM_SETCOLUMNWIDTH, 0, width as isize);
            } else {
                insert_column(self.list, index, column, width);
            }
        }
        set_column_order(self.list, columns);
        self.update_headings();
        self.fit_files();
    }

    /// In the content view, makes the rows as wide as the list.
    fn fit_content(&self) {
        if self.view.get() == View::Content
            && let Some(width) = self.content_width()
        {
            send(self.list, LVM_SETCOLUMNWIDTH, 0, width as isize);
            unsafe { InvalidateRect(self.list, null(), 1) };
        }
    }

    /// How wide the content view's rows should be, if they aren't.
    fn content_width(&self) -> Option<i32> {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.list, &mut rc) };
        let width = send(self.list, LVM_GETCOLUMNWIDTH, 0, 0) as i32;
        (width != rc.right).then_some(rc.right)
    }

    /// In the list view, puts each group in columns of its own, side by side, as Explorer does.
    /// If the items aren't new (`moved`), only when that changes anything.
    fn arrange_columns(&self, moved: bool) {
        if !self.groups.in_columns() {
            return;
        }
        let entries = self.entries.borrow().len();
        let mut runs = self.group_runs(&self.entries.borrow());
        // The Linux distributions aren't in groups.
        let headings = !runs.is_empty();
        if !headings {
            runs.push(GroupRun {
                label: String::new(),
                start: 0,
                count: entries,
            });
        }
        let widths: Vec<i32> = runs
            .iter()
            .map(|run| {
                let text = text_width(self.fonts.get().text, wide(&run.label).as_ptr());
                text + self.px(COLUMN_HEADING_LEFT + ITEM_PAD)
            })
            .collect();
        let mut client: RECT = unsafe { std::mem::zeroed() };
        let scroll_bar = unsafe {
            GetClientRect(self.list, &mut client);
            GetSystemMetricsForDpi(SM_CYHSCROLL, dpi(self.scale.get()))
        };
        let style = unsafe { GetWindowLongPtrW(self.list, GWL_STYLE) };
        // So that it doesn't depend on whether there is one now.
        if style & WS_HSCROLL as isize != 0 {
            client.bottom += scroll_bar;
        }
        let sizes = ColumnSizes {
            item: self.name_width.get(),
            row: self.list_row(),
            indent: if headings { self.px(COLUMN_INDENT) } else { 0 },
            column_gap: self.px(8.0),
            group_gap: self.px(1.0),
            left: if headings { self.px(GROUP_INDENT) } else { 0 },
            top: if headings { self.px(COLUMNS_TOP) } else { 0 },
            width: client.right,
            height: client.bottom,
            scroll_bar,
        };
        let columns = GroupColumns::new(&runs, &widths, sizes);
        self.groups.arrange(columns, entries, moved);
    }

    /// Draws the headings of groups in columns. They have no arrows, as in Explorer.
    fn paint_column_headings(&self, dc: HDC) {
        let format = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        unsafe {
            let saved = SaveDC(dc);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, group_color());
            SelectObject(dc, self.fonts.get().text);
            for (label, mut place) in self.groups.column_headings() {
                if RectVisible(dc, &place) != 0 {
                    place.left += self.px(COLUMN_HEADING_LEFT);
                    place.top += self.px(COLUMN_HEADING_TOP);
                    DrawTextW(dc, wide(&label).as_ptr(), -1, &mut place, format);
                }
            }
            RestoreDC(dc, saved);
        }
    }

    /// Selects a run of items and nothing else, or also what was selected if `add`.
    fn select_run(&self, items: Range<usize>, add: bool) {
        if !add {
            self.select_none();
        }
        for index in items {
            self.mark_selected(index, true);
        }
    }

    /// Moves through groups in columns with the keyboard. The control goes by where items are,
    /// and would stop at the bottom of a column. Returns whether the key was one for this.
    fn move_in_columns(&self, key: u16) -> bool {
        let count = self.entries.borrow().len();
        let held = |key: u16| unsafe { GetKeyState(key.into()) < 0 };
        if !self.groups.in_columns() || count == 0 || held(VK_MENU) {
            return false;
        }
        let focused = send(
            self.list,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_FOCUSED as isize,
        );
        let focused = usize::try_from(focused).ok();
        let to = match key {
            VK_UP => focused.map_or(0, |index| index.saturating_sub(1)),
            VK_DOWN => focused.map_or(0, |index| (index + 1).min(count - 1)),
            VK_HOME => 0,
            VK_END => count - 1,
            _ => return false,
        };
        if held(VK_SHIFT) {
            let mark = send(self.list, LVM_GETSELECTIONMARK, 0, 0);
            let from = usize::try_from(mark).map_or(to, |mark| mark.min(count - 1));
            self.select_run(from.min(to)..from.max(to) + 1, held(VK_CONTROL));
        } else if !held(VK_CONTROL) {
            self.select_run(to..to + 1, false);
            send(self.list, LVM_SETSELECTIONMARK, 0, to as isize);
        }
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.state = LVIS_FOCUSED;
        item.stateMask = LVIS_FOCUSED;
        send(self.list, LVM_SETITEMSTATE, to, &item as *const _ as isize);
        self.groups.ensure_visible(to);
        true
    }

    /// In the list and small icons views, makes the columns wide enough for the longest
    /// name, which a virtual list can't work out for itself.
    fn fit_names(&self) {
        if !matches!(self.view.get(), View::List | View::SmallIcons) {
            return;
        }
        let entries = self.entries.borrow();
        // The names with the most characters are near enough the widest.
        let mut longest: Vec<&Entry> = entries.iter().collect();
        const MEASURED: usize = 50;
        if longest.len() > MEASURED {
            let length = |entry: &&Entry| std::cmp::Reverse(entry.file_name().len());
            longest.select_nth_unstable_by_key(MEASURED, length);
            longest.truncate(MEASURED);
        }
        let widest = longest
            .into_iter()
            .map(|entry| text_width(self.fonts.get().text, wide(&self.label(entry)).as_ptr()))
            .max()
            .unwrap_or_default();
        // The icon and some space. Groups in columns are closer together, as in Explorer.
        let rest = if self.groups.in_columns() { 26.0 } else { 40.0 };
        let width = widest.min(self.px(NAME_LIMIT)) + self.px(rest);
        if self.name_width.replace(width) == width {
            return;
        }
        send(self.list, LVM_SETCOLUMNWIDTH, 0, width as isize);
        if self.view.get() == View::SmallIcons || self.groups.in_columns() {
            // That only set how wide the items are. This sets how far apart, but only when
            // it comes second. It leaves their height alone.
            let spacing = self.list_row() << 16 | width;
            send(self.list, LVM_SETICONSPACING, 0, spacing as isize);
        }
    }

    /// An item's name as it is shown. For a drive that is its label, "Local Disk (C:)",
    /// which the tree keeps.
    fn label(&self, entry: &Entry) -> String {
        if fs_model::is_drive_root(&entry.name) {
            let item = self.find_tree_item(Path::new(&entry.name));
            tree_item(self.tree, item).0
        } else if self.hides_extension(entry) {
            fs_model::without_extension(entry).to_owned()
        } else {
            entry.file_name().to_owned()
        }
    }

    /// Whether a file's name is shown without its extension.
    fn hides_extension(&self, entry: &Entry) -> bool {
        match self.kinds.borrow()[entry.kind as usize].extension {
            ExtensionShown::Always => false,
            ExtensionShown::Usually => self.options.get().explorer.hide_extensions,
            ExtensionShown::Never => true,
        }
    }

    /// The color for the name of a compressed or encrypted file, if it is to have one. They are
    /// Explorer's.
    fn name_color(&self, entry: &Entry) -> Option<COLORREF> {
        const COMPRESSED: COLORREF = 0x00FF_0000; // blue
        const ENCRYPTED: COLORREF = 0x000D_9213; // green
        if !self.options.get().explorer.color {
            None
        } else if entry.attributes & FILE_ATTRIBUTE_ENCRYPTED != 0 {
            Some(ENCRYPTED)
        } else {
            (entry.attributes & FILE_ATTRIBUTE_COMPRESSED != 0).then_some(COMPRESSED)
        }
    }

    /// Part of an item's place in the list (one of the `LVIR_` values).
    fn item_rect(&self, index: i32, part: u32) -> RECT {
        self.groups.item_rect(index, part)
    }

    /// Lays out an item in the tiles or content view.
    fn item_parts(&self, index: i32) -> Option<ItemParts> {
        let content = self.view.get() == View::Content;
        let part = if content { LVIR_BOUNDS } else { LVIR_ICON };
        let mut bounds = self.item_rect(index, part);
        if content {
            if self.groups.shown() {
                bounds.left += self.px(GROUP_INDENT);
            }
        } else {
            // The list puts the tiles right beside each other.
            bounds.right -= self.px(4.0);
        }
        let entries = self.entries.borrow();
        let entry = entries.get(index as usize)?;
        let type_name = {
            let kinds = self.kinds.borrow();
            kinds[entry.kind as usize].type_name.clone()
        };
        let size =
            (!entry.is_dir && !self.showing_network()).then(|| fs_model::format_size(entry.size));
        let drives = self.drives.borrow();
        let drive = Drive::of(entry, &drives).filter(|_| self.showing_drives());
        let space = drive.and_then(|drive| drive.space);

        let pad = self.px(ITEM_PAD);
        let picture_size = self.view.get().picture_pixels(self.scale.get())?;
        let top = (bounds.top + bounds.bottom - picture_size) / 2;
        let picture = RECT {
            left: bounds.left + pad,
            top,
            right: bounds.left + pad + picture_size,
            bottom: top + picture_size,
        };
        let line_h = self.fonts.get().text_h;
        let place = |lines: Vec<String>, left: i32, right: i32| {
            let top = (bounds.top + bounds.bottom - line_h * lines.len() as i32) / 2;
            let lines = lines.into_iter().enumerate();
            lines.map(move |(i, text)| {
                let top = top + line_h * i as i32;
                let bottom = top + line_h;
                let line = RECT {
                    left,
                    top,
                    right,
                    bottom,
                };
                (text, line)
            })
        };
        let left = picture.right + pad;
        let mut right = bounds.right - pad;
        let mut lines = vec![self.label(entry)];
        let mut texts = Vec::new();
        if content {
            if space.is_some() {
                // The bar's place.
                lines.push(String::new());
            } else if self.searching() {
                lines.push(entry.folder().to_owned());
            } else if !entry.is_dir && !self.showing_network() {
                lines.push(format!("Type: {type_name}"));
            }
            let mut end = Vec::new();
            if entry.modified != 0 {
                let mut date = [0u16; 80];
                unsafe { write_filetime(date.as_mut_ptr(), date.len() as i32, entry.modified) };
                end.push(format!("Date modified: {}", from_wide(&date)));
            }
            end.extend(size.map(|size| format!("Size: {size}")));
            let width = bounds.right - bounds.left;
            if let (Some(drive), Some(space)) = (drive, space) {
                end = vec![drive.file_system.clone(), space.text()];
            }
            if width >= self.px(CONTENT_END_FROM) || space.is_some() {
                // How full a drive is shows however narrow the row is, as in Explorer.
                let start = right - self.px(CONTENT_END).min(width * 2 / 5);
                texts.extend(place(end, start, right));
                right = start - pad;
            }
        } else if let Some(space) = space {
            lines.extend([String::new(), space.text()]);
        } else if !self.showing_network() {
            // In Explorer, what is in Network only has its name.
            lines.push(type_name);
            lines.extend(size);
        }
        texts.splice(0..0, place(lines, left, right));
        let bar = space.map(|space| (self.bar_in(&texts[1].1), space));
        Some(ItemParts {
            bounds,
            picture,
            texts,
            bar,
        })
    }

    /// The place of a bar in the middle of a line or cell, as high as Explorer's.
    fn bar_in(&self, line: &RECT) -> RECT {
        let height = self.px(13.0).min(line.bottom - line.top);
        let top = (line.top + line.bottom - height) / 2;
        RECT {
            top,
            bottom: top + height,
            ..*line
        }
    }

    /// Draws a drive's bar in its cell of the Percent Full column.
    fn paint_percent_full(&self, dc: HDC, index: i32, cell: &RECT) {
        let space = {
            let entries = self.entries.borrow();
            let drives = self.drives.borrow();
            let entry = entries.get(index as usize);
            let drive = entry.and_then(|entry| Drive::of(entry, &drives));
            drive.and_then(|drive| drive.space)
        };
        let pad = self.px(6.0);
        let cell = RECT {
            left: cell.left + pad,
            right: cell.right - pad,
            ..*cell
        };
        // There may be no room, in a column that was made narrow.
        if let Some(space) = space.filter(|_| cell.right - cell.left > 2) {
            paint_bar(dc, &self.bar_in(&cell), space);
        }
    }

    /// Draws an item in the tiles or content view, all of it.
    fn paint_item(&self, draw: &NMCUSTOMDRAW) {
        let index = draw.dwItemSpec as i32;
        let Some(ItemParts {
            bounds,
            picture,
            texts,
            bar,
        }) = self.item_parts(index)
        else {
            return;
        };
        let state = send(
            self.list,
            LVM_GETITEMSTATE,
            index as usize,
            (LVIS_SELECTED | LVIS_FOCUSED) as isize,
        ) as u32;
        let dropping = self.drop_highlight.get() == (self.list, index as isize);
        let selected = dropping || state & LVIS_SELECTED != 0;
        // The list doesn't always say so in the state.
        let hot = draw.uItemState & CDIS_HOT != 0
            || send(self.list, LVM_GETHOTITEM, 0, 0) == index as isize;
        let in_use = dropping
            || unsafe { GetFocus() } == self.list
            || send(self.list, LVM_GETEDITCONTROL, 0, 0) != 0;
        let dc = draw.hdc;
        unsafe {
            let saved = SaveDC(dc);
            // When the pointer moves onto an item, the list has it drawn over what is there,
            // which would make the text look bold.
            FillRect(dc, &bounds, GetSysColorBrush(COLOR_WINDOW));
            let name_color = {
                let entries = self.entries.borrow();
                entries.get(index as usize).and_then(|e| self.name_color(e))
            };
            let mut text_color = name_color.unwrap_or(GetSysColor(COLOR_WINDOWTEXT));
            let mut faint_color = GetSysColor(COLOR_GRAYTEXT);
            if self.view.get() == View::Content {
                // A line between the rows, as in Explorer.
                let line = RECT {
                    left: bounds.left + self.px(ITEM_PAD),
                    top: bounds.bottom - 1,
                    right: bounds.right - self.px(ITEM_PAD),
                    bottom: bounds.bottom,
                };
                FillRect(dc, &line, GetSysColorBrush(COLOR_3DLIGHT));
            }
            if paint_item_background(self.list, dc, &bounds, (selected, hot, in_use)) {
                text_color = GetSysColor(COLOR_HIGHLIGHTTEXT);
                faint_color = text_color;
            }
            self.paint_picture(dc, index, picture);
            SetBkMode(dc, TRANSPARENT as i32);
            let fonts = self.fonts.get();
            let underlined = match self.underline.get() {
                Underline::No => false,
                Underline::Pointed => hot,
                Underline::All => true,
            };
            // All of the texts, as Explorer underlines all of the columns.
            SelectObject(
                dc,
                if underlined {
                    fonts.underlined
                } else {
                    fonts.text
                },
            );
            for (i, (text, mut rect)) in texts.into_iter().enumerate() {
                SetTextColor(dc, if i == 0 { text_color } else { faint_color });
                DrawTextW(
                    dc,
                    wide(&text).as_ptr(),
                    -1,
                    &mut rect,
                    DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
            if let Some((place, space)) = bar {
                paint_bar(dc, &place, space);
            }
            // Only while the keyboard is being used, as Windows does elsewhere.
            let hidden = send(self.list, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS != 0;
            if state & LVIS_FOCUSED != 0 && in_use && !hidden {
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                DrawFocusRect(dc, &bounds);
            }
            RestoreDC(dc, saved);
        }
    }

    /// Draws a group's heading as Explorer does, with the arrow that collapses it on the left.
    /// The list would put that on the right, after a line.
    fn paint_group_heading(&self, draw: &NMLVCUSTOMDRAW) {
        let id = draw.nmcd.dwItemSpec;
        let Some(label) = self.groups.label(id) else {
            return;
        };
        let rect = self.groups.heading_rect(id);
        let dc = draw.nmcd.hdc;
        let arrow = if self.groups.is_collapsed(id) {
            w!("\u{E76C}")
        } else {
            w!("\u{E70D}")
        };
        let format = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        unsafe {
            let saved = SaveDC(dc);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, GetSysColor(COLOR_GRAYTEXT));
            let mut place = rect;
            place.right = place.left + self.px(GROUP_ARROW_SPACE);
            SelectObject(dc, self.fonts.get().group_arrow);
            DrawTextW(dc, arrow, -1, &mut place, format | DT_CENTER);
            place.left = place.right;
            place.right = rect.right - self.px(ITEM_PAD);
            SetTextColor(dc, group_color());
            SelectObject(dc, self.fonts.get().text);
            let format = format | DT_LEFT | DT_END_ELLIPSIS;
            DrawTextW(dc, wide(&label).as_ptr(), -1, &mut place, format);
            RestoreDC(dc, saved);
        }
    }

    /// The left button was pressed at a place in the list. If that is on a group's heading,
    /// notes what to do when it is let go (see `heading_click`), and the arrow collapses or
    /// opens the group.
    fn press_heading(&self, x: i32, y: i32) {
        self.heading_click.set(None);
        if let Some(items) = self.groups.under_column_heading(x, y) {
            self.heading_click.set(Some(HeadingClick::Done));
            unsafe { SetFocus(self.list) };
            let add = unsafe { GetKeyState(VK_CONTROL.into()) < 0 };
            self.select_run(items, add);
            return;
        }
        if !self.groups.shown() || self.view.get() == View::List {
            return;
        }
        let Some(id) = self.groups.heading_at(y) else {
            return;
        };
        let label = self.groups.heading_rect(id).left + self.px(GROUP_ARROW_SPACE);
        if x < label {
            self.heading_click.set(Some(HeadingClick::Done));
            unsafe { SetFocus(self.list) };
            self.groups.toggle(id);
        } else {
            self.heading_click.set(Some(HeadingClick::Label(label + 1)));
        }
    }

    /// Draws an item's picture in the middle of `place`, in the views that have them. Until
    /// it is ready, that is the icon of the item's type.
    fn paint_picture(&self, dc: HDC, index: i32, place: RECT) {
        let entries = self.entries.borrow();
        let Some(entry) = entries.get(index as usize) else {
            return;
        };
        let Some(size) = self.view.get().picture_pixels(self.scale.get()) else {
            return;
        };
        let left = (place.left + place.right - size) / 2;
        let top = (place.top + place.bottom - size) / 2;
        let square = RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };
        let folder = self.current.borrow();
        let faded = self.is_faded(entry);
        // Asking for a Linux distribution's would start it.
        if !fs_model::holds_only_roots(&folder)
            && self.pictures.draw(dc, &square, entry, &folder, faded)
        {
            return;
        }
        let icon = self.kinds.borrow()[entry.kind as usize].system_icon;
        draw_system_icon(dc, icon, &square, faded);
    }

    /// Draws the items whose pictures have just been made.
    fn show_pictures(&self) {
        for name in self.pictures.collect() {
            let index = self.entries.borrow().iter().position(|e| e.name == name);
            if let Some(index) = index {
                send(self.list, LVM_REDRAWITEMS, index, index as isize);
            }
        }
    }

    /// Ctrl and the mouse wheel over the list: goes through the views, as in Explorer.
    fn zoom(&self, turn: i32) {
        const STEP: i32 = WHEEL_DELTA as i32;
        // Some wheels and touchpads turn in smaller amounts.
        let turned = self.wheel.get() + turn;
        self.wheel.set(turned % STEP);
        if turned.abs() >= STEP && !self.items_in_use() {
            self.set_view(self.shown_view().zoomed(turned > 0));
        }
    }

    /// Puts the box for typing an item's new name over the name, in the tiles and content
    /// views, where the list doesn't know where that is.
    fn place_rename_box(&self, edit: HWND, index: i32) {
        if !matches!(self.view.get(), View::Tiles | View::Content) {
            return;
        }
        let Some(parts) = self.item_parts(index) else {
            return;
        };
        let mut place = parts.texts[0].1;
        place.left -= self.px(4.0);
        place.top -= self.px(2.0);
        place.bottom += self.px(3.0);
        self.rename_box.set(place);
        unsafe {
            // The box is made for the icon views, with centred names, even in the tiles view.
            let style = GetWindowLongPtrW(edit, GWL_STYLE) & !(ES_CENTER as isize);
            SetWindowLongPtrW(edit, GWL_STYLE, style);
            SetWindowSubclass(edit, Some(rename_box_proc), 1, 0);
            // Once for its width, and again for the number of lines that makes.
            for _ in 0..2 {
                SetWindowPos(edit, null_mut(), 0, 0, 0, 0, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }

    /// Fills in one cell of the virtual ListView.
    fn cell(&self, item: &mut LVITEMW) {
        let entries = self.entries.borrow();
        let Some(entry) = entries.get(item.iItem as usize) else {
            return;
        };
        let kinds = self.kinds.borrow();
        let kind = &kinds[entry.kind as usize];
        if item.mask & LVIF_IMAGE != 0 {
            item.iImage = if self.view.get().picture_size().is_some() {
                // Drawn by `paint_picture`.
                0
            } else {
                self.own_icon(entry, kind).unwrap_or(kind.icon)
            };
        }
        // In the details view this sets items in under their group's heading, by the width of
        // an icon. The other views do it by `Groups::set_indent`, or `item_parts`.
        if item.mask & LVIF_INDENT != 0 && self.view.get() == View::Details {
            item.iIndent = self.groups.shown() as i32;
        }
        // The list asks for the cut state (see LVM_SETCALLBACKMASK): fade the icons of cut
        // and hidden items.
        if item.mask & LVIF_STATE != 0 && item.stateMask & LVIS_CUT != 0 && self.is_faded(entry) {
            item.state |= LVIS_CUT;
        }
        if item.mask & LVIF_STATE != 0
            && item.stateMask & LVIS_DROPHILITED != 0
            && self.drop_highlight.get() == (self.list, item.iItem as isize)
        {
            item.state |= LVIS_DROPHILITED;
        }
        if item.mask & LVIF_TEXT != 0 {
            let (dst, cap) = (item.pszText, item.cchTextMax);
            unsafe {
                match self.columns().at(item.iSubItem) {
                    Some(Column::Name) => write_text(dst, cap, &self.label(entry)),
                    Some(Column::Modified) => write_filetime(dst, cap, entry.modified),
                    Some(Column::Type) => write_text(dst, cap, &kind.type_name),
                    Some(Column::Size) if !entry.is_dir => {
                        write_text(dst, cap, &fs_model::format_size(entry.size))
                    }
                    Some(Column::Created) => write_filetime(dst, cap, entry.created),
                    Some(Column::Accessed) => write_filetime(dst, cap, entry.accessed),
                    Some(Column::Extension) => match entry.extension_as_named() {
                        "" => write_text(dst, cap, ""),
                        extension => write_text(dst, cap, &format!(".{extension}")),
                    },
                    Some(Column::Attributes) => {
                        write_text(dst, cap, &fs_model::attribute_letters(entry.attributes))
                    }
                    Some(Column::Folder) => write_text(dst, cap, entry.folder()),
                    // For screen readers. What is seen is drawn by `paint_status`.
                    Some(Column::Status) => {
                        let status = self.statuses.get(entry, &self.current.borrow());
                        write_text(dst, cap, status.map_or("", CloudStatus::text))
                    }
                    Some(Column::Size) | None => write_text(dst, cap, ""),
                    // The rest are about drives. `paint_percent_full` draws one of them.
                    Some(column) => {
                        let drives = self.drives.borrow();
                        let drive = Drive::of(entry, &drives);
                        let text = drive.map_or(String::new(), |drive| drive.cell(column));
                        write_text(dst, cap, &text)
                    }
                }
            }
        }
    }

    /// Double-click (or a click, if the options say so) or Enter on an item: go into a folder, or open it in a window of its own if
    /// the options say so, or open a file with its usual app.
    fn activate(&self, index: i32) {
        let Some((name, is_dir)) = self
            .entries
            .borrow()
            .get(index as usize)
            .map(|e| (e.name.clone(), e.is_dir))
        else {
            return;
        };
        if self.is_in_archive(index) {
            self.open_in_archive(Path::new(&name), is_dir);
            return;
        }
        if is_dir && self.options.get().own_window {
            self.open_in_new_window(Target::Item(index));
        } else if is_dir {
            let path = self.current.borrow().join(&name);
            self.go_to(&path);
        } else if fs_model::device_path(&name).is_some() {
            match self.web_page(&name) {
                Some(page) => self.open_place(wide(&page).as_ptr()),
                None => self.run_on_device(Target::Item(index), None, ""),
            }
        } else {
            let path = self.current.borrow().join(&name);
            self.open_file(&path);
        }
    }

    /// Opens a file with its usual app, or runs it if it is a program.
    fn open_file(&self, path: &Path) {
        self.shell_execute(path, w!("open"));
    }

    /// "Run as administrator": Windows asks for permission first. For a shortcut, it runs the
    /// program that it leads to.
    fn run_as_admin(&self, target: Target) {
        if let Some(path) = self.target_path(target) {
            self.shell_execute(&path, w!("runas"));
        }
    }

    /// Has Windows do one of the things that a file's type has, by its name in the registry.
    fn shell_execute(&self, path: &Path, verb: PCWSTR) {
        let path = wide_path(path);
        unsafe {
            ShellExecuteW(
                self.main,
                verb,
                path.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
    }

    /// Opens an item inside a ZIP file or the like. A file is unpacked for its app first, and
    /// Explorer shows a folder.
    fn open_in_archive(&self, path: &Path, is_dir: bool) {
        if is_dir {
            let explorer = wide(&expand_environment("%SystemRoot%\\explorer.exe"));
            let arg = wide(&fs_model::command_line_arg(&path.to_string_lossy()));
            unsafe {
                ShellExecuteW(
                    self.main,
                    w!("open"),
                    explorer.as_ptr(),
                    arg.as_ptr(),
                    null(),
                    SW_SHOWNORMAL,
                )
            };
            return;
        }
        match archive::unpack(self.main, path) {
            Ok(Some(file)) => self.open_file(&file),
            // Cancelled, or Windows has said what was wrong.
            Ok(None) => {}
            Err(_) => {
                let text = w!("This file couldn't be unpacked to open it.");
                let title = w!("RS File Explorer");
                unsafe { MessageBoxW(self.main, text, title, MB_OK | MB_ICONERROR) };
            }
        }
    }

    /// What `id_list_of` finds something by the soonest: for a device in Network its item ID list, and
    /// otherwise its path.
    fn with_id_list(&self, path: &Path) -> PathBuf {
        let neighbours = self.neighbours.borrow();
        let is_it = |found: &&Neighbour| {
            fs_model::device_path(&found.path).is_some_and(|device| Path::new(device) == path)
        };
        match neighbours.iter().find(is_it) {
            Some(found) => PathBuf::from(format!("{}{}", fs_model::ID_LIST, found.id_list)),
            None => path.to_owned(),
        }
    }

    /// The address of the web page of a device in Network, by the name of its entry.
    fn web_page(&self, name: &str) -> Option<String> {
        let neighbours = self.neighbours.borrow();
        let device = neighbours.iter().find(|found| found.path == name)?;
        device.web_page().map(str::to_owned)
    }

    /// Has Windows do one of the things that a device in Network has, or the usual one if `verb` is
    /// empty. A process of its own does it, as Windows can take many seconds to ask the device what
    /// there is. `prepared` is that process if it has been started.
    fn run_on_device(&self, target: Target, prepared: Option<Prepared>, verb: &str) {
        let prepared = prepared.or_else(|| self.prepare_more_options(target, false, false));
        if let Some(prepared) = prepared {
            prepared.run(verb);
            self.set_waiting(true);
        }
    }

    /// Shows that something is about to open, with the mouse, until another program's window is in
    /// front or it has taken too long. Windows can ask a device for ten seconds before it shows its
    /// properties.
    fn set_waiting(&self, waiting: bool) {
        if waiting == self.waiting.replace(waiting) {
            return;
        }
        unsafe {
            if waiting {
                SetTimer(self.main, TIMER_WAITING, LONGEST_WAITING, None);
            } else {
                KillTimer(self.main, TIMER_WAITING);
            }
            if waiting {
                SetCursor(LoadCursorW(null_mut(), IDC_APPSTARTING));
            }
            // Has Windows ask what the mouse is to look like, as it does when it moves.
            let mut mouse = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut mouse) != 0 {
                SetCursorPos(mouse.x, mouse.y);
            }
        }
    }

    /// Does one of the things that an item has, or the usual one if `verb` is null, if only the
    /// shell knows the item: one inside a ZIP file or the like.
    fn run_shell_item(&self, path: &Path, verb: PCWSTR) {
        unsafe {
            let pidl = id_list_of(path);
            if pidl.is_null() {
                return;
            }
            let mut run: SHELLEXECUTEINFOW = std::mem::zeroed();
            run.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            run.fMask = SEE_MASK_INVOKEIDLIST;
            run.hwnd = self.main;
            run.lpVerb = verb;
            run.lpIDList = pidl.cast();
            run.nShow = SW_SHOWNORMAL;
            ShellExecuteExW(&mut run);
            ILFree(pidl);
        }
    }

    /// Whether an item of the list is inside a ZIP file or the like.
    fn is_in_archive(&self, index: i32) -> bool {
        let entries = self.entries.borrow();
        entries.get(index as usize).is_some_and(|e| e.in_archive)
    }

    /// Whether any of the selected items is inside a ZIP file or the like.
    fn archived_selected(&self) -> bool {
        // Usually there are none, and then a long selection needn't be gone through.
        let any = matches!(&*self.search.borrow(), Some(search) if search.in_archives);
        let next = |index| {
            let selected = LVNI_SELECTED as isize;
            send(self.list, LVM_GETNEXTITEM, index as usize, selected)
        };
        any && std::iter::successors(Some(next(-1)), |&index| Some(next(index)))
            .take_while(|&index| index >= 0)
            .any(|index| self.is_in_archive(index as i32))
    }

    // ---- Right-click menu and Properties ----

    /// The path of a target. "This PC" has none, and Linux and Network none that files can be in.
    fn target_path(&self, target: Target) -> Option<PathBuf> {
        let path = match target {
            Target::Tree(item) => self.item_path(item),
            Target::Item(index) => {
                let name = self.entries.borrow().get(index as usize)?.name.clone();
                match fs_model::device_path(&name) {
                    Some(device) => PathBuf::from(device),
                    None => self.current.borrow().join(name),
                }
            }
            Target::Quick(index) => self.quick_links.borrow().get(index)?.path.clone(),
            Target::Cloud(index) => self.clouds.borrow().get(index)?.path.clone(),
            Target::CurrentFolder => self.current.borrow().clone(),
            Target::Home => return None,
        };
        // "This PC", Linux, Network and Home have none.
        let is_place = !path.as_os_str().is_empty()
            && !fs_model::is_linux_root(&path)
            && !fs_model::is_network_root(&path)
            && !fs_model::is_home(&path);
        is_place.then_some(path)
    }

    /// The item the keyboard is on in the focused pane, for the menu key and Alt+Enter.
    fn focused_target(&self) -> Option<Target> {
        let focus = unsafe { GetFocus() };
        if focus == self.tree {
            self.target_of(self.caret())
        } else if focus == self.list {
            Some(self.list_target())
        } else if focus == self.tiles {
            self.selected_tile()
        } else {
            None
        }
    }

    /// Selects the item of the list at a point on the screen, if it isn't yet. The list has done
    /// that itself for a right-click, but not for one with Shift held.
    fn select_right_clicked(&self, point: POINT) {
        let mut hit: LVHITTESTINFO = unsafe { std::mem::zeroed() };
        hit.pt = point;
        unsafe { ScreenToClient(self.list, &mut hit.pt) };
        let index = send(self.list, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
        if index < 0 || hit.flags & LVHT_ONITEM == 0 {
            return;
        }
        let index = index as usize;
        let selected = LVIS_SELECTED as isize;
        if send(self.list, LVM_GETITEMSTATE, index, selected) & selected == 0 {
            self.select_only(index);
        }
    }

    /// The list's focused item if it is selected, else the folder itself. A right-click
    /// selects the item under the mouse, and one on empty space clears the selection.
    fn list_target(&self) -> Target {
        let index = send(
            self.list,
            LVM_GETNEXTITEM,
            usize::MAX,
            (LVNI_FOCUSED | LVNI_SELECTED) as isize,
        );
        if index >= 0 {
            Target::Item(index as i32)
        } else {
            Target::CurrentFolder
        }
    }

    /// The root (`C:\`) of the one drive that a target is, if it is one.
    fn drive_root(&self, target: Target) -> Option<String> {
        if matches!(target, Target::Item(_)) {
            return self.drive_of(target);
        }
        let path = self.target_path(target)?.to_string_lossy().into_owned();
        fs_model::is_drive_root(&path).then_some(path)
    }

    /// What Explorer has in place of Open for something in the tree with a branch, which a click
    /// opens anyway.
    fn branch_command(&self, target: Target) -> Option<&'static str> {
        let item = self.branch_of(target)?;
        let has_branch =
            tree_next(self.tree, TVGN_CHILD, item) != 0 || tree_has_children(self.tree, item);
        has_branch.then(|| match tree_is_open(self.tree, item) {
            true => "Collapse",
            false => "Expand",
        })
    }

    /// The item in the tree that a target is, if it can have a branch.
    fn branch_of(&self, target: Target) -> Option<HTREEITEM> {
        match target {
            Target::Tree(item) => Some(item),
            Target::Cloud(index) => Some(self.root(CLOUD_LINK - index as isize)),
            _ => None,
        }
    }

    /// The folder or drive that something in the navigation pane is. As in Explorer, its menu there
    /// also has New, and the rest of what is on that of its empty space.
    fn pane_folder(&self, target: Target, control: HWND) -> Option<PathBuf> {
        if control != self.tree || self.is_linux(target) {
            return None;
        }
        let path = self.target_path(target)?;
        // A server may be out of reach, which takes long to find out, and a Linux distribution may
        // have to be started first.
        let is_near = match fs_model::linux_path(&path) {
            Some((_, names)) => !names.is_empty(),
            None => !path.to_string_lossy().starts_with(r"\\"),
        };
        is_near.then_some(path)
    }

    /// The folder or drive a target is, if it is one (not a file).
    fn folder_of(&self, target: Target) -> Option<PathBuf> {
        match target {
            Target::Item(index) => {
                let entries = self.entries.borrow();
                let entry = entries.get(index as usize).filter(|e| e.is_real_folder())?;
                Some(self.current.borrow().join(&entry.name))
            }
            Target::Quick(index) => {
                let links = self.quick_links.borrow();
                Some(links.get(index)?.path.clone())
            }
            _ => self.target_path(target),
        }
    }

    /// Whether a target is "This PC" itself, which has no path.
    fn is_this_pc(&self, target: Target) -> bool {
        match target {
            Target::Tree(item) => item != 0 && item == self.this_pc(),
            Target::CurrentFolder => self.showing_this_pc(),
            _ => false,
        }
    }

    /// Whether a target is Linux itself, which holds the distributions.
    fn is_linux(&self, target: Target) -> bool {
        match target {
            Target::Tree(item) => item != 0 && item == self.linux(),
            Target::CurrentFolder => fs_model::is_linux_root(&self.current.borrow()),
            _ => false,
        }
    }

    /// Whether a target is Network itself.
    fn is_network(&self, target: Target) -> bool {
        match target {
            Target::Tree(item) => item != 0 && item == self.network(),
            Target::CurrentFolder => fs_model::is_network_root(&self.current.borrow()),
            _ => false,
        }
    }

    /// Whether a target is a computer in Network.
    fn is_server(&self, target: Target) -> bool {
        let path = self.target_path(target);
        path.is_some_and(|path| fs_model::is_server(&path))
    }

    /// The path of the one folder shared by another computer that a target is, if it is one.
    fn share_of(&self, target: Target) -> Option<String> {
        if let Target::Item(_) = target
            && send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) > 1
        {
            return None;
        }
        let path = self.folder_of(target)?;
        let is_share = fs_model::is_share(&path);
        is_share.then(|| path.to_string_lossy().into_owned())
    }

    /// Whether a target is the selected items and there is a device in Network or a shared printer
    /// among them, not only computers and folders.
    fn only_shell_knows(&self, target: Target) -> bool {
        matches!(target, Target::Item(_))
            && self.showing_network()
            && !self
                .selected_list_items()
                .iter()
                .all(|&(_, is_folder)| is_folder)
    }

    /// Whether an item has no menu but Windows' own, without Show more options, as in Explorer: what
    /// is on the page of Network, computers too, and shared printers. In the navigation pane computers
    /// have the app's.
    fn has_only_shell_menu(&self, target: Target) -> bool {
        self.only_shell_knows(target)
            || matches!(target, Target::Item(_)) && self.page_kind.get() == Page::Network
    }

    /// Whether the selected items are all folders that the computer being shown shares.
    fn shares_selected(&self) -> bool {
        if self.page_kind.get() != Page::Server {
            return false;
        }
        let items = self.selected_list_items();
        !items.is_empty() && items.iter().all(|&(_, is_folder)| is_folder)
    }

    /// "Open in new window": starts another copy of the app showing the folder or drive, "This
    /// PC", Linux or Home.
    fn open_in_new_window(&self, target: Target) {
        // It would open somewhere else, without saying why.
        if let Some(path) = self.place_of(target).filter(|path| self.can_open(path)) {
            self.start_window(&path, None);
        }
    }

    /// The path of the folder or other place that a target is, if a window can be opened there.
    fn place_of(&self, target: Target) -> Option<PathBuf> {
        match self.folder_of(target) {
            Some(folder) => Some(folder),
            None if self.is_this_pc(target) => Some(PathBuf::new()),
            None if self.is_linux(target) => Some(linux::root().into()),
            None if self.is_network(target) => Some(fs_model::NETWORK.into()),
            None if matches!(target, Target::Home) => Some(fs_model::HOME.into()),
            None => None,
        }
    }

    /// Opens a window at a place. `at` is where on the screen its tab goes. Returns whether it
    /// started.
    fn start_window(&self, path: &Path, at: Option<POINT>) -> bool {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let exe = wide_path(&exe);
        let mut args = match path.to_string_lossy() {
            path if path.is_empty() => fs_model::THIS_PC.to_owned(),
            path => fs_model::command_line_arg(&path),
        };
        if let Some(at) = at {
            args.push(' ');
            args.push_str(&tabs::place_arg((at.x, at.y)));
        }
        let args = wide(&args);
        let (verb, show) = (w!("open"), SW_SHOWNORMAL);
        let window = self.main;
        // It gets the size of this one, and opens beside it.
        save_place(window);
        // More than 32 is what Windows says when it went well.
        let started =
            unsafe { ShellExecuteW(window, verb, exe.as_ptr(), args.as_ptr(), null(), show) };
        started as usize > 32
    }

    /// The icon of what "Open in Terminal" starts, as on Explorer's menu. It is only looked up
    /// again after a change of size or program.
    fn terminal_icon(&self) -> Option<Vec<u32>> {
        let (program, is_terminal) = terminal_program();
        let wanted = (self.icon_size(), program);
        if *self.terminal_icon_for.borrow() == wanted {
            return self.terminal_icon.borrow().clone();
        }
        // An app execution alias has no icon of its own.
        let names = if is_terminal {
            TERMINAL_APPS.map(str::to_owned).to_vec()
        } else {
            vec![wanted.1.clone()]
        };
        let pixels = open_with::opener_icon(&names, wanted.0).and_then(|icon| {
            let pixels = self.menu_pixels(icon);
            unsafe { DeleteObject(icon) };
            pixels
        });
        *self.terminal_icon_for.borrow_mut() = wanted;
        *self.terminal_icon.borrow_mut() = pixels.clone();
        pixels
    }

    /// "Open in Terminal": starts Windows Terminal in the folder or drive or, on a computer
    /// without it, Windows PowerShell.
    ///
    /// The folder is given as the directory to start in, not as an argument, because Terminal
    /// takes a `;` in its arguments as the end of a command. The programs need full paths, as
    /// Windows would otherwise look for them in that folder first.
    fn open_in_terminal(&self, target: Target) {
        let Some(folder) = self.folder_of(target) else {
            return;
        };
        let (program, is_terminal) = terminal_program();
        let arg = if is_terminal { w!("-d .") } else { null() };
        let program = wide(&program);
        let folder = wide_path(&folder);
        unsafe {
            ShellExecuteW(
                self.main,
                w!("open"),
                program.as_ptr(),
                arg,
                folder.as_ptr(),
                SW_SHOWNORMAL,
            )
        };
    }

    /// Files and folders can be deleted; "This PC", drives, Linux and its distributions, what is
    /// inside a ZIP file, and the folder being shown (from empty space in the list) can't.
    fn can_delete(&self, target: Target) -> bool {
        match target {
            Target::Tree(item) => {
                // Neither a root nor right under one, except under a cloud.
                let parent = tree_next(self.tree, TVGN_PARENT, item);
                // What a computer shares isn't its to delete either.
                let is_shared = || {
                    let names = fs_model::network_path(&self.item_path(item));
                    names.is_some_and(|names| names.len() <= 2)
                };
                parent != 0
                    && !is_shared()
                    && (!self.is_under_line(item) || tree_next(self.tree, TVGN_PARENT, parent) != 0)
            }
            // Not while the files on the Home page are closed, and can't be seen.
            Target::Item(index) => {
                !self.showing_roots()
                    && !(self.at_home() && self.files_closed())
                    && !self.is_in_archive(index)
                    && !self.archived_selected()
            }
            Target::Quick(_) | Target::Cloud(_) | Target::CurrentFolder | Target::Home => false,
        }
    }

    /// Whether a target can be copied: also OneDrive, the Quick access links and what other
    /// computers share.
    fn can_copy(&self, target: Target) -> bool {
        self.can_rename(target)
            || match target {
                Target::Quick(_) | Target::Cloud(_) => !self.is_server(target),
                Target::Tree(_) => self.share_of(target).is_some(),
                Target::Item(_) => self.shares_selected(),
                _ => false,
            }
    }

    /// Whether a target can be renamed: what can be deleted, and drives.
    fn can_rename(&self, target: Target) -> bool {
        self.can_delete(target)
            || match target {
                Target::Tree(_) => self.drive_root(target).is_some(),
                Target::Item(_) => self.showing_this_pc() && !self.searching(),
                _ => false,
            }
    }

    /// Whether Windows can share a target: only files, as in Explorer.
    fn can_share(&self, target: Target) -> bool {
        if !matches!(target, Target::Item(_))
            || self.archived_selected()
            || self.only_shell_knows(target)
        {
            return false;
        }
        let items = self.selected_list_items();
        let folders: Vec<bool> = items.iter().map(|&(_, is_folder)| is_folder).collect();
        fs_model::can_share(&folders)
    }

    /// Paths of every selected item in the list.
    fn selected_list_paths(&self) -> Vec<PathBuf> {
        let items = self.selected_list_items();
        items.into_iter().map(|(path, _)| path).collect()
    }

    /// The path of every selected item in the list, and whether it is a folder.
    fn selected_list_items(&self) -> Vec<(PathBuf, bool)> {
        let entries = self.entries.borrow();
        let current = self.current.borrow();
        let mut items = Vec::new();
        let mut index = -1isize;
        loop {
            index = send(
                self.list,
                LVM_GETNEXTITEM,
                index as usize,
                LVNI_SELECTED as isize,
            );
            if index < 0 {
                break;
            }
            if let Some(entry) = entries.get(index as usize) {
                let path = match fs_model::device_path(&entry.name) {
                    Some(device) => PathBuf::from(device),
                    None => current.join(&entry.name),
                };
                items.push((path, entry.is_dir));
            }
        }
        items
    }

    /// Moves files or folders to the Recycle Bin, using the shell so the user gets Windows'
    /// own confirmation, progress and error dialogs, and can undo it from the Recycle Bin.
    /// If something is too big for the Recycle Bin, Windows warns before deleting it for good.
    fn delete(&self, target: Target) {
        let paths = match target {
            Target::Tree(item) => vec![self.item_path(item)],
            // A right-click selects the clicked item, so act on the whole selection.
            Target::Item(_) => fs_model::without_nested(self.selected_list_paths()),
            Target::Quick(_) | Target::Cloud(_) | Target::CurrentFolder | Target::Home => return,
        };
        if paths.is_empty() {
            return;
        }
        if let Some(action) = self.recycle(&paths) {
            self.history.borrow_mut().did(action);
        }

        // Show what's left.
        if self.gathered() {
            self.paths_changed(&paths);
        } else if let Target::Tree(item) = target
            && !paths[0].exists()
        {
            // The folder went from the tree: move up to its parent and re-read that.
            let parent = tree_next(self.tree, TVGN_PARENT, item);
            let shown_is_gone = self.current.borrow().starts_with(&paths[0]);
            if !self.is_under_line(item) {
                if shown_is_gone {
                    self.go_in_panel(&self.item_path(parent));
                }
            } else if self.selected_tree_item() == item || shown_is_gone {
                self.select_tree_item(parent);
            }
            for item in self.find_items(&paths[0]) {
                send(self.tree, TVM_DELETEITEM, 0, item);
            }
            self.refresh();
        } else {
            // Re-reads the list and the selected folder's branch in the tree.
            self.refresh();
        }
    }

    /// Sends items to the Recycle Bin. Returns what actually went, so Undo can bring it back.
    fn recycle(&self, paths: &[PathBuf]) -> Option<UndoAction> {
        let since = filetime_now().saturating_sub(2 * 10_000_000);
        self.shell_op(FO_DELETE, paths, None, FOF_ALLOWUNDO | FOF_WANTNUKEWARNING);
        let gone: Vec<PathBuf> = paths.iter().filter(|p| !p.exists()).cloned().collect();
        (!gone.is_empty()).then_some(UndoAction::Delete { paths: gone, since })
    }

    /// Runs a shell file operation (delete, copy or move) on a list of paths, with Windows'
    /// own confirmation, progress and error dialogs. `to` gives one destination per path
    /// (with FOF_MULTIDESTFILES).
    fn shell_op(&self, func: u32, from: &[PathBuf], to: Option<&[PathBuf]>, flags: u32) {
        // The shell wants paths one after another, each null-terminated, with an extra null
        // at the end.
        let list = |paths: &[PathBuf]| {
            let mut out: Vec<u16> = paths.iter().flat_map(|p| wide_path(p)).collect();
            out.push(0);
            out
        };
        let from = list(from);
        let to = to.map(list);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: self.main,
            wFunc: func,
            pFrom: from.as_ptr(),
            pTo: to.as_ref().map_or(null(), |t| t.as_ptr()),
            fFlags: flags as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: null_mut(),
            lpszProgressTitle: null(),
        };
        unsafe { SHFileOperationW(&mut op) };
    }

    /// Ctrl+Z: undoes the most recent delete, copy, move, rename or new item.
    fn undo(&self) {
        let Some(action) = self.history.borrow_mut().take_done() else {
            return;
        };
        // What was really undone, which Redo can do again.
        let undone = match action {
            UndoAction::Delete { paths, since } => {
                let paths = self.restore_deleted(&paths, since);
                (!paths.is_empty()).then_some(UndoAction::Delete { paths, since })
            }
            UndoAction::Rename { from, to } => self
                .rename_back(&to, &from)
                .then_some(UndoAction::Rename { from, to }),
            UndoAction::Copy { mut copies } => {
                // Remove the copies, to the Recycle Bin, as Explorer's Undo Copy does.
                copies.retain(|(_, copy)| copy.exists());
                if !copies.is_empty() {
                    let created: Vec<PathBuf> =
                        copies.iter().map(|(_, copy)| copy.clone()).collect();
                    self.recycle(&created);
                }
                self.paths_changed(copies.iter().map(|(_, copy)| copy));
                copies.retain(|(_, copy)| !copy.exists());
                (!copies.is_empty()).then_some(UndoAction::Copy { copies })
            }
            UndoAction::Move { mut moves } => {
                // Move everything that's still where it went back to where it was.
                moves.retain(|(was, now)| now.exists() && !was.exists());
                if !moves.is_empty() {
                    let (back_to, back_from): (Vec<_>, Vec<_>) = moves.iter().cloned().unzip();
                    self.shell_op(
                        FO_MOVE,
                        &back_from,
                        Some(&back_to),
                        FOF_MULTIDESTFILES | FOF_ALLOWUNDO,
                    );
                }
                self.paths_changed(moves.iter().flat_map(|(was, now)| [was, now]));
                moves.retain(|(was, now)| was.exists() && !now.exists());
                (!moves.is_empty()).then_some(UndoAction::Move { moves })
            }
            UndoAction::Create { path, .. } => match self.recycle_again(vec![path.clone()]) {
                Some(UndoAction::Delete { since, .. }) => Some(UndoAction::Create {
                    path,
                    deleted: since,
                }),
                _ => None,
            },
            UndoAction::Shortcuts { paths, .. } => match self.recycle_again(paths) {
                Some(UndoAction::Delete { paths, since }) => Some(UndoAction::Shortcuts {
                    paths,
                    deleted: since,
                }),
                _ => None,
            },
        };
        if let Some(action) = undone {
            self.history.borrow_mut().undid(action);
        }
    }

    /// Ctrl+Y: does again what was last undone. As with Undo, nothing is overwritten: what
    /// can't be done any more, because the items or their places have changed, is left out.
    fn redo(&self) {
        let Some(action) = self.history.borrow_mut().take_undone() else {
            return;
        };
        let can_repeat = |(from, to): &(PathBuf, PathBuf)| from.exists() && !to.exists();
        let done = match action {
            UndoAction::Delete { paths, .. } => self.recycle_again(paths),
            UndoAction::Create { path, deleted } => {
                let restored = self.restore_deleted(std::slice::from_ref(&path), deleted);
                (!restored.is_empty()).then_some(UndoAction::Create { path, deleted })
            }
            UndoAction::Shortcuts { paths, deleted } => {
                let paths = self.restore_deleted(&paths, deleted);
                (!paths.is_empty()).then_some(UndoAction::Shortcuts { paths, deleted })
            }
            UndoAction::Rename { from, to } => self
                .rename_back(&from, &to)
                .then_some(UndoAction::Rename { from, to }),
            UndoAction::Copy { mut copies } => {
                copies.retain(can_repeat);
                self.carry_out_again(copies, false)
            }
            UndoAction::Move { mut moves } => {
                moves.retain(can_repeat);
                self.carry_out_again(moves, true)
            }
        };
        if let Some(action) = done {
            self.history.borrow_mut().redid(action);
        }
    }

    /// Copies or moves items to the free places where they were before Undo, for Redo.
    fn carry_out_again(&self, items: Vec<(PathBuf, PathBuf)>, cut: bool) -> Option<UndoAction> {
        let transfer = |(from, to): (PathBuf, PathBuf)| {
            let is_dir = from.is_dir();
            Transfer::new(from, to, is_dir)
        };
        let mut items: Vec<Transfer> = items.into_iter().map(transfer).collect();
        self.carry_out(&mut items, cut).0
    }

    /// Sends items that are still there to the Recycle Bin for Undo or Redo, wherever they are,
    /// and updates the panes.
    fn recycle_again(&self, mut paths: Vec<PathBuf>) -> Option<UndoAction> {
        paths.retain(|p| p.exists());
        if paths.is_empty() {
            return None;
        }
        let action = self.recycle(&paths);
        let current = self.current.borrow().clone();
        let gone = |p: &PathBuf| !p.exists() && current.starts_with(p);
        if paths.iter().any(gone) {
            self.leave_missing_folder(&current);
        }
        let folders = paths
            .iter()
            .filter_map(|p| p.parent())
            .map(Path::to_path_buf);
        self.folders_changed(folders.collect(), &[]);
        action
    }

    /// Renames an item for Undo or Redo, unless it is gone or the name has been taken. Returns
    /// whether it was renamed.
    fn rename_back(&self, from: &PathBuf, to: &PathBuf) -> bool {
        if !from.exists() || to.exists() {
            return false;
        }
        self.shell_op(
            FO_RENAME,
            std::slice::from_ref(from),
            Some(std::slice::from_ref(to)),
            FOF_ALLOWUNDO,
        );
        let renamed = to.exists();
        if renamed {
            self.after_rename(from, to);
        }
        renamed
    }

    // ---- Rename ----

    /// Starts editing a name in place (F2, or Rename in the right-click menu).
    fn start_rename(&self, target: Target) {
        if !self.can_rename(target) {
            return;
        }
        match target {
            Target::Tree(item) => unsafe {
                SetFocus(self.tree);
                SendMessageW(self.tree, TVM_EDITLABELW, 0, item);
            },
            Target::Item(index) => unsafe {
                SetFocus(self.list);
                self.show_on_page(self.list, index as usize);
                SendMessageW(self.list, LVM_EDITLABELW, index as usize, 0);
            },
            Target::Quick(_) | Target::Cloud(_) | Target::CurrentFolder | Target::Home => {}
        }
    }

    /// Renames `path` to the name the user typed, after checking it. Returns quietly if the
    /// name didn't change or the user backed out.
    fn rename(&self, path: &Path, typed: &str, is_dir: bool) {
        let root = path.to_string_lossy();
        if fs_model::is_drive_root(&root) {
            // Windows says so itself if it is too long or the like. An empty one takes the name off.
            let typed = typed.trim();
            let was = classic_menu::drive_name(&root);
            if typed != was && classic_menu::rename_drive(self.main, &root, typed) {
                // Windows may give the old name for a moment, so its own is only read a bit later.
                let item = self.find_tree_item(path);
                let shown = tree_item(self.tree, item).0;
                if let Some(name) = fs_model::renamed_drive(&shown, &was, typed) {
                    tree_set_text(self.tree, item, &name);
                }
                unsafe {
                    InvalidateRect(self.list, null(), 1);
                    SetTimer(self.main, TIMER_DRIVES_CHANGED, DRIVE_RENAMED_DELAY, None);
                }
            }
            return;
        }
        let old_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let new_name = match fs_model::validate_name(typed) {
            Ok(name) => name,
            Err(message) => {
                let text = wide(&message);
                unsafe {
                    MessageBoxW(self.main, text.as_ptr(), w!("Rename"), MB_OK | MB_ICONERROR)
                };
                return;
            }
        };
        if new_name == old_name {
            return;
        }
        if !is_dir && fs_model::extension_changed(&old_name, &new_name) {
            let answer = unsafe {
                MessageBoxW(
                    self.main,
                    w!(
                        "If you change a file name extension, the file might become unusable.\n\nAre you sure you want to change it?"
                    ),
                    w!("Rename"),
                    MB_YESNO | MB_ICONWARNING,
                )
            };
            if answer != IDYES {
                return;
            }
        }
        let new_path = path.with_file_name(&new_name);
        // The shell shows its own message if the name is taken or the item is in use.
        self.shell_op(
            FO_RENAME,
            &[path.to_path_buf()],
            Some(std::slice::from_ref(&new_path)),
            FOF_ALLOWUNDO,
        );
        if new_path.exists() && (!path.exists() || old_name.eq_ignore_ascii_case(&new_name)) {
            self.history.borrow_mut().did(UndoAction::Rename {
                from: path.to_path_buf(),
                to: new_path.clone(),
            });
            self.after_rename(path, &new_path);
        }
    }

    /// Finds a folder's item in the tree, without opening any branches.
    fn find_tree_item(&self, path: &Path) -> HTREEITEM {
        self.find_under(self.tree_start(path))
    }

    /// Finds the item that names lead to from another, without opening any branches, or 0.
    fn find_under(&self, (item, names): (HTREEITEM, Vec<String>)) -> HTREEITEM {
        names.iter().fold(item, |item, name| match item {
            0 => 0,
            _ => self.find_child(item, name),
        })
    }

    /// Every item a folder has, without opening any branches. One in a cloud can have two: in the
    /// tree, under its drive, and in the cloud's branch, under Home.
    fn find_items(&self, path: &Path) -> Vec<HTREEITEM> {
        let mut items = vec![self.find_tree_item(path)];
        if let Some((_, item, names)) = self.panel_start(path) {
            items.push(self.find_under((item, names)));
        }
        items.retain(|&item| item != 0);
        items
    }

    /// Brings both panes up to date after `from` was renamed to `to`.
    fn after_rename(&self, from: &Path, to: &Path) {
        // Rename the folder in the tree, if it's there, and keep its siblings in order.
        for item in self.find_items(from) {
            let name = to.file_name().unwrap_or_default().to_string_lossy();
            tree_set_text(self.tree, item, &name);
            // Not the clouds, or what else is beside them.
            let parent = tree_next(self.tree, TVGN_PARENT, item);
            if parent != 0 {
                send(self.tree, TVM_SORTCHILDREN, 0, parent);
            }
            self.branches_changed();
        }
        self.tabs_moved(from, to);
        self.tabs_changed(&[to.parent().unwrap_or(to).to_path_buf()]);
        // Paths that ran through the renamed folder now run through its new name.
        for list in [&self.back, &self.forward] {
            for place in list.borrow_mut().iter_mut() {
                if let Some(path) = fs_model::moved_path(&place.path, from, to) {
                    place.path = path;
                }
            }
        }
        let mut was_favourite = false;
        for entry in self.favourites.borrow_mut().iter_mut() {
            if recycle::same_path(Path::new(&entry.name), from) {
                entry.name = to.to_string_lossy().into_owned();
                was_favourite = true;
            }
        }
        if was_favourite {
            // Windows has favourites by their names, and would lose this one.
            let pins = Pins::Favourites;
            let done = quick::unpin(self.main, pins, from) & quick::pin(self.main, pins, to);
            self.read_quick_links();
            if !done {
                self.say_pin_failed(pins);
            }
        }
        let current = self.current.borrow().clone();
        let moved = fs_model::moved_path(&current, from, to);
        // Search results go by their paths, and other items by their names.
        let name = if self.at_home() {
            // Windows would go on listing it by its old name.
            let path = wide_path(to);
            unsafe { SHAddToRecentDocs(SHARD_PATHW as u32, path.as_ptr().cast()) };
            for entry in self.recent.borrow_mut().iter_mut() {
                if let Some(path) = fs_model::moved_path(Path::new(&entry.name), from, to) {
                    entry.name = path.to_string_lossy().into_owned();
                }
            }
            self.show_folder(current);
            to.to_str()
        } else if self.searching() && moved.is_none() {
            self.rename_results(from, to);
            to.to_str()
        } else {
            self.show_folder(moved.unwrap_or(current));
            to.file_name().and_then(|n| n.to_str())
        };
        notify_changed(to.parent().unwrap_or(to));

        // Select the renamed item in the list, if it's in the folder being shown.
        if let Some(name) = name {
            self.select_entry(name);
        }
    }

    fn select_only(&self, index: usize) {
        let state = LVIS_SELECTED | LVIS_FOCUSED;
        for (index, state) in [(usize::MAX, 0), (index, state)] {
            let mut item: LVITEMW = unsafe { std::mem::zeroed() };
            item.state = state;
            item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            let item = &item as *const _ as isize;
            send(self.list, LVM_SETITEMSTATE, index, item);
        }
    }

    /// Selects only the item with this name, if the list shows it, and scrolls to it. Returns
    /// its index.
    fn select_entry(&self, name: &str) -> Option<usize> {
        let index = self.entries.borrow().iter().position(|e| e.name == name)?;
        self.select_only(index);
        if self.groups.is_hidden(index) {
            self.groups.toggle_for(index);
        }
        self.groups.ensure_visible(index);
        self.show_on_page(self.list, index);
        Some(index)
    }

    // ---- Copy, cut and paste ----

    /// Paths to copy or cut: the selected list items, or a folder in the tree.
    fn paths_for_clipboard(&self, target: Target) -> Vec<PathBuf> {
        match target {
            _ if !self.can_copy(target) => Vec::new(),
            Target::Item(_) => self.selected_list_paths(),
            _ => self.target_path(target).into_iter().collect(),
        }
    }

    fn copy(&self, target: Target, cut: bool) {
        if cut && !self.can_delete(target) {
            return;
        }
        let paths = self.paths_for_clipboard(target);
        if !paths.is_empty() && unsafe { clipboard_put_files(self.main, &paths, cut) } {
            self.set_cut(if cut { paths } else { Vec::new() });
        }
    }

    /// Escape after a cut: un-fade the items and take them off the clipboard.
    fn cancel_cut(&self) {
        self.set_cut(Vec::new());
        if unsafe { GetClipboardOwner() } == self.main {
            unsafe { clipboard_clear(self.main) };
        }
    }

    /// Whether an item in the list shows faded, as hidden and cut ones do.
    fn is_faded(&self, entry: &Entry) -> bool {
        let cut = || self.is_cut(&self.current.borrow().join(&entry.name));
        entry.hidden || (!self.cut.borrow().is_empty() && cut())
    }

    fn is_cut(&self, path: &Path) -> bool {
        self.cut
            .borrow()
            .iter()
            .any(|c| recycle::same_path(c, path))
    }

    /// Changes which items show as cut (faded), in both panes.
    fn set_cut(&self, paths: Vec<PathBuf>) {
        let old = std::mem::replace(&mut *self.cut.borrow_mut(), paths);
        for path in &old {
            for item in self.find_items(path) {
                // A cloud's own lParam says something else.
                let hidden = tree_item(self.tree, item).1 > 0;
                tree_set_faded(self.tree, item, hidden);
            }
        }
        let new = self.cut.borrow().clone();
        for path in &new {
            for item in self.find_items(path) {
                tree_set_faded(self.tree, item, true);
            }
        }
        unsafe { InvalidateRect(self.list, null(), 0) };
    }

    /// The folder a paste goes into: a drive or folder in the tree, a folder in the list,
    /// or the folder being shown.
    fn paste_destination(&self, target: Target) -> Option<PathBuf> {
        let folder = match target {
            Target::Item(index) => {
                let entries = self.entries.borrow();
                let entry = entries.get(index as usize).filter(|e| e.is_real_folder())?;
                Some(self.current.borrow().join(&entry.name))
            }
            Target::CurrentFolder if self.searching() => None,
            _ => self.folder_of(target),
        };
        folder.filter(|folder| fs_model::holds_files(folder))
    }

    /// Pastes files from the clipboard (copied or cut here or in Explorer) into `folder`.
    fn paste(&self, folder: &Path) {
        let Some((sources, cut)) = (unsafe { clipboard_get_files(self.main) }) else {
            return;
        };
        if self.transfer(sources, folder, cut) && cut {
            // Like Explorer, a cut can be pasted once.
            unsafe { clipboard_clear(self.main) };
            self.set_cut(Vec::new());
        }
    }

    /// Paste shortcut: makes shortcuts in `folder` to the files that were copied.
    fn paste_shortcuts(&self, folder: &Path) {
        if let Some((sources, false)) = unsafe { clipboard_get_files(self.main) } {
            self.create_shortcuts(&sources, Some(folder));
        }
    }

    /// Whether the clipboard has files that were copied. As in Explorer, there are no shortcuts to
    /// what was cut, as it is about to be somewhere else.
    fn has_copied_files(&self) -> bool {
        matches!(unsafe { clipboard_get_files(self.main) }, Some((_, false)))
    }

    /// Makes a shortcut to each of some items, in `folder` or else beside the item, and records it
    /// for Undo. Where that can't be done, as for a drive, they can go on the desktop, as in
    /// Explorer.
    fn create_shortcuts(&self, targets: &[PathBuf], folder: Option<&Path>) {
        let mut made = Vec::new();
        let mut left = Vec::new();
        for target in targets {
            let place = folder.or_else(|| target.parent());
            match place.map(|place| shortcuts::make(target, place)) {
                Some(Ok(path)) => made.push(path),
                _ => left.push(target),
            }
        }
        // Those that were made have to show behind the question.
        if !made.is_empty() {
            self.show_shortcuts(&made);
        }
        let ask = |text, how| unsafe {
            MessageBoxW(self.main, text, w!("Shortcut"), how | MB_ICONWARNING)
        };
        let question = w!(
            "Windows can't create a shortcut here.\nDo you want the shortcut to be placed on the desktop instead?"
        );
        if !left.is_empty() && ask(question, MB_YESNO) == IDYES {
            let desktop = shortcuts::desktop();
            let on_desktop: Vec<PathBuf> = left
                .iter()
                .filter_map(|target| shortcuts::make(target, desktop.as_deref()?).ok())
                .collect();
            if on_desktop.len() < left.len() {
                ask(w!("The shortcut couldn't be created."), MB_OK);
            }
            if !on_desktop.is_empty() {
                self.show_shortcuts(&on_desktop);
                made.extend(on_desktop);
            }
        }
        if !made.is_empty() {
            self.history.borrow_mut().did(UndoAction::Shortcuts {
                paths: made,
                deleted: 0,
            });
        }
    }

    /// Updates the panes after shortcuts were made. As in Explorer, what is selected stays so.
    fn show_shortcuts(&self, made: &[PathBuf]) {
        let folders = made.iter().filter_map(|path| path.parent());
        let mut folders: Vec<PathBuf> = folders.map(Path::to_path_buf).collect();
        folders.dedup();
        folders.iter().for_each(|folder| notify_changed(folder));
        let current = self.current.borrow().clone();
        if self.at_home() {
            self.refresh();
        } else if self.searching() {
            self.refresh_results(&folders);
        } else if folders.iter().any(|f| recycle::same_path(f, &current))
            && let Ok(entries) = self.read_folder(&current, false)
        {
            self.sync_branch(&current, &entries);
            self.replace_entries(self.prepare_entries(entries));
        }
    }

    /// Copies or moves files into `folder` (for paste and drop), and records it for Undo.
    /// If a name is taken, Windows asks whether to replace what has it, but a copy into the same
    /// folder gets " - Copy" added, as in Explorer. Returns whether anything went: not if there
    /// was nothing to do, or the user cancelled or skipped it all.
    fn transfer(&self, sources: Vec<PathBuf>, folder: &Path, cut: bool) -> bool {
        let mut items: Vec<Transfer> = Vec::new();
        let mut names = HashSet::new();
        // What is in a folder that is moved goes with it.
        let sources = if cut {
            fs_model::without_nested(sources)
        } else {
            sources
        };
        for source in sources {
            let root = source.to_string_lossy();
            let name = if fs_model::is_drive_root(&root) && !cut {
                // A whole drive is copied into a folder with its name.
                fs_model::drive_copy_name(&tree_item(self.tree, self.find_tree_item(&source)).0)
            } else if let Some(name) = source.file_name() {
                name.to_string_lossy().into_owned()
            } else {
                continue;
            };
            let beside = source
                .parent()
                .is_some_and(|parent| recycle::same_path(parent, folder));
            // Cutting and pasting into the same folder changes nothing.
            if cut && beside {
                continue;
            }
            let is_dir = source.is_dir();
            let dest = fs_model::destination(folder, &name, is_dir, beside, &mut names);
            items.push(Transfer::new(source, dest, is_dir));
        }
        let (action, went) = self.carry_out(&mut items, cut);
        let mut history = self.history.borrow_mut();
        // Something was replaced, or added to a folder that was there.
        if items
            .iter()
            .any(|item| item.landed.is_some() && item.can_undo(cut).is_none())
        {
            history.did_for_good();
        }
        if let Some(action) = action {
            history.did(action);
        }
        went
    }

    /// Copies or moves items, and updates the panes. Returns what of it Undo can reverse, and
    /// whether anything was copied or moved at all.
    fn carry_out(&self, items: &mut [Transfer], cut: bool) -> (Option<UndoAction>, bool) {
        if items.is_empty() {
            return (None, false);
        }
        let missing = transfer::run(self.main, items, cut);
        if !missing.is_empty() {
            // This tells the user what is wrong with them.
            let of = |path: fn(&Transfer) -> &PathBuf| -> Vec<PathBuf> {
                missing.iter().map(|&i| path(&items[i]).clone()).collect()
            };
            let func = if cut { FO_MOVE } else { FO_COPY };
            self.shell_op(
                func,
                &of(|item| &item.from),
                Some(&of(|item| &item.to)),
                FOF_MULTIDESTFILES | FOF_ALLOWUNDO,
            );
        }

        let parent = |path: &PathBuf| path.parent().map(Path::to_path_buf);
        let mut changed: Vec<PathBuf> = items.iter().filter_map(|item| parent(&item.to)).collect();
        let mut went = false;
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
        for item in items.iter_mut() {
            item.look_for();
            let left = cut && !item.from.exists();
            went |= left || item.landed.is_some();
            let Some(name) = &item.landed else {
                continue;
            };
            if left {
                moved.push((item.from.clone(), item.to.with_file_name(name)));
            }
            if let Some(now) = item.can_undo(cut)
                && now.exists()
                && left == cut
            {
                done.push((item.from.clone(), now));
            }
        }
        if cut {
            // Also those of folders that were added to others, or only in part.
            changed.extend(items.iter().filter_map(|item| parent(&item.from)));
            self.folders_changed(changed, &moved);
        } else {
            self.folders_changed(changed, &[]);
        }
        let action = if done.is_empty() {
            None
        } else if cut {
            Some(UndoAction::Move { moves: done })
        } else {
            Some(UndoAction::Copy { copies: done })
        };
        (action, went)
    }

    /// Updates the panes after files were added to or taken from `folders`. If the folder
    /// being shown was itself moved (`moved` holds old and new paths), follows it.
    fn folders_changed(&self, mut folders: Vec<PathBuf>, moved: &[(PathBuf, PathBuf)]) {
        let mut unique: Vec<PathBuf> = Vec::new();
        for folder in folders.drain(..) {
            if !unique.iter().any(|f| recycle::same_path(f, &folder)) {
                unique.push(folder);
            }
        }
        let folders = unique;
        for (from, to) in moved {
            self.tabs_moved(from, to);
        }
        self.tabs_changed(&folders);
        let mut left = Vec::new();
        for folder in &folders {
            notify_changed(folder);
            if !self.folder_changed(folder) {
                left.push(folder.clone());
            }
        }
        let current = self.current.borrow().clone();
        let new_place = moved.iter().find_map(|(was, now)| {
            let rest = current.strip_prefix(was).ok()?;
            Some(now.join(rest))
        });
        if let Some(new_place) = new_place {
            self.go_to(&new_place);
        }
        // Branches that held the selected folder can be re-read once it has moved.
        for folder in left {
            if !self.current.borrow().starts_with(&folder) {
                self.folder_changed(&folder);
            }
        }
        // The results of a search can be in any of them.
        self.refresh_results(&folders);
        if self.at_home() {
            self.refresh();
        }
    }

    /// Updates the panes after items were made, deleted or moved at `paths`.
    fn paths_changed<'a>(&self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        if self.gathered() {
            // They can have been anywhere in the folder.
            let folders = paths.into_iter().filter_map(|path| path.parent());
            self.folders_changed(folders.map(Path::to_path_buf).collect(), &[]);
        } else {
            self.tabs_changed(&[self.current.borrow().clone()]);
            self.refresh_unselected();
        }
    }

    /// Ctrl+A: in the tree or list, selects everything in the list and moves the keyboard
    /// there, as Explorer does. In the address bar or a name being edited, selects all the
    /// text instead.
    fn select_all(&self) {
        let focus = unsafe { GetFocus() };
        if [self.tree, self.list, self.tiles, self.main].contains(&focus) {
            self.mark_selected(usize::MAX, true);
            unsafe { SetFocus(self.list) };
        } else if !focus.is_null() {
            let parent = unsafe { GetParent(focus) };
            if [self.address, self.search_box].contains(&focus)
                || [self.tree, self.list].contains(&parent)
            {
                send(focus, EM_SETSEL, 0, -1);
            }
        }
    }

    /// Selects or unselects an item in the list, or every item if `index` is `usize::MAX`.
    fn mark_selected(&self, index: usize, selected: bool) {
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.state = if selected { LVIS_SELECTED } else { 0 };
        item.stateMask = LVIS_SELECTED;
        send(
            self.list,
            LVM_SETITEMSTATE,
            index,
            &item as *const _ as isize,
        );
    }

    fn select_none(&self) {
        self.mark_selected(usize::MAX, false);
    }

    /// Selects the items that aren't selected, and only those.
    fn invert_selection(&self) {
        let count = self.entries.borrow().len();
        let selected = |index| {
            let state = send(self.list, LVM_GETITEMSTATE, index, LVIS_SELECTED as isize);
            state as u32 & LVIS_SELECTED != 0
        };
        let unselected: Vec<usize> = (0..count).filter(|&index| !selected(index)).collect();
        // Marking them all is one step for the list, so change the smaller part one by one.
        if unselected.len() <= count / 2 {
            self.mark_selected(usize::MAX, false);
            for index in unselected {
                self.mark_selected(index, true);
            }
        } else {
            let was_selected: Vec<usize> = (0..count).filter(|&index| selected(index)).collect();
            self.mark_selected(usize::MAX, true);
            for index in was_selected {
                self.mark_selected(index, false);
            }
        }
    }

    /// "Copy as path": puts the paths of the selected items (or the tree's folder, or the
    /// folder being shown) on the clipboard as text, quoted, one per line, as Explorer does.
    fn copy_as_path(&self, target: Target) {
        let paths = match target {
            Target::Item(_) => self.selected_list_paths(),
            _ => self.target_path(target).into_iter().collect(),
        };
        if !paths.is_empty() {
            let text = fs_model::copy_as_path_text(&paths);
            unsafe { clipboard_put_text(self.main, &text) };
        }
    }

    /// Ctrl+C, Ctrl+X and Ctrl+V while the tree or the list has the keyboard.
    fn clipboard_key(&self, key: u8) -> bool {
        let focus = unsafe { GetFocus() };
        if ![self.tree, self.list, self.tiles].contains(&focus) {
            return false;
        }
        match key {
            // Ctrl+Shift+C: Copy as path, as in Windows 11's Explorer.
            b'C' if unsafe { GetKeyState(VK_SHIFT as i32) } < 0 => {
                if let Some(target) = self.focused_target() {
                    self.copy_as_path(target);
                }
            }
            b'C' | b'X' => {
                if let Some(target) = self.focused_target() {
                    self.copy(target, key == b'X');
                }
            }
            b'V' => {
                // In the list, paste into the folder being shown, as Explorer does.
                let target = if focus == self.list {
                    Target::CurrentFolder
                } else {
                    self.focused_target().unwrap_or(Target::CurrentFolder)
                };
                if let Some(folder) = self.paste_destination(target) {
                    self.paste(&folder);
                }
            }
            _ => return false,
        }
        true
    }

    /// Undo Delete: puts back items deleted to the Recycle Bin. Returns those it put back.
    fn restore_deleted(&self, paths: &[PathBuf], since: u64) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut bins: Vec<PathBuf> = paths.iter().filter_map(|p| recycle::bin_for(p)).collect();
        bins.dedup();
        for bin in &bins {
            found.extend(recycle::find(bin, paths, since));
        }

        let mut restored = Vec::new();
        let mut problems = Vec::new();
        for path in paths {
            match found
                .iter()
                .find(|item| recycle::same_path(&item.original, path))
            {
                Some(item) => match recycle::restore(item) {
                    Ok(()) => {
                        notify_changed(path.parent().unwrap_or(path));
                        restored.push(path.clone());
                    }
                    Err(err) => problems.push(format!("{}: {err}", path.display())),
                },
                None => problems.push(format!(
                    "{}: not in the Recycle Bin any more",
                    path.display()
                )),
            }
        }
        for bin in &bins {
            notify_changed(bin);
        }
        self.paths_changed(paths);
        if !problems.is_empty() {
            let text = wide(&format!(
                "Some items couldn't be restored:\n\n{}",
                problems.join("\n")
            ));
            unsafe {
                MessageBoxW(
                    self.main,
                    text.as_ptr(),
                    w!("Undo Delete"),
                    MB_OK | MB_ICONWARNING,
                )
            };
        }
        restored
    }

    /// Opens the standard Windows Properties window for a file, folder or drive. For "This
    /// PC", as in Explorer, opens the page about the computer in Windows' Settings.
    fn show_properties(&self, target: Target) {
        if self.is_this_pc(target) {
            unsafe {
                ShellExecuteW(
                    self.main,
                    w!("open"),
                    w!("ms-settings:about"),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                )
            };
            return;
        }
        if self.is_network(target) {
            self.open_sharing_center();
            return;
        }
        if self.is_server(target) {
            // Nor has Explorer any for a computer.
            return;
        }
        if let Some(path) = self.target_path(target) {
            if path.to_string_lossy().starts_with("::") {
                self.run_on_device(target, None, "properties");
                return;
            }
            if matches!(target, Target::Item(index) if self.is_in_archive(index)) {
                self.run_shell_item(&path, w!("properties"));
                return;
            }
            let path = wide_path(&path);
            unsafe { SHObjectProperties(self.main, SHOP_FILEPATH as u32, path.as_ptr(), null()) };
        }
    }

    /// How the right-click menu looks.
    fn menu_style(&self) -> menu_row::Style {
        let fonts = self.fonts.get();
        menu_row::Style {
            scale: self.scale.get(),
            icon_font: fonts.icon,
            icon_size: self.icon_size(),
            item_height: self.menu_picture_height(),
            icon_color: MenuIcons::colors().0,
            text_font: fonts.text,
            text_height: fonts.text_h,
        }
    }

    /// Handles WM_CONTEXTMENU from the tree or the list. `x`/`y` are screen coordinates,
    /// or -1 when the menu was asked for from the keyboard (menu key or Shift+F10).
    fn context_menu(&self, control: HWND, x: i32, y: i32) {
        let from_keyboard = x == -1 && y == -1;
        if !from_keyboard && self.on_column_headings(control, x, y) {
            self.columns_menu(x, y);
            return;
        }
        let mut tree_row: HTREEITEM = 0;
        let target = if control == self.tree {
            tree_row = if from_keyboard {
                self.caret()
            } else {
                self.tree_item_at(self.tree, POINT { x, y })
            };
            let Some(target) = self.target_of(tree_row) else {
                return;
            };
            target
        } else if control == self.list {
            if !from_keyboard {
                self.select_right_clicked(POINT { x, y });
            }
            self.list_target()
        } else if control == self.tiles {
            let Some(target) = self.selected_tile() else {
                return;
            };
            target
        } else {
            return;
        };
        let is_home = matches!(target, Target::Home);
        let is_linux = self.is_linux(target);
        let is_network = self.is_network(target);
        let is_this_pc = self.is_this_pc(target);
        let is_root = is_home || is_linux || is_network || is_this_pc;
        let is_server = self.is_server(target);
        let share = self.share_of(target);
        if self.target_path(target).is_none() && !is_root {
            return;
        }

        let mut pt = POINT { x, y };
        if from_keyboard {
            // Put the menu at the item the keyboard is on.
            let rc = match target {
                Target::Item(index) => Some(self.item_rect(index, LVIR_BOUNDS)),
                Target::Quick(index) if control == self.tiles => Some(self.tile_rect(index)),
                Target::Tree(_) | Target::Quick(_) | Target::Cloud(_) | Target::Home => {
                    tree_item_rect(self.tree, tree_row, true)
                }
                Target::CurrentFolder => None,
            };
            let rc = rc.unwrap_or_default();
            pt = POINT {
                x: rc.left + self.px(24.0),
                y: rc.bottom,
            };
            unsafe { ClientToScreen(control, &mut pt) };
        }

        // As in Explorer, Shift with a right-click goes straight to all the options, but
        // Shift+F10 opens this menu, as the menu key does.
        let shift_clicked = !from_keyboard && unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        if matches!(target, Target::CurrentFolder)
            && matches!(self.page_kind.get(), Page::Network | Page::Server)
        {
            self.network_page_menu(pt, shift_clicked, from_keyboard);
            return;
        }

        // In the tree, show which item the menu is for without moving the selection.
        if tree_row != 0 {
            let highlight = TVGN_DROPHILITE as usize;
            send(self.tree, TVM_SELECTITEM, highlight, tree_row);
        }
        let end_highlight = || {
            if control == self.tree {
                send(self.tree, TVM_SELECTITEM, TVGN_DROPHILITE as usize, 0);
            }
        };
        let pane_folder = self.pane_folder(target, control);
        *self.new_in.borrow_mut() = pane_folder.clone();
        if shift_clicked && !is_home && !is_linux {
            self.show_more_options(target, pane_folder.is_some(), pt, None);
            end_highlight();
            return;
        }
        if self.has_only_shell_menu(target) {
            let prepared = self.prepare_more_options(target, false, false);
            self.show_more_options(target, false, pt, prepared);
            self.get_device_menu_ready();
            return;
        }
        let extensions = self.extensions_for(target);
        let drive = self.drive_root(target);
        let mut more_options = None;
        let mut drive_commands = Vec::new();
        if let Some(drive) = &drive
            && let Some(prepared) = self.prepare_more_options(target, pane_folder.is_some(), false)
        {
            let known = self.drive_commands.borrow().get(drive).cloned();
            // Only the first menu of each drive has to wait for them, usually for half a second.
            let longest = Duration::from_millis(if known.is_some() { 0 } else { 4000 });
            let (prepared, found) = {
                let _busy = BusyCursor::new();
                prepared.drive_commands(longest)
            };
            drive_commands = found.or(known).unwrap_or_default();
            more_options = Some(prepared);
        }
        let branch_command = self.branch_command(target);
        let pin_choice = self.pin_choice(target);
        let cloud_items = self.cloud_items(target);
        let attributes: Vec<u32> = cloud_items.iter().map(|&(_, a)| a).collect();
        let (always_kept, can_free_up) = fs_model::cloud_choices(&attributes);
        let is_folder = self.folder_of(target).is_some();
        let in_results = self.gathered()
            && matches!(target, Target::Item(_))
            && send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) == 1;
        let open_with = self.open_with_for(target).map(Rc::new);
        *self.open_with.borrow_mut() = open_with.clone();
        let new_menu = match &pane_folder {
            Some(folder) => NewMenu::new(folder, on_new_item).map(Rc::new),
            None if matches!(target, Target::CurrentFolder) => self.new_menu_here(),
            None => None,
        };
        *self.new_menu.borrow_mut() = new_menu.clone();
        let open_icon = self.open_icon(target, open_with.as_deref());
        let terminal_icon = is_folder.then(|| self.terminal_icon()).flatten();
        let can_run_as_admin = self.can_run_as_admin(target, open_with.as_deref());
        let glyph = MenuPicture::Glyph;
        let mut menu_icons = MenuIcons::new(self.icon_size());
        let command = unsafe {
            let menu = CreatePopupMenu();
            // The order and the lines are those of Explorer's. A line before a group, if it isn't
            // the first.
            let new_group = || {
                let count = GetMenuItemCount(menu);
                if count > 0 && GetMenuItemID(menu, count - 1) != 0 {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
            };
            if !matches!(target, Target::CurrentFolder) {
                // Enter does nothing in This PC, where the selected folder is already open.
                let text = if control == self.tree && self.is_under_line(tree_row) {
                    w!("&Open")
                } else {
                    w!("&Open\tEnter")
                };
                if let Some(command) = branch_command {
                    let (text, picture) = match command {
                        "Expand" => (w!("&Expand"), w!("\u{E70D}")),
                        _ => (w!("Co&llapse"), w!("\u{E70E}")),
                    };
                    menu_icons.append(menu, MENU_BRANCH, text, glyph(picture), true);
                    new_group();
                } else {
                    let open_file = glyph(w!("\u{E8E5}"));
                    menu_icons.append(menu, MENU_OPEN, text, open_file, true);
                    if let Some(pixels) = open_icon {
                        menu_icons.set(menu, 0, &pixels);
                    }
                    SetMenuDefaultItem(menu, MENU_OPEN as u32, 0);
                }
                if let Some(open_with) = &open_with {
                    open_with.add_to(menu, 1);
                    // It adds nothing for some files.
                    if GetMenuItemCount(menu) > 1 {
                        menu_icons.add_unmarked(menu, 1, glyph(w!("\u{E7AC}")), true);
                    }
                }
                if can_run_as_admin {
                    let text = w!("Run as &administrator");
                    let shield = glyph(w!("\u{E7EF}"));
                    menu_icons.append(menu, MENU_RUN_AS_ADMIN, text, shield, true);
                }
                if in_results {
                    let text = w!("Open file &location");
                    menu_icons.append(menu, MENU_LOCATION, text, glyph(w!("\u{E8DA}")), true);
                }
                if is_root || is_folder {
                    let text = w!("Open in new ta&b");
                    menu_icons.append(menu, MENU_NEW_TAB, text, glyph(w!("\u{F7ED}")), true);
                    let text = w!("Op&en in new window");
                    menu_icons.append(menu, MENU_NEW_WINDOW, text, glyph(w!("\u{E8A7}")), true);
                }
                if share.is_some() || is_network || is_this_pc {
                    let text = w!("&Map network drive...");
                    let picture = glyph(w!("\u{E8CE}"));
                    menu_icons.append(menu, MENU_MAP_DRIVE, text, picture, true);
                }
                if is_network || is_this_pc {
                    let text = w!("Dis&connect network drive...");
                    let picture = glyph(w!("\u{E8CD}"));
                    menu_icons.append(menu, MENU_DISCONNECT_DRIVE, text, picture, true);
                }
                for (command, found) in (MENU_DRIVE..).zip(&drive_commands) {
                    let picture = match found.verb.as_str() {
                        "eject" => w!("\u{F847}"),
                        "disconnectNetworkDrive" => w!("\u{E8CD}"),
                        "format" => w!("\u{EDA2}"), // a drive
                        _ => w!("\u{E72E}"),        // BitLocker's: a lock
                    };
                    let text = wide(&found.text);
                    menu_icons.append(menu, command, text.as_ptr(), glyph(picture), true);
                }
                if let Some(choice) = &pin_choice {
                    let (text, picture) = pin_text(choice);
                    menu_icons.append(menu, MENU_PIN, text, glyph(picture), true);
                }
                let in_server = self.showing_network() && matches!(target, Target::Item(_));
                if self.can_copy(target) && drive.is_none() && share.is_none() && !in_server {
                    let picture = glyph(w!("\u{F012}"));
                    if classic_menu::has_other_archives() {
                        let kinds = CreatePopupMenu();
                        for (command, text) in [
                            (MENU_ZIP, w!("&ZIP File")),
                            (MENU_7Z, w!("&7z File")),
                            (MENU_TAR, w!("&TAR File")),
                            (MENU_COMPRESS_MORE, w!("&Additional options")),
                        ] {
                            if command == MENU_COMPRESS_MORE {
                                AppendMenuW(kinds, MF_SEPARATOR, 0, null());
                            }
                            AppendMenuW(kinds, MF_STRING, command as usize, text);
                        }
                        let position = GetMenuItemCount(menu) as u32;
                        AppendMenuW(menu, MF_POPUP, kinds as usize, w!("Compress to..."));
                        menu_icons.add_unmarked(menu, position, picture, true);
                    } else {
                        let text = w!("Compress to ZIP file");
                        menu_icons.append(menu, MENU_ZIP, text, picture, true);
                    }
                }
            }
            let undo = (self.history.borrow().last_done()).map(|last| last.menu_text());
            let add_undo = |menu_icons: &mut MenuIcons| {
                if let Some(text) = undo.filter(|_| !is_home) {
                    new_group();
                    menu_icons.append(menu, MENU_UNDO, text, glyph(w!("\u{E7A7}")), true);
                }
            };
            let on_background = matches!(target, Target::CurrentFolder);
            if on_background {
                add_undo(&mut menu_icons);
                new_group();
            }
            let add_new = |menu_icons: &mut MenuIcons| {
                if let Some(new_menu) = &new_menu {
                    let position = GetMenuItemCount(menu) as u32;
                    new_menu.add_to(menu, position);
                    // The toolbar's icon for it.
                    menu_icons.add_unmarked(menu, position, glyph(w!("\u{ECC8}")), true);
                }
            };
            if on_background {
                add_new(&mut menu_icons);
            }
            if !is_root {
                let text = w!("Copy &as path\tCtrl+Shift+C");
                let picture = MenuPicture::Drawn(&icons::COPY_PATH);
                menu_icons.append(menu, MENU_COPY_PATH, text, picture, true);
            }
            if !on_background {
                add_new(&mut menu_icons);
            }
            if !is_home && !is_server {
                let text = w!("P&roperties\tAlt+Enter");
                let picture = glyph(w!("\u{E90F}"));
                menu_icons.append(menu, MENU_PROPERTIES, text, picture, !is_linux);
            }
            if !cloud_items.is_empty() {
                new_group();
                let tick = if always_kept { "\u{E73E}" } else { "\u{E930}" };
                let tick = wide(tick);
                let text = w!("Always &keep on this device");
                menu_icons.append(menu, MENU_ALWAYS_KEEP, text, glyph(tick.as_ptr()), true);
                if always_kept {
                    // Its icon is the tick, but screen readers are told by this.
                    CheckMenuItem(menu, MENU_ALWAYS_KEEP as u32, MF_CHECKED);
                }
                if can_free_up {
                    let text = w!("&Free up space");
                    menu_icons.append(menu, MENU_FREE_UP, text, glyph(w!("\u{E753}")), true);
                }
            }
            if !on_background {
                add_undo(&mut menu_icons);
            }
            new_group();
            let mut add_terminal = || {
                if is_folder && !is_server {
                    let text = w!("Open in &Terminal");
                    menu_icons.append(menu, MENU_TERMINAL, text, glyph(w!("\u{E756}")), true);
                    if let Some(pixels) = &terminal_icon {
                        let position = GetMenuItemCount(menu) - 1;
                        menu_icons.set(menu, position as u32, pixels);
                    }
                }
            };
            match &extensions {
                Some(extensions) if !is_root || is_this_pc => {
                    extensions.add_to(menu, "Terminal", &mut add_terminal);
                }
                _ => add_terminal(),
            }
            if !is_home && !is_linux {
                new_group();
                let text = w!("Sho&w more options");
                menu_icons.append(menu, MENU_MORE, text, glyph(w!("\u{E712}")), true);
            }
            let last = GetMenuItemCount(menu) - 1;
            if GetMenuItemID(menu, last) == 0 {
                // No group came after it.
                DeleteMenu(menu, last as u32, MF_BYPOSITION);
            }
            let style = self.menu_style();
            let buttons = self.menu_buttons(target);
            if !is_home && !is_linux && more_options.is_none() {
                more_options = self.prepare_more_options(target, pane_folder.is_some(), false);
            }
            let command =
                menu_row::track(menu, MENU_ROW, buttons, style, pt, self.main, from_keyboard);
            if let Some(drive) = &drive {
                if let Some(prepared) = more_options.take() {
                    let (prepared, found) = prepared.drive_commands(Duration::ZERO);
                    if let Some(found) = found {
                        // What there is now, for the next menu.
                        self.drive_commands
                            .borrow_mut()
                            .insert(drive.clone(), found);
                    }
                    more_options = Some(prepared);
                }
                let picked = usize::try_from(command - MENU_DRIVE).ok();
                if let Some(picked) = picked.and_then(|index| drive_commands.get(index))
                    && let Some(prepared) = more_options.take()
                {
                    prepared.run(&picked.verb);
                }
            }
            if command != MENU_MORE {
                // It mustn't be using the items when something is done with them.
                more_options = None;
            }
            if let Some(open_with) = &open_with {
                open_with.run(self.main, command);
            }
            self.open_with.take();
            if let Some(new_menu) = &new_menu {
                new_menu.run(self.main, command.max(0) as usize);
            }
            self.new_menu.take();
            if let Some(extensions) = &extensions {
                extensions.run(command);
            }
            DestroyMenu(menu);
            command
        };
        if command == MENU_MORE {
            self.show_more_options(target, pane_folder.is_some(), pt, more_options);
        }
        end_highlight();

        match (command, target) {
            (MENU_OPEN, _) => self.open_target(target),
            (MENU_BRANCH, _) => self.toggle_branch(target),
            (MENU_RUN_AS_ADMIN, _) => self.run_as_admin(target),
            (MENU_LOCATION, Target::Item(index)) => self.open_location(index),
            (MENU_PIN, _) => {
                if let Some(choice) = pin_choice {
                    self.change_pins(choice);
                }
            }
            (MENU_ALWAYS_KEEP, _) if always_kept => {
                self.keep_on_device(cloud_items, Keep::AsNeeded)
            }
            (MENU_ALWAYS_KEEP, _) => self.keep_on_device(cloud_items, Keep::Always),
            (MENU_FREE_UP, _) => self.keep_on_device(cloud_items, Keep::Online),
            (MENU_MAP_DRIVE, _) => network::map_drive(self.main, share.as_deref()),
            (MENU_DISCONNECT_DRIVE, _) => network::disconnect_drive(self.main),
            (MENU_NEW_WINDOW, _) => self.open_in_new_window(target),
            (MENU_NEW_TAB, _) => self.open_in_new_tab(target),
            (MENU_TERMINAL, _) => self.open_in_terminal(target),
            (MENU_PROPERTIES, _) => self.show_properties(target),
            (MENU_DELETE, _) => self.delete(target),
            (MENU_UNDO, _) => self.undo(),
            (MENU_CUT, _) => self.copy(target, true),
            (MENU_COPY, _) => self.copy(target, false),
            (MENU_RENAME, _) => self.start_rename(target),
            (MENU_COPY_PATH, _) => self.copy_as_path(target),
            (MENU_PASTE, _) => self.paste_into(target),
            (MENU_ZIP, _) => self.send_on(target, Errand::CompressToZip),
            (MENU_7Z, _) => self.send_on(target, Errand::CompressTo7z),
            (MENU_TAR, _) => self.send_on(target, Errand::CompressToTar),
            (MENU_COMPRESS_MORE, _) => self.send_on(target, Errand::CompressMore),
            (MENU_SHARE, _) => self.share(target),
            _ => {}
        }
    }

    /// Expand or Collapse on the right-click menu.
    fn toggle_branch(&self, target: Target) {
        if let Some(item) = self.branch_of(target) {
            send(self.tree, TVM_EXPAND, TVE_TOGGLE as usize, item);
            self.rows_changed();
        }
    }

    /// Open on the right-click menu.
    fn open_target(&self, target: Target) {
        match target {
            Target::Tree(item) if !self.is_under_line(item) => {
                self.go_in_panel(&self.item_path(item));
            }
            Target::Tree(item) if item == self.caret() => {
                self.go_to_in_tree(&self.item_path(item));
            }
            Target::Tree(item) => self.select_tree_item(item),
            Target::Item(index) => self.activate(index),
            Target::Quick(index) => self.open_quick_link(index),
            Target::Cloud(index) => self.open_cloud(index),
            Target::Home => self.go_home(),
            Target::CurrentFolder => {}
        }
    }

    /// Has Windows do something with what the menu was for.
    fn send_on(&self, target: Target, errand: Errand) {
        let paths = self.menu_paths(target);
        if !paths.is_empty() {
            classic_menu::send_on(self.main, WM_CLASSIC_MADE, errand, &paths);
        }
    }

    /// Shows Windows' window for sharing files.
    fn share(&self, target: Target) {
        if !share::show(self.main, &self.menu_paths(target)) {
            let text = w!("Windows can't share this.");
            unsafe { MessageBoxW(self.main, text, w!("Share"), MB_OK | MB_ICONERROR) };
        }
    }

    fn menu_paths(&self, target: Target) -> Vec<PathBuf> {
        match target {
            Target::Item(_) => self.selected_list_paths(),
            _ => self.target_path(target).into_iter().collect(),
        }
    }

    fn paste_into(&self, target: Target) {
        if let Some(folder) = self.paste_destination(target) {
            self.paste(&folder);
        }
    }

    /// What other programs have for the right-click menu of a target, which they are asked for
    /// while the rest of the menu is made.
    fn extensions_for(&self, target: Target) -> Option<Extensions> {
        let (paths, kinds) = self.extended_items(target)?;
        Some(Extensions::ask(paths, kinds, self.icon_size()))
    }

    /// What those are for: the items and each kind of item that there is among them.
    fn extended_items(&self, target: Target) -> Option<(Vec<PathBuf>, Vec<MenuItemKind>)> {
        let kind = |path: &Path, is_folder: bool| {
            let path = path.to_string_lossy();
            if fs_model::is_drive_root(&path) {
                MenuItemKind::Drive
            } else if is_folder {
                MenuItemKind::Folder
            } else {
                let name = path.rsplit('\\').next().unwrap_or_default();
                MenuItemKind::File(fs_model::dotted_extension(name).to_string())
            }
        };
        let mut paths = Vec::new();
        // Each kind once, as thousands of items can be selected.
        let mut kinds = Vec::new();
        match target {
            // They couldn't do anything with what is in a ZIP file.
            Target::Item(_) if self.archived_selected() => return None,
            // Nor with a computer, a device or a printer.
            Target::Item(_) if self.showing_network() && !self.shares_selected() => return None,
            _ if self.is_server(target) => return None,
            Target::Item(_) => {
                for (path, is_folder) in self.selected_list_items() {
                    let kind = kind(&path, is_folder);
                    if !kinds.contains(&kind) {
                        kinds.push(kind);
                    }
                    paths.push(path);
                }
            }
            Target::CurrentFolder => {
                paths.push(self.target_path(target)?);
                kinds.push(MenuItemKind::Background);
            }
            _ => {
                let path = self.target_path(target)?;
                kinds.push(kind(&path, true));
                paths.push(path);
            }
        }
        (!paths.is_empty()).then_some((paths, kinds))
    }

    /// "Show more options": Windows' whole menu for a target, with everything that other programs
    /// have added to it. `extended` is for also having what is only there with Shift held.
    /// `prepared` is that menu if it was already started on, with the same target.
    fn show_more_options(
        &self,
        target: Target,
        in_pane: bool,
        place: POINT,
        prepared: Option<Prepared>,
    ) {
        if self.classic_menu_open.get() {
            return;
        }
        let Some(prepared) = prepared.or_else(|| self.prepare_more_options(target, in_pane, true))
        else {
            return;
        };
        let focus = unsafe { GetFocus() };
        self.classic_menu_open.set(true);
        let (message, made) = (WM_CLASSIC_MENU, WM_CLASSIC_MADE);
        let done = classic_menu::track(self.main, message, made, prepared, place);
        if self.page_kind.get() == Page::Network && done.ready.is_some() {
            *self.device_menu.borrow_mut() = done.ready;
        }
        if done.is_running && self.only_shell_knows(target) {
            self.set_waiting(true);
        }
        self.classic_menu_open.set(false);
        unsafe {
            // Being activated again put it on the tree. If a program's window is in front, that
            // is to keep it.
            if GetForegroundWindow() == self.main {
                SetFocus(focus);
            } else {
                SendMessageW(self.main, WM_NCACTIVATE, 0, 0);
            }
        }
        match done.command {
            Some(ShellCommand::Open) if self.branch_command(target).is_some() => {
                self.toggle_branch(target)
            }
            Some(ShellCommand::Open) => self.open_target(target),
            Some(ShellCommand::NewWindow) => self.open_in_new_window(target),
            Some(ShellCommand::NewTab) => self.open_in_new_tab(target),
            Some(ShellCommand::Cut) => self.copy(target, true),
            Some(ShellCommand::Copy) => self.copy(target, false),
            Some(ShellCommand::CopyPath) => self.copy_as_path(target),
            Some(ShellCommand::Paste) => self.paste_into(target),
            Some(ShellCommand::PasteShortcut) => {
                if let Some(folder) = self.paste_destination(target) {
                    self.paste_shortcuts(&folder);
                }
            }
            Some(ShellCommand::CreateShortcut) => {
                self.create_shortcuts(&self.menu_paths(target), None)
            }
            Some(ShellCommand::Rename) => self.start_rename(target),
            Some(ShellCommand::Share) => self.share(target),
            Some(ShellCommand::Delete) => self.delete(target),
            Some(ShellCommand::Undo) => self.undo(),
            None => {}
        }
    }

    /// Starts a process that gets that menu ready. `in_pane` is for `pane_folder`, and `extended` for Shift.
    fn prepare_more_options(
        &self,
        target: Target,
        in_pane: bool,
        extended: bool,
    ) -> Option<Prepared> {
        // The empty space of This PC has the menu of This PC itself, as it does here.
        let is_this_pc = self.is_this_pc(target);
        let is_network = self.is_network(target);
        let paths = match target {
            _ if is_this_pc => vec![PathBuf::from("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")],
            _ if is_network => vec![PathBuf::from(network::SHELL_FOLDER)],
            _ => {
                let paths = self.menu_paths(target);
                paths.iter().map(|path| self.with_id_list(path)).collect()
            }
        };
        if paths.is_empty() {
            return None;
        }
        let background = matches!(target, Target::CurrentFolder) && !is_this_pc && !is_network;
        let instead_of_open = self.branch_command(target);
        let packaged = (self.extended_items(target))
            .map_or(Vec::new(), |(_, kinds)| Extensions::classes(&kinds));
        let in_pane = in_pane.then(|| Extensions::classes(&[MenuItemKind::Background]));
        let request = classic_menu::Request {
            background,
            extended,
            packaged,
            in_pane,
            instead_of_open,
            unpins: self.is_server(target)
                && matches!(self.pin_choice(target), Some((_, PinChoice::Unpin(_)))),
            app_can: ShellCommands {
                // Windows' own Open for what is in a ZIP file only works in Explorer.
                open: instead_of_open.is_some()
                    || !background
                        && paths.len() == 1
                        && (self.folder_of(target).is_some() || self.archived_selected()),
                change: self.can_delete(target),
                rename: self.can_rename(target),
                copy: self.can_copy(target),
                paste: self.paste_destination(target).is_some(),
                paste_shortcut: self.paste_destination(target).is_some() && self.has_copied_files(),
                // From its path the shell takes long to find a device again, but this menu has it.
                link: !background
                    && !is_this_pc
                    && !is_network
                    && !self.archived_selected()
                    && !self.only_shell_knows(target),
                share: self.can_share(target),
            },
            paths,
        };
        let ready = (self.has_only_shell_menu(target))
            .then(|| self.device_menu.take())
            .flatten();
        classic_menu::prepare(self.main, &request, ready)
    }

    /// The buttons at the top or bottom of the right-click menu, in Explorer's order. As there, Paste
    /// is only among them when there is something to paste.
    fn menu_buttons(&self, target: Target) -> Vec<menu_row::Button> {
        let button = |command, glyph, label, key| menu_row::Button {
            command,
            glyph,
            label,
            key,
        };
        let can_paste = self.paste_destination(target).is_some()
            && unsafe { IsClipboardFormatAvailable(CF_HDROP as u32) } != 0;
        let can_change = self.can_delete(target);
        let can_copy = self.can_copy(target);
        let can_rename = self.can_rename(target);
        let mut buttons = Vec::new();
        if can_change {
            buttons.push(button(MENU_CUT, w!("\u{E8C6}"), w!("Cut"), b't'));
        }
        if can_copy {
            buttons.push(button(MENU_COPY, w!("\u{E8C8}"), w!("Copy"), b'c'));
        }
        if can_paste {
            buttons.push(button(MENU_PASTE, w!("\u{E77F}"), w!("Paste"), b'p'));
        }
        if can_rename {
            buttons.push(button(MENU_RENAME, w!("\u{E8AC}"), w!("Rename"), b'm'));
        }
        if self.can_share(target) {
            buttons.push(button(MENU_SHARE, w!("\u{E72D}"), w!("Share"), b's'));
        }
        if can_change {
            buttons.push(button(MENU_DELETE, w!("\u{E74D}"), w!("Delete"), b'd'));
        }
        buttons
    }

    /// Handles a message from an open menu. Open with and New, which are Windows' own, fill
    /// their submenus when they open; the items of every menu are set equally far apart.
    fn menu_message(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let for_row = menu_keys::handle(msg, wparam, lparam)
            .or_else(|| menu_row::handle(msg, wparam, lparam));
        if for_row.is_some() || msg == WM_MENUSELECT {
            return for_row;
        }
        let open_with = self.open_with.borrow().clone();
        let handled = open_with
            .and_then(|menu| menu.handle(msg, wparam, lparam))
            .or_else(|| {
                let new_menu = self.new_menu.borrow().clone();
                new_menu?.handle(msg, wparam, lparam)
            });
        // Not the window's own menu, under its icon.
        if msg == WM_INITMENUPOPUP && lparam >> 16 == 0 {
            self.space_menu(wparam as HMENU);
        }
        handled
    }

    /// The height of the pictures beside the items of menus, with the space around them.
    fn menu_picture_height(&self) -> i32 {
        self.icon_size() + 2 * self.px(MENU_ICON_MARGIN)
    }

    /// Sets the items of a menu that is about to open as far apart as those of every other.
    /// Windows makes an item as tall as its picture needs, so each gets one of the same height:
    /// its icon with space above and below, or its mark, which a picture hides, or nothing.
    fn space_menu(&self, menu: HMENU) {
        let height = self.menu_picture_height();
        let fades = grey_icons::shown();
        for position in 0..unsafe { GetMenuItemCount(menu) }.max(0) as u32 {
            let mut info: MENUITEMINFOW = unsafe { std::mem::zeroed() };
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_BITMAP;
            let found = unsafe { GetMenuItemInfoW(menu, position, 1, &mut info) } != 0;
            if !found || info.fType & (MFT_SEPARATOR | MFT_OWNERDRAW) != 0 {
                continue;
            }
            let grey = info.fState & MFS_GRAYED != 0;
            let empty = info.hbmpItem.is_null() && info.fState & MFS_CHECKED == 0;
            let (mut pixels, width) = if info.hbmpItem.is_null() {
                let mark = match info.fState & MFS_CHECKED != 0 {
                    true if info.fType & MFT_RADIOCHECK != 0 => Mark::Dot,
                    true => Mark::Tick,
                    false => Mark::None,
                };
                let color = if grey {
                    unsafe { GetSysColor(COLOR_GRAYTEXT) }
                } else {
                    MenuIcons::colors().0
                };
                let size = self.icon_size() as usize;
                let pixels = icons::draw_mark(mark, size, color);
                let width = pixels.len() / size;
                (pixels, width)
            } else {
                // None for Windows' own, such as HBMMENU_CALLBACK.
                let mut bitmap: BITMAP = unsafe { std::mem::zeroed() };
                let size = size_of::<BITMAP>() as i32;
                let read =
                    unsafe { GetObjectW(info.hbmpItem, size, (&raw mut bitmap).cast()) } != 0;
                if !read || bitmap.bmBitsPixel != 32 || bitmap.bmHeight.abs() >= height {
                    continue;
                }
                let pixels = unsafe {
                    let dc = GetDC(null_mut());
                    let (w, h) = (bitmap.bmWidth, bitmap.bmHeight.abs());
                    let pixels = bitmap_pixels(dc, info.hbmpItem, w, h);
                    ReleaseDC(null_mut(), dc);
                    pixels
                };
                (pixels, bitmap.bmWidth as usize)
            };
            let (picture, bits) = create_bitmap(width as i32, height);
            if bits.is_null() {
                continue;
            }
            if grey && fades {
                pixels
                    .iter_mut()
                    .for_each(|pixel| *pixel = icons::faded(*pixel));
            }
            let above = (height as usize - pixels.len() / width) / 2;
            unsafe {
                // The rest of a new bitmap is see-through.
                let start = bits.add(width * above);
                std::slice::from_raw_parts_mut(start, pixels.len()).copy_from_slice(&pixels);
                if empty && grey {
                    // Beside an item that can't be picked, Windows draws a see-through picture
                    // as a grey block.
                    fill_with_menu(
                        picture,
                        std::slice::from_raw_parts_mut(bits, width * height as usize),
                    );
                }
                info.fMask = MIIM_BITMAP;
                info.hbmpItem = picture;
                SetMenuItemInfoW(menu, position, 1, &info);
            }
            if grey && fades {
                grey_icons::keep(picture);
            }
            self.menu_pictures.borrow_mut().push(picture);
        }
    }

    /// The extension, with its dot, of the file that opening a target opens: for a shortcut, that
    /// of the file it leads to, which `open_with` has. None if the target isn't a file.
    fn opened_extension(&self, target: Target, open_with: Option<&OpenWith>) -> Option<String> {
        let Target::Item(index) = target else {
            return None;
        };
        let entries = self.entries.borrow();
        let entry = entries.get(index as usize).filter(|e| !e.is_dir)?;
        let extension = match open_with {
            Some(open_with) => open_with.extension(),
            None => fs_model::dotted_extension(entry.file_name()),
        };
        Some(extension.to_string())
    }

    /// Whether the right-click menu has "Run as administrator": for one program, a script such as
    /// a .bat file, or a shortcut to either. Not for one in a ZIP file, which has to be unpacked.
    fn can_run_as_admin(&self, target: Target, open_with: Option<&OpenWith>) -> bool {
        send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) <= 1
            && !self.archived_selected()
            && (self.opened_extension(target, open_with))
                .is_some_and(|extension| open_with::runs_as_admin(&extension))
    }

    /// The icon for Open on the right-click menu, as `icon_size` rows of pixels ready for a menu:
    /// a file's is that of the app that opens it, and anything else has its own. None if the
    /// file's type has no app.
    fn open_icon(&self, target: Target, open_with: Option<&OpenWith>) -> Option<Vec<u32>> {
        if let Some(extension) = self.opened_extension(target, open_with) {
            match open_with::opener(&extension) {
                Opener::App(app) => {
                    let icon = open_with::opener_icon(&app, self.icon_size())?;
                    let pixels = self.menu_pixels(icon);
                    unsafe { DeleteObject(icon) };
                    return pixels;
                }
                Opener::Itself => {}
                Opener::None => return None,
            }
        }
        let icon = match target {
            Target::Item(index) => {
                let entry = self.entries.borrow().get(index as usize)?.clone();
                let kinds = self.kinds.borrow();
                let kind = &kinds[entry.kind as usize];
                self.own_icon(&entry, kind).unwrap_or(kind.icon)
            }
            Target::Tree(item) => tree_icon(self.tree, item),
            Target::Quick(index) => {
                let icon = self.quick_links.borrow().get(index)?.icon;
                self.row_icon(icon)
            }
            Target::Cloud(index) => {
                let icon = self.clouds.borrow().get(index)?.icon;
                self.row_icon(icon)
            }
            Target::Home => self.row_icon(home_icon()?),
            Target::CurrentFolder => return None,
        };
        unsafe {
            let icon = ImageList_GetIcon(self.row_icons.get(), icon, ILD_NORMAL);
            let mut info: ICONINFO = std::mem::zeroed();
            if icon.is_null() || GetIconInfo(icon, &mut info) == 0 {
                return None;
            }
            let pixels = self.menu_pixels(info.hbmColor);
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            DestroyIcon(icon);
            pixels
        }
    }

    /// The middle of a bitmap, `icon_size` wide and tall, with its colours as menus want them.
    fn menu_pixels(&self, bitmap: HBITMAP) -> Option<Vec<u32>> {
        let mut info: BITMAP = unsafe { std::mem::zeroed() };
        let mut pixels = unsafe {
            GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut info).cast());
            let dc = GetDC(null_mut());
            let pixels = bitmap_pixels(dc, bitmap, info.bmWidth, info.bmHeight.abs());
            ReleaseDC(null_mut(), dc);
            pixels
        };
        let (width, size) = (info.bmWidth as usize, self.icon_size() as usize);
        // Not for a bitmap without any alpha, which would show as a black square.
        (fs_model::premultiply(&mut pixels) && width > 0)
            .then(|| fs_model::centre_square(&pixels, width, size))
    }

    /// "Open with" for the selected file. As in Explorer, there is none for a folder, or when
    /// several items are selected.
    fn open_with_for(&self, target: Target) -> Option<OpenWith> {
        let Target::Item(_) = target else {
            return None;
        };
        let several = send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) > 1;
        // The apps couldn't open what is in a ZIP file.
        if several
            || self.folder_of(target).is_some()
            || self.archived_selected()
            || self.showing_network()
        {
            return None;
        }
        OpenWith::new(self.target_path(target)?, self.px(16.0))
    }

    // ---- Drag and drop ----

    /// A drag started on the tree or list: drags the selected items (or the tree's folder)
    /// with the shell's own data object, so they can be dropped here or in other apps.
    fn begin_drag(&self, target: Target) {
        let mut paths = self.paths_for_clipboard(target);
        let mut allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        if self.has_only_shell_menu(target) || self.is_server(target) {
            // Computers, devices and printers.
            paths = self.menu_paths(target);
            paths = paths.iter().map(|path| self.with_id_list(path)).collect();
            allowed = DROPEFFECT_LINK;
        } else if !paths.is_empty() && paths.iter().all(|path| fs_model::is_share(path)) {
            allowed = DROPEFFECT_COPY | DROPEFFECT_LINK;
        }
        if paths.is_empty() {
            return;
        }
        let Some(data) = dnd::data_object_for(&paths) else {
            return;
        };
        dnd::drag(self.main, data.0, &paths, allowed);
        drop(data);
        if allowed & DROPEFFECT_MOVE == 0 {
            return;
        }
        // A drop on another app (Explorer, say) may move or delete the items, maybe in the
        // background: look now and again in a moment.
        *self.dragged_out.borrow_mut() = paths;
        self.after_drag_out();
        unsafe { SetTimer(self.main, TIMER_AFTER_DRAG, 1500, None) };
    }

    /// Updates the panes if items dragged out of the window are no longer where they were.
    fn after_drag_out(&self) {
        let gone: Vec<PathBuf> = self
            .dragged_out
            .borrow()
            .iter()
            .filter(|p| !p.exists())
            .cloned()
            .collect();
        if gone.is_empty() {
            return;
        }
        self.dragged_out.borrow_mut().retain(|p| p.exists());
        let folders = gone
            .iter()
            .filter_map(|p| p.parent())
            .map(Path::to_path_buf)
            .collect();
        self.folders_changed(folders, &[]);
    }

    /// The folder a drop at `point` (screen coordinates) on `pane` would go into, and the
    /// item to highlight: a folder under the mouse, or in the list, the folder being shown.
    fn drop_folder_at(&self, pane: HWND, point: POINT) -> (Option<PathBuf>, (HWND, isize)) {
        let none = (null_mut(), -1);
        if pane == self.tab_bar.window {
            let found = (self.tab_bar.tab_at(point))
                .and_then(|tab| Some((self.tab_folder(tab)?, (pane, tab as isize))));
            return found.map_or((None, none), |(folder, tab)| (Some(folder), tab));
        }
        let mut client = point;
        unsafe { ScreenToClient(pane, &mut client) };
        if pane == self.tree {
            let mut hit = TVHITTESTINFO {
                pt: client,
                flags: 0,
                hItem: 0,
            };
            let item = send(self.tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize);
            if item != 0 && hit.flags & TVHT_ONITEM != 0 {
                let folder = self.target_of(item).and_then(|t| self.target_path(t));
                if folder.is_some() {
                    return (folder, (self.tree, item));
                }
            }
            return (None, none);
        }
        let mut hit: LVHITTESTINFO = unsafe { std::mem::zeroed() };
        hit.pt = client;
        let index = send(self.list, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
        if index >= 0 && hit.flags & LVHT_ONITEM != 0 {
            let entries = self.entries.borrow();
            if let Some(entry) = entries.get(index as usize).filter(|e| e.is_real_folder()) {
                let folder = self.current.borrow().join(&entry.name);
                return (Some(folder), (self.list, index));
            }
        }
        // Search results and the files on the Home page are in folders of their own, so there is nowhere to put it.
        let current = self.current.borrow().clone();
        let can_drop = !current.as_os_str().is_empty() && !self.gathered();
        (can_drop.then_some(current), none)
    }

    /// Highlights the folder a drop would go into, as Explorer does.
    fn set_drop_highlight(&self, new: (HWND, isize)) {
        let old = self.drop_highlight.replace(new);
        if old == new {
            return;
        }
        self.drop_image.show(false);
        for (pane, item) in [old, new] {
            if pane == self.list {
                send(self.list, LVM_REDRAWITEMS, item as usize, item);
            }
        }
        let tab = (new.0 == self.tab_bar.window).then_some(new.1 as usize);
        self.tab_bar.set_drop_target(tab);
        let tree_item = if new.0 == self.tree { new.1 } else { 0 };
        if old.0 == self.tree || tree_item != 0 {
            send(
                self.tree,
                TVM_SELECTITEM,
                TVGN_DROPHILITE as usize,
                tree_item,
            );
        }
        unsafe {
            UpdateWindow(self.list);
            UpdateWindow(self.tree);
        }
        self.drop_image.show(true);
    }

    /// While dragging near an edge a pane can scroll past, scrolls it; while resting on a
    /// closed folder in the tree or on a tab for a moment, opens it.
    fn drag_assist(&self, pane: HWND, point: POINT, highlight: (HWND, isize)) {
        if pane == self.tab_bar.window {
            self.drag_over_tabs(point);
            return;
        }
        // The Home page scrolls its lists.
        let pane = if pane == self.list && self.at_home() {
            self.page
        } else {
            pane
        };
        let now = Instant::now();
        let mut client = point;
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            ScreenToClient(pane, &mut client);
            GetClientRect(pane, &mut rect);
        }
        let edge = if pane == self.tree {
            self.tree_row()
        } else {
            self.list_row()
        };
        // The list view scrolls sideways.
        let sideways = pane == self.list && self.view.get() == View::List;
        let (position, end, scroll) = if sideways {
            (client.x, rect.right, WM_HSCROLL)
        } else {
            (client.y, rect.bottom, WM_VSCROLL)
        };
        let direction = if position < edge {
            Some(SB_LINEUP)
        } else if position > end - edge {
            Some(SB_LINEDOWN)
        } else {
            None
        };
        let due = |since: Option<Instant>, wait: u64| {
            since.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(wait))
        };
        if let Some(direction) = direction
            && due(self.drop_scrolled.get(), 100)
        {
            self.drop_scrolled.set(Some(now));
            self.drop_image.show(false);
            send(pane, scroll, direction as usize, 0);
            unsafe { UpdateWindow(pane) };
            self.drop_image.show(true);
        }

        let item = if highlight.0 == self.tree {
            highlight.1
        } else {
            0
        };
        let (hovered, since) = self.drop_hover.get();
        if item != hovered {
            self.drop_hover.set((item, Some(now)));
        } else if item != 0 && since.is_some() && due(since, 1000) {
            self.drop_hover.set((item, None));
            if !tree_is_open(self.tree, item) {
                self.drop_image.show(false);
                send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, item);
                unsafe { UpdateWindow(self.tree) };
                self.drop_image.show(true);
            }
        }
    }

    /// Whether folders that are dropped at `point` are pinned to Quick access, as in Explorer: on
    /// Home, or between the links. Returns what to highlight then.
    fn pin_place(&self, pane: HWND, point: POINT) -> Option<(HWND, isize)> {
        if pane != self.tree || !self.options.get().quick_access {
            return None;
        }
        let item = self.tree_item_at(self.tree, point);
        match self.target_of(item)? {
            Target::Home => Some((self.tree, item)),
            Target::Quick(_) => {
                let mut client = point;
                unsafe { ScreenToClient(self.tree, &mut client) };
                let row = tree_item_rect(self.tree, item, false)?;
                fs_model::is_between_rows(client.y - row.top, row.bottom - row.top)
                    .then_some((null_mut(), -1))
            }
            _ => None,
        }
    }

    /// Whether what is being dragged can be pinned: folders and computers, not all of them pinned
    /// already.
    fn can_pin_dropped(&self) -> bool {
        let links = self.quick_links.borrow();
        let is_pinned = |path: &PathBuf| {
            let mut pinned = links.iter().filter(|link| link.pinned);
            pinned.any(|link| recycle::same_path(&link.path, path))
        };
        let files = self.drop_files.borrow();
        if files.iter().all(is_pinned) {
            return false;
        }
        if self.drop_folders.get().is_none() {
            // Not sooner, as this can take a moment for many items.
            let only_folders = unsafe { dnd::has_only_folders(self.drop_data.get()) };
            self.drop_folders.set(Some(only_folders));
        }
        self.drop_folders.get() == Some(true)
    }

    /// Shows where a pinned folder will be: Windows adds it after the others.
    fn set_pin_mark(&self, show: bool) {
        if self.pin_mark.replace(show) == show {
            return;
        }
        let pinned = (self.quick_links.borrow().iter()).rposition(|link| link.pinned);
        let last = pinned.map_or(0, |index| self.root(index as isize));
        self.drop_image.show(false);
        let item = if show { last } else { 0 };
        send(self.tree, TVM_SETINSERTMARK, 1, item);
        unsafe { UpdateWindow(self.tree) };
        self.drop_image.show(true);
    }

    /// Where the dragged files would go at `point`, and whether they'd be copied or moved.
    fn drop_plan(
        &self,
        pane: HWND,
        keys: u32,
        point: POINT,
        allowed: DROPEFFECT,
    ) -> (Option<PathBuf>, DropAction, (HWND, isize)) {
        if let Some(highlight) = self.pin_place(pane, point) {
            let can = allowed & DROPEFFECT_LINK != 0 && self.can_pin_dropped();
            return match can {
                true => (None, DropAction::Pin, highlight),
                false => (None, DropAction::None, (null_mut(), -1)),
            };
        }
        let (folder, highlight) = self.drop_folder_at(pane, point);
        let keys = fs_model::DropKeys {
            ctrl: keys & dnd::MK_CONTROL != 0,
            shift: keys & dnd::MK_SHIFT != 0,
            alt: keys & dnd::MK_ALT != 0,
        };
        let mut action = folder.as_deref().map_or(DropAction::None, |folder| {
            fs_model::drop_action(&self.drop_files.borrow(), folder, keys)
        });
        // Some apps' items can only be copied: then a plain drag copies.
        if action == DropAction::Move && allowed & DROPEFFECT_MOVE == 0 && !keys.shift {
            action = DropAction::Copy;
        }
        let effect = drop_effect(action);
        if effect & allowed == 0 {
            action = DropAction::None;
        }
        if action == DropAction::None
            && self.drop_right.get()
            && let Some(folder) = &folder
        {
            // The menu can still have something, such as a copy beside the item itself.
            let choices = fs_model::drop_choices(&self.drop_files.borrow(), folder);
            if choices.copy && allowed & DROPEFFECT_COPY != 0 {
                action = DropAction::Copy;
            } else if choices.link && allowed & DROPEFFECT_LINK != 0 {
                action = DropAction::Link;
            }
        }
        let highlight = if action == DropAction::None {
            (null_mut(), -1)
        } else {
            highlight
        };
        (folder, action, highlight)
    }

    /// The menu of a drop with the right mouse button. `usual` is what the left one would have done.
    fn pick_drop_action(
        &self,
        folder: &Path,
        usual: DropAction,
        allowed: DROPEFFECT,
        place: POINT,
    ) -> DropAction {
        let choices = fs_model::drop_choices(&self.drop_files.borrow(), folder);
        let items = [
            (DropAction::Copy, w!("&Copy here"), choices.copy),
            (DropAction::Move, w!("&Move here"), choices.cut),
            (DropAction::Link, w!("Create &shortcuts here"), choices.link),
        ];
        unsafe {
            let menu = CreatePopupMenu();
            for (id, (action, text, can)) in (1..).zip(items) {
                // As for a computer, which can only have a shortcut.
                if allowed & drop_effect(action) == 0 {
                    continue;
                }
                let state = if can { MF_ENABLED } else { MF_GRAYED };
                AppendMenuW(menu, MF_STRING | state, id, text);
                if action == usual {
                    SetMenuDefaultItem(menu, id as u32, 0);
                }
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, items.len() + 1, w!("Cancel"));
            // The items can come from another program, whose window is in front then.
            SetForegroundWindow(self.main);
            let how = TPM_RETURNCMD | TPM_RIGHTBUTTON;
            let picked = TrackPopupMenu(menu, how, place.x, place.y, 0, self.main, null());
            DestroyMenu(menu);
            let picked = usize::try_from(picked - 1).ok();
            (picked.and_then(|index| items.get(index))).map_or(DropAction::None, |item| item.0)
        }
    }

    /// Puts "Move to Documents" or "Copy to Documents" under the drag picture, as Explorer
    /// does. It is set again on every move of the mouse, as in Microsoft's own sample:
    /// the shell can drop the text (after the drag has been over other windows, say), and
    /// setting it once on the way back in doesn't always bring it back.
    fn set_drop_text(&self, action: DropAction, folder: Option<&Path>) {
        let folder = folder.map(Path::to_path_buf).unwrap_or_default();
        let key = (action, folder);
        let changed = *self.drop_text.borrow() != key;
        let (image, message) = match action {
            DropAction::Copy => (dnd::DROPIMAGE_COPY, "Copy to %1"),
            DropAction::Move => (dnd::DROPIMAGE_MOVE, "Move to %1"),
            DropAction::Link => (dnd::DROPIMAGE_LINK, "Create link in %1"),
            DropAction::Pin => (dnd::DROPIMAGE_LINK, "Pin to Quick access"),
            DropAction::None => (dnd::DROPIMAGE_NONE, ""),
        };
        if changed {
            let insert = if matches!(action, DropAction::None | DropAction::Pin) {
                String::new()
            } else {
                display_name(&key.1)
            };
            *self.drop_insert.borrow_mut() = insert;
            *self.drop_text.borrow_mut() = key;
        }
        let insert = self.drop_insert.borrow();
        dnd::set_drop_description(self.drop_data.get(), image, message, &insert, changed);
    }

    /// Takes the text off the drag picture when it leaves us, for the next window to set.
    fn clear_drop_text(&self) {
        dnd::set_drop_description(self.drop_data.get(), dnd::DROPIMAGE_INVALID, "", "", true);
        self.drop_data.set(null_mut());
        *self.drop_text.borrow_mut() = (DropAction::None, PathBuf::new());
    }

    fn drop_event(&self, pane: HWND, event: DropEvent) -> DROPEFFECT {
        match event {
            DropEvent::Enter {
                data,
                keys,
                point,
                allowed,
            } => {
                *self.drop_files.borrow_mut() = unsafe { dnd::dropped_items(data) };
                self.drop_folders.set(None);
                self.drop_hover.set((0, None));
                self.drop_data.set(data);
                self.drop_right.set(keys & dnd::MK_RBUTTON != 0);
                // Unset, so the first text is always sent.
                *self.drop_text.borrow_mut() = (DropAction::None, PathBuf::from("?"));
                let (folder, action, highlight) = self.drop_plan(pane, keys, point, allowed);
                let effect = drop_effect(action);
                self.set_drop_text(action, folder.as_deref());
                self.drop_image.enter(pane, data, point, effect);
                self.set_pin_mark(action == DropAction::Pin);
                // Only once the helper has the picture: highlighting hides and re-shows the
                // picture (IDropTargetHelper::Show), and doing that before DragEnter left it
                // without its text when a drag came back into the window over a folder.
                self.set_drop_highlight(highlight);
                effect
            }
            DropEvent::Over {
                keys,
                point,
                allowed,
            } => {
                let (folder, action, highlight) = self.drop_plan(pane, keys, point, allowed);
                self.set_drop_text(action, folder.as_deref());
                self.set_drop_highlight(highlight);
                self.set_pin_mark(action == DropAction::Pin);
                self.drag_assist(pane, point, self.drop_folder_at(pane, point).1);
                let effect = drop_effect(action);
                self.drop_image.over(point, effect);
                effect
            }
            DropEvent::Leave => {
                self.set_drop_highlight((null_mut(), -1));
                self.set_pin_mark(false);
                self.clear_drop_text();
                self.drop_image.leave();
                self.drop_files.borrow_mut().clear();
                DROPEFFECT_NONE
            }
            DropEvent::Drop {
                data,
                keys,
                point,
                allowed,
            } => {
                let (folder, mut action, _) = self.drop_plan(pane, keys, point, allowed);
                self.set_drop_highlight((null_mut(), -1));
                self.set_pin_mark(false);
                self.clear_drop_text();
                self.drop_image.drop(data, point, drop_effect(action));
                if self.drop_right.replace(false)
                    && action != DropAction::None
                    && let Some(folder) = &folder
                {
                    // `drop_files` keeps the list as it is while this is open.
                    action = self.pick_drop_action(folder, action, allowed, point);
                }
                let files = std::mem::take(&mut *self.drop_files.borrow_mut());
                match (folder, action) {
                    (Some(folder), DropAction::Copy) => {
                        self.transfer(files, &folder, false);
                        DROPEFFECT_COPY
                    }
                    (Some(folder), DropAction::Move) => {
                        self.transfer(files, &folder, true);
                        // The move is done here, so the app the files came from must not
                        // delete them itself (an "optimised move").
                        DROPEFFECT_NONE
                    }
                    (Some(folder), DropAction::Link) => {
                        self.create_shortcuts(&files, Some(&folder));
                        DROPEFFECT_LINK
                    }
                    (_, DropAction::Pin) => {
                        self.change_pins((Pins::Folders, PinChoice::Pin(files)));
                        DROPEFFECT_LINK
                    }
                    _ => DROPEFFECT_NONE,
                }
            }
        }
    }

    // ---- Messages ----

    fn on_notify(&self, hdr: *const NMHDR) -> Option<isize> {
        let (from, code) = unsafe { ((*hdr).idFrom, (*hdr).code) };
        match (from, code) {
            (ID_TREE, TVN_ITEMEXPANDINGW) => {
                let nm = unsafe { &*(hdr as *const NMTREEVIEWW) };
                if nm.action & TVE_EXPAND != 0 {
                    self.fill_branch(nm.itemNew.hItem);
                }
                Some(0)
            }
            (ID_TREE, TVN_ITEMEXPANDEDW) => {
                self.rows_changed();
                Some(0)
            }
            (ID_TREE, TVN_DELETEITEMW) => {
                let nm = unsafe { &*(hdr as *const NMTREEVIEWW) };
                if nm.itemOld.hItem == self.marked_item.get() {
                    self.marked_item.set(0);
                }
                Some(0)
            }
            (ID_TREE, NM_CUSTOMDRAW) => {
                let draw = unsafe { &*(hdr as *const NMTVCUSTOMDRAW) };
                Some(match draw.nmcd.dwDrawStage {
                    CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as isize,
                    CDDS_ITEMPREPAINT if matches!(draw.nmcd.lItemlParam, LINE_LINK | TREE_LINE) => {
                        self.paint_line(draw);
                        CDRF_SKIPDEFAULT as isize
                    }
                    CDDS_ITEMPREPAINT => CDRF_NOTIFYPOSTPAINT as isize,
                    CDDS_ITEMPOSTPAINT => {
                        self.paint_badge(draw);
                        self.paint_pin(draw);
                        0
                    }
                    _ => 0,
                })
            }
            // One click opens a link. It is posted, for when the tree is done with the click. What
            // is in This PC opens as it is selected.
            (ID_TREE, NM_CLICK | NM_RETURN) => {
                let item = if code == NM_RETURN {
                    self.caret()
                } else {
                    let mut hit: TVHITTESTINFO = unsafe { std::mem::zeroed() };
                    unsafe {
                        GetCursorPos(&mut hit.pt);
                        ScreenToClient(self.tree, &mut hit.pt);
                    }
                    let item = send(self.tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize);
                    if hit.flags & TVHT_ONITEMBUTTON != 0 {
                        // It only opens or closes the branch.
                        return Some(0);
                    }
                    item
                };
                let link = match self.target_of(item) {
                    Some(Target::Quick(index)) => Some(index),
                    Some(Target::Cloud(index)) => Some((CLOUD_LINK - index as isize) as usize),
                    Some(Target::Tree(item)) if self.is_under_line(item) => {
                        // Being selected already, the folder being searched has to be gone back
                        // to here.
                        if code == NM_CLICK && self.searching() && item == self.caret() {
                            let close = CMD_CLOSE_SEARCH as usize;
                            unsafe { PostMessageW(self.main, WM_COMMAND, close, 0) };
                            return Some(0);
                        }
                        // The arrow keys came to it, but it couldn't be opened: tries again.
                        let shown =
                            recycle::same_path(&self.current.borrow(), &self.item_path(item));
                        if item == self.caret() && !shown {
                            let again = AGAIN_LINK as usize;
                            unsafe { PostMessageW(self.main, WM_QUICK_OPEN, again, 0) };
                            return Some((code == NM_RETURN) as isize);
                        }
                        return (code == NM_CLICK).then_some(0);
                    }
                    Some(Target::Tree(_)) => Some(BRANCH_LINK as usize),
                    Some(_) => Some(HOME_LINK as usize),
                    None => None,
                };
                if let Some(link) = link {
                    unsafe { PostMessageW(self.main, WM_QUICK_OPEN, link, 0) };
                }
                // For Enter, 1 stops the beep.
                Some((code == NM_RETURN) as isize)
            }
            // Highlighting the row under the mouse also gives it a hand cursor, as if it were
            // a link. Explorer keeps the arrow. (A name being edited has its own cursor.)
            (ID_TREE, NM_SETCURSOR) => {
                if self.naming_in_tree() {
                    return Some(0);
                }
                unsafe { SetCursor(LoadCursorW(null_mut(), IDC_ARROW)) };
                Some(1)
            }
            // A tree with nothing selected selects its first visible item when it gets the
            // keyboard, which would show that folder. Refuse it: only clicks, keys and the
            // app itself select.
            (ID_TREE, TVN_SELCHANGINGW) => {
                let nm = unsafe { &*(hdr as *const NMTREEVIEWW) };
                let unasked = nm.itemOld.hItem == 0
                    && !matches!(nm.action, TVC_BYMOUSE | TVC_BYKEYBOARD)
                    && !self.selecting.get();
                Some((unasked || self.passes_line(nm)) as isize)
            }
            (ID_TREE, TVN_SELCHANGEDW) => {
                let nm = unsafe { &*(hdr as *const NMTREEVIEWW) };
                // What is above This PC only opens with a click or Enter.
                if self.quiet_select.get() || !self.is_under_line(nm.itemNew.hItem) {
                    return Some(0);
                }
                let path = self.item_path(nm.itemNew.hItem);
                if !self.can_open(&path) {
                    // The arrow keys have to get past it.
                    if nm.action != TVC_BYKEYBOARD {
                        let quiet = self.quiet_select.replace(true);
                        self.select_item(nm.itemOld.hItem);
                        self.quiet_select.set(quiet);
                    }
                    return Some(0);
                }
                self.record_history(&path);
                self.show_folder(path);
                self.update_buttons();
                Some(0)
            }
            // What the list says when it has no items.
            (ID_LIST, LVN_GETEMPTYMARKUP) => {
                let nm = unsafe { &mut *(hdr as *mut NMLVEMPTYMARKUP) };
                let text = match &*self.search.borrow() {
                    Some(search) if search.stopped => {
                        "The search was stopped before it found anything."
                    }
                    Some(search) if search.running.is_none() => "No items match your search.",
                    None if self.at_home() && self.files_read.get() => {
                        if self.shows_favourites() {
                            "Files you add to Favourites will be listed here."
                        } else {
                            "Files you open will be listed here."
                        }
                    }
                    None if self.showing_network() && !self.is_looking() => "This folder is empty.",
                    _ => return Some(0),
                };
                nm.dwFlags = EMF_CENTERED;
                let size = nm.szMarkup.len() as i32;
                unsafe { write_text(nm.szMarkup.as_mut_ptr(), size, text) };
                Some(1)
            }
            (ID_TREE, TVN_KEYDOWN) | (ID_LIST, LVN_KEYDOWN) => {
                // NMTVKEYDOWN and NMLVKEYDOWN have the same layout.
                let key = unsafe { (*(hdr as *const NMLVKEYDOWN)).wVKey };
                match key {
                    VK_BACK => self.go_up(),
                    VK_F5 => {
                        if from == ID_TREE {
                            self.read_quick_links();
                        }
                        self.reload();
                    }
                    VK_F2 | VK_DELETE => {
                        let target = match from {
                            ID_TREE => self.target_of(self.caret()),
                            _ => Some(self.list_target()),
                        };
                        if let Some(target) = target {
                            if key == VK_F2 {
                                self.start_rename(target);
                            } else if self.can_delete(target) {
                                self.delete(target);
                            }
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            (ID_LIST, LVN_GETDISPINFOW) => {
                let nm = unsafe { &mut *(hdr as *mut NMLVDISPINFOW) };
                self.cell(&mut nm.item);
                Some(0)
            }
            (ID_LIST, NM_CUSTOMDRAW) => {
                let list_draw = unsafe { &mut *(hdr as *mut NMLVCUSTOMDRAW) };
                let draw = &list_draw.nmcd;
                let view = self.view.get();
                let index = draw.dwItemSpec as i32;
                if draw.dwDrawStage == CDDS_PREPAINT
                    && view == View::Content
                    && self.content_width().is_some()
                {
                    // A scroll bar can go without the list telling anyone. Not now, as the
                    // list is in the middle of drawing.
                    unsafe { PostMessageW(self.main, WM_FIT_CONTENT, 0, 0) };
                }
                if list_draw.dwItemType == LVCDI_GROUP {
                    // A group's heading. The number is the group's.
                    let before = matches!(draw.dwDrawStage, CDDS_PREPAINT | CDDS_ITEMPREPAINT);
                    if before {
                        self.paint_group_heading(list_draw);
                        return Some(CDRF_SKIPDEFAULT as isize);
                    }
                    return Some(CDRF_DODEFAULT as isize);
                }
                let pictures = view.picture_size().is_some();
                let colors = self.options.get().explorer.color;
                let columns = self.columns();
                // Whether any of the cells are ours to draw.
                let cells = view == View::Details
                    && (columns.contains(Column::Status) || columns.contains(Column::PercentFull));
                Some(match draw.dwDrawStage {
                    CDDS_PREPAINT if self.groups.in_columns() => {
                        CDRF_NOTIFYPOSTPAINT | if colors { CDRF_NOTIFYITEMDRAW } else { 0 }
                    }
                    CDDS_POSTPAINT if self.groups.in_columns() => {
                        self.paint_column_headings(draw.hdc);
                        CDRF_DODEFAULT
                    }
                    CDDS_PREPAINT if pictures || colors || cells => CDRF_NOTIFYITEMDRAW,
                    CDDS_ITEMPREPAINT if matches!(view, View::Tiles | View::Content) => {
                        self.paint_item(draw);
                        CDRF_SKIPDEFAULT
                    }
                    CDDS_ITEMPREPAINT => {
                        let entries = self.entries.borrow();
                        let entry = entries.get(index as usize);
                        let color = entry.and_then(|entry| self.name_color(entry));
                        if let Some(color) = color {
                            list_draw.clrText = color;
                        }
                        if cells || color.is_some() && view == View::Details {
                            CDRF_NOTIFYSUBITEMDRAW
                        } else if pictures {
                            CDRF_NOTIFYPOSTPAINT
                        } else {
                            CDRF_DODEFAULT
                        }
                    }
                    CDDS_SUBITEMPREPAINT
                        if columns.at(list_draw.iSubItem) == Some(Column::Status) =>
                    {
                        self.paint_status(draw.hdc, index, &draw.rc);
                        CDRF_SKIPDEFAULT
                    }
                    CDDS_SUBITEMPREPAINT
                        if columns.at(list_draw.iSubItem) == Some(Column::PercentFull) =>
                    {
                        self.paint_percent_full(draw.hdc, index, &draw.rc);
                        CDRF_SKIPDEFAULT
                    }
                    // Only the name has the color, which would go on to the other columns.
                    CDDS_SUBITEMPREPAINT => {
                        let entries = self.entries.borrow();
                        let entry = entries.get(index as usize);
                        let colored = entry.is_some_and(|entry| self.name_color(entry).is_some());
                        if colored && list_draw.iSubItem != 0 {
                            list_draw.clrText = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
                        }
                        CDRF_DODEFAULT
                    }
                    CDDS_ITEMPOSTPAINT => {
                        self.paint_picture(draw.hdc, index, self.item_rect(index, LVIR_ICON));
                        CDRF_DODEFAULT
                    }
                    _ => CDRF_DODEFAULT,
                } as isize)
            }
            (ID_NOTICE | ID_NOTICE_CLOSE, NM_CUSTOMDRAW) => {
                let draw = unsafe { &*(hdr as *const NMCUSTOMDRAW) };
                if draw.dwDrawStage != CDDS_PREPAINT {
                    // It isn't drawn at all if this is skipped before that.
                    return Some(CDRF_DODEFAULT as isize);
                }
                self.paint_notice(draw);
                Some(CDRF_SKIPDEFAULT as isize)
            }
            (_, TBN_DROPDOWN) => {
                match unsafe { (*(hdr as *const NMTOOLBARW)).iItem } {
                    CMD_VIEW => self.view_menu(),
                    CMD_MORE => self.more_menu(),
                    CMD_NEW => self.show_new_menu(),
                    CMD_SEARCH_OPTIONS => self.search_options_menu(),
                    _ => self.sort_menu(),
                }
                Some(TBDDRET_DEFAULT as isize)
            }
            (_, NM_CUSTOMDRAW)
                if [self.command_bar, self.details_bar].contains(&unsafe { (*hdr).hwndFrom }) =>
            {
                let draw = unsafe { &(*(hdr as *const NMTBCUSTOMDRAW)).nmcd };
                let button = match draw.dwItemSpec as i32 {
                    CMD_NEW => Some((w!("\u{ECC8}"), NEW_TEXT)),
                    CMD_SORT => Some((w!("\u{E8CB}"), SORT_TEXT)),
                    CMD_VIEW => Some((w!("\u{E8FD}"), VIEW_TEXT)),
                    CMD_SEARCH_OPTIONS => Some((w!("\u{E721}"), SEARCH_OPTIONS_TEXT)),
                    CMD_CLOSE_SEARCH => Some((w!("\u{E711}"), CLOSE_SEARCH_TEXT)),
                    // Its icon is drawn apart.
                    CMD_DETAILS => Some((w!(""), DETAILS_TEXT)),
                    _ => None,
                };
                Some(match (draw.dwDrawStage, button) {
                    (CDDS_PREPAINT, _) => CDRF_NOTIFYITEMDRAW,
                    (CDDS_ITEMPREPAINT, Some(_)) => CDRF_NOTIFYPOSTPAINT,
                    (CDDS_ITEMPOSTPAINT, Some((glyph, text))) => {
                        self.paint_word_button(draw, glyph, text);
                        CDRF_DODEFAULT
                    }
                    _ => CDRF_DODEFAULT,
                } as isize)
            }
            (_, TTN_GETDISPINFOW) => {
                // Tooltips for the buttons, which are identified by command.
                let nm = unsafe { &mut *(hdr as *mut NMTTDISPINFOW) };
                let tip = match from as i32 {
                    CMD_BACK => w!("Back (Alt+Left Arrow)"),
                    CMD_FORWARD => w!("Forward (Alt+Right Arrow)"),
                    CMD_UP => w!("Up to parent folder (Alt+Up Arrow)"),
                    CMD_REFRESH => w!("Refresh (F5)"),
                    CMD_CUT => w!("Cut (Ctrl+X)"),
                    CMD_COPY => w!("Copy (Ctrl+C)"),
                    CMD_PASTE => w!("Paste (Ctrl+V)"),
                    CMD_RENAME => w!("Rename (F2)"),
                    CMD_DELETE => w!("Delete (Delete)"),
                    CMD_MORE => w!("See more"),
                    CMD_DETAILS => w!("Show or hide the details pane (Alt+Shift+P)"),
                    _ => return None,
                };
                nm.lpszText = tip as *mut u16;
                Some(0)
            }
            // Renaming in place: Windows shows an edit box over the name.
            (ID_TREE, TVN_BEGINLABELEDITW) => {
                let nm = unsafe { &*(hdr as *const NMTVDISPINFOW) };
                let target = self.target_of(nm.item.hItem);
                // Links can't be renamed here; returning 1 cancels the edit.
                let Some(target) = target.filter(|&target| self.can_rename(target)) else {
                    return Some(1);
                };
                if let Some(root) = self.drive_root(target) {
                    name_drive_only(send(self.tree, TVM_GETEDITCONTROL, 0, 0) as HWND, &root);
                }
                Some(0)
            }
            (ID_TREE, TVN_ENDLABELEDITW) => {
                let nm = unsafe { &*(hdr as *const NMTVDISPINFOW) };
                if !nm.item.pszText.is_null() {
                    let typed = unsafe { from_wide_ptr(nm.item.pszText) };
                    let path = self.item_path(nm.item.hItem);
                    self.rename(&path, &typed, true);
                }
                // The tree's text is updated by `after_rename` if the rename happened.
                Some(0)
            }
            (ID_LIST, LVN_BEGINLABELEDITW) => {
                let nm = unsafe { &*(hdr as *const NMLVDISPINFOW) };
                if !self.can_rename(Target::Item(nm.item.iItem)) {
                    return Some(1);
                }
                if let Some(root) = self.target_path(Target::Item(nm.item.iItem))
                    && fs_model::is_drive_root(&root.to_string_lossy())
                {
                    let edit = send(self.list, LVM_GETEDITCONTROL, 0, 0) as HWND;
                    self.place_rename_box(edit, nm.item.iItem);
                    name_drive_only(edit, &root.to_string_lossy());
                    return Some(0);
                }
                // Select the name without its extension, as Explorer does.
                let stem = self.entries.borrow().get(nm.item.iItem as usize).map(|e| {
                    match self.hides_extension(e) {
                        true => -1, // all of it
                        false => fs_model::name_stem_len(e.file_name(), e.is_dir) as isize,
                    }
                });
                let Some(stem) = stem else { return Some(1) };
                let edit = send(self.list, LVM_GETEDITCONTROL, 0, 0) as HWND;
                if !edit.is_null() {
                    // First, as the box scrolls to what is selected.
                    self.place_rename_box(edit, nm.item.iItem);
                    send(edit, EM_SETSEL, 0, stem);
                }
                Some(0)
            }
            (ID_LIST, LVN_ENDLABELEDITW) => {
                let nm = unsafe { &*(hdr as *const NMLVDISPINFOW) };
                if !nm.item.pszText.is_null() {
                    let typed = unsafe { from_wide_ptr(nm.item.pszText) };
                    let entry = self.entries.borrow().get(nm.item.iItem as usize).map(|e| {
                        let typed = match self.hides_extension(e) {
                            true => fs_model::with_hidden_extension(&typed, e),
                            false => typed,
                        };
                        (e.name.clone(), typed, e.is_dir)
                    });
                    if let Some((name, typed, is_dir)) = entry {
                        let path = self.current.borrow().join(name);
                        self.rename(&path, &typed, is_dir);
                    }
                }
                // The list has no text of its own (virtual mode): it is re-read instead.
                Some(0)
            }
            (ID_TILES, NM_CUSTOMDRAW) => {
                let draw = unsafe { &(*(hdr as *const NMLVCUSTOMDRAW)).nmcd };
                Some(match draw.dwDrawStage {
                    CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW,
                    CDDS_ITEMPREPAINT => {
                        self.paint_tile(draw);
                        CDRF_SKIPDEFAULT
                    }
                    _ => CDRF_DODEFAULT,
                } as isize)
            }
            // Their names are drawn by `paint_tile`, but this is what screen readers say.
            (ID_TILES, LVN_GETDISPINFOW) => {
                let item = unsafe { &mut (*(hdr as *mut NMLVDISPINFOW)).item };
                if item.mask & LVIF_TEXT != 0
                    && let Some(link) = self.quick_links.borrow().get(item.iItem as usize)
                {
                    unsafe { write_text(item.pszText, item.cchTextMax, &link.name) };
                }
                Some(0)
            }
            // Without this the tooltip would only repeat the name.
            (ID_TILES, LVN_GETINFOTIPW) => {
                let tip = unsafe { &*(hdr as *const NMLVGETINFOTIPW) };
                if let Some(link) = self.quick_links.borrow().get(tip.iItem as usize) {
                    let path = link.path.to_string_lossy();
                    unsafe { write_text(tip.pszText, tip.cchTextMax, &path) };
                }
                Some(0)
            }
            (ID_TILES, LVN_ITEMACTIVATE) => {
                let index = unsafe { (*(hdr as *const NMITEMACTIVATE)).iItem };
                if index >= 0 && self.options.get().own_window {
                    self.open_in_new_window(Target::Quick(index as usize));
                } else if index >= 0 {
                    // Posted, for when the list, which this hides, is done with the click.
                    unsafe { PostMessageW(self.main, WM_QUICK_OPEN, index as usize, 0) };
                }
                Some(0)
            }
            (ID_TILES, LVN_KEYDOWN) => {
                if unsafe { (*(hdr as *const NMLVKEYDOWN)).wVKey } == VK_F5 {
                    self.reload();
                }
                Some(0)
            }
            // The two parts of the Home page have one selection between them.
            (ID_TILES, LVN_ITEMCHANGED) => {
                let new = unsafe { (*(hdr as *const NMLISTVIEW)).uNewState };
                if new & LVIS_SELECTED != 0 {
                    self.select_none();
                }
                self.request_status_update();
                Some(0)
            }
            (ID_LIST, LVN_ITEMCHANGED) | (ID_LIST, LVN_ODSTATECHANGED) => {
                if self.at_home()
                    && self.selected_tile().is_some()
                    && send(self.list, LVM_GETSELECTEDCOUNT, 0, 0) > 0
                {
                    self.deselect_tiles();
                }
                self.request_status_update();
                Some(0)
            }
            (ID_LIST, LVN_BEGINDRAG | LVN_BEGINRDRAG) => {
                let nm = unsafe { &*(hdr as *const NMLISTVIEW) };
                self.begin_drag(Target::Item(nm.iItem));
                Some(0)
            }
            (ID_TREE, TVN_BEGINDRAGW | TVN_BEGINRDRAGW) => {
                let nm = unsafe { &*(hdr as *const NMTREEVIEWW) };
                if let Some(target @ Target::Tree(_)) = self.target_of(nm.itemNew.hItem) {
                    self.begin_drag(target);
                }
                Some(0)
            }
            (ID_LIST, LVN_COLUMNCLICK) => {
                let nm = unsafe { &*(hdr as *const NMLISTVIEW) };
                self.sort_by_column(nm.iSubItem);
                Some(0)
            }
            (ID_LIST, LVN_ITEMACTIVATE) => {
                let nm = unsafe { &*(hdr as *const NMITEMACTIVATE) };
                self.activate(nm.iItem);
                Some(0)
            }
            _ => None,
        }
    }

    fn handle(&self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let x = (lparam & 0xFFFF) as i16 as i32;
        match msg {
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                let place = unsafe { *(lparam as *const RECT) };
                self.rescale((wparam & 0xFFFF) as f32 / 96.0, place);
            }
            WM_INITMENUPOPUP | WM_MEASUREITEM | WM_DRAWITEM | WM_MENUCHAR | WM_MENUSELECT
            | WM_ENTERIDLE => {
                return self.menu_message(msg, wparam, lparam);
            }
            WM_EXITMENULOOP => grey_icons::stop(),
            WM_ENTERMENULOOP => {
                grey_icons::start();
                // The menu that these were on is gone.
                for picture in self.menu_pictures.take() {
                    unsafe { DeleteObject(picture) };
                }
            }
            WM_NEW_ITEM => self.show_new_item(),
            WM_TAB_SENT => self.show_sent_tabs(),
            WM_COPYDATA => {
                let data = unsafe { &*(lparam as *const COPYDATASTRUCT) };
                return Some(self.take_tab(data).into());
            }
            // All but the strip, which is painted whole.
            WM_ERASEBKGND => {
                let mut rc: RECT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetClientRect(hwnd, &mut rc);
                    rc.top = self.strip_height();
                    FillRect(wparam as HDC, &rc, GetSysColorBrush(COLOR_WINDOW));
                }
                return Some(1);
            }
            WM_CLASSIC_MADE => {
                let path = unsafe { Box::from_raw(lparam as *mut PathBuf) };
                *self.new_item.borrow_mut() = Some((*path, true));
                self.show_new_item();
            }
            // A window doesn't look inactive while one of its menus is open.
            WM_NCACTIVATE if wparam == 0 && self.classic_menu_open.get() => {
                return Some(unsafe { DefWindowProcW(hwnd, msg, 1, lparam) });
            }
            WM_OPTIONS_PICKED => {
                if let Some(saved) = options::save_searching(wparam as isize, lparam) {
                    if !saved {
                        let text = w!("The search options couldn't be saved.");
                        let title = w!("RS File Explorer");
                        unsafe { MessageBoxW(hwnd, text, title, MB_OK | MB_ICONERROR) };
                    }
                    if self.searching() {
                        self.reload();
                    }
                    return Some(0);
                }
                // The other options are saved with them.
                self.save_column_widths();
                self.change_options(self.options.get().with_picked(wparam as isize, lparam));
            }
            WM_CLEAR_HISTORY => {
                quick::clear_history();
                unsafe { SetTimer(hwnd, TIMER_QUICK_CHANGED, FOLDER_CHANGED_DELAY, None) };
            }
            WM_FOLDER_VIEWS => return Some(self.set_folder_views(wparam).into()),
            WM_UPDATE_STATUS => self.update_status(),
            WM_COLUMNS_DRAGGED => self.columns_dragged(),
            WM_FIT_CONTENT => self.fit_content(),
            WM_PICTURES_READY => self.show_pictures(),
            WM_CLOUD_STATUS => self.show_statuses(),
            WM_DRIVE_READ => {
                let drive = unsafe { Box::from_raw(lparam as *mut Drive) };
                self.drives_read.borrow_mut().push(*drive);
                // Several answer at about the same time.
                unsafe { SetTimer(hwnd, TIMER_DRIVES_READ, 30, None) };
            }
            WM_NETWORK_READ => unsafe {
                // Several are found at about the same time.
                SetTimer(hwnd, TIMER_NETWORK, 30, None);
            },
            WM_SHARING_CHANGED if wparam != 0 => {
                self.sharing_error.set(wparam as u32);
                unsafe { SetTimer(hwnd, TIMER_SHARING, 1, None) };
            }
            WM_TIMER if wparam == TIMER_LOOK_NETWORK => self.look_again_for_neighbours(),
            WM_SHARING_CHANGED => self.look_for_neighbours(),
            WM_KEEP_FAILED => unsafe {
                SetTimer(hwnd, TIMER_KEEP_FAILED, 50, None);
            },
            // Windows tells every window of volumes, without being asked to.
            WM_DEVICECHANGE
                if matches!(wparam as u32, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE)
                    && lparam != 0
                    && unsafe { (*(lparam as *const DEV_BROADCAST_HDR)).dbch_devicetype }
                        == DBT_DEVTYP_VOLUME =>
            unsafe {
                SetTimer(hwnd, TIMER_DRIVES_CHANGED, DRIVES_CHANGED_DELAY, None);
            },
            WM_TIMER if wparam == TIMER_CLOUD_CHANGED => self.check_shown_folder(),
            // Back from another app, which may have saved a file. That doesn't change its folder,
            // so `check_shown_folder` can't tell.
            // Windows gives the focus to the window itself when it is used again, and `WM_SETFOCUS` gives
            // it back to the pane that had it.
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                    let focus = unsafe { GetFocus() };
                    if [self.list, self.tiles, self.tree].contains(&focus) {
                        self.was_focused.set(focus);
                    }
                }
                return None;
            }
            WM_ACTIVATEAPP if wparam != 0 => {
                self.check_folders();
                if self.showing_drives() {
                    self.read_drives();
                }
                // Network discovery may have been turned on or off.
                self.look_again_for_neighbours();
                if self.in_cloud.get() {
                    self.folder_event(true);
                }
                if self.files_stale.get() {
                    self.read_quick_links();
                }
            }
            WM_TIMER if wparam == TIMER_TREE_STATES => {
                if unsafe { IsIconic(hwnd) } == 0 {
                    self.refresh_statuses();
                }
            }
            WM_TIMER if wparam == TIMER_SYNCING => {
                unsafe { KillTimer(hwnd, TIMER_SYNCING) };
                self.refresh_statuses();
            }
            WM_QUICK_OPEN if wparam as isize == HOME_LINK => self.go_home(),
            WM_QUICK_OPEN if wparam as isize == BRANCH_LINK => {
                let item = self.caret();
                if let Some(Target::Tree(item)) = self.target_of(item) {
                    self.go_in_panel(&self.item_path(item));
                }
            }
            WM_QUICK_OPEN if wparam as isize == AGAIN_LINK => {
                let item = self.selected_tree_item();
                if item != 0 {
                    self.go_to_in_tree(&self.item_path(item));
                }
            }
            WM_QUICK_OPEN if wparam as isize <= CLOUD_LINK => {
                self.open_cloud((CLOUD_LINK - wparam as isize) as usize)
            }
            WM_QUICK_OPEN => self.open_quick_link(wparam),
            WM_QUICK_READ => unsafe {
                SetTimer(hwnd, TIMER_QUICK_LINKS, 1, None);
            },
            WM_TIMER if wparam == TIMER_QUICK_CHANGED => self.read_quick_links(),
            // The main loop handles this, except while the options are open. They leave the items
            // alone, and what Clear or another choice does should show at once.
            WM_TIMER if wparam == TIMER_QUICK_LINKS && self.options_open.get() => {
                self.show_quick_links()
            }
            // One change to the list comes as several, so wait for the last.
            WM_QUICK_CHANGED => {
                // Away from Home only the menus need the favourites, so while another program is
                // used, don't read them each time that opens a file, but once on coming back.
                let in_use = self.at_home() || !unsafe { GetActiveWindow() }.is_null();
                match quick::change(wparam, lparam) {
                    Some(QuickChange::Files) if !in_use => self.files_stale.set(true),
                    Some(_) => unsafe {
                        SetTimer(hwnd, TIMER_QUICK_CHANGED, FOLDER_CHANGED_DELAY, None);
                    },
                    None => {}
                }
            }
            WM_FILTER_OPEN => self.open_filter(wparam as i32),
            WM_FILTER_TICKED => self.filter_ticked(wparam, lparam != 0),
            WM_FILTER_DAYS => {
                let (first, last) = (wparam as i64, lparam as i64);
                self.filter_days((first <= last).then_some((first, last)));
            }
            // Closing the list makes it ask again, by when it is gone.
            WM_FILTER_DONE => {
                if wparam as HWND == self.filter_popup.get() {
                    self.close_filter();
                }
            }
            WM_PAINT => self.paint(hwnd),
            WM_SETFOCUS => {
                let was = self.was_focused.replace(null_mut());
                let pane = match self.options.get().navigation_pane {
                    _ if unsafe { IsWindowVisible(was) } != 0 => was,
                    true => self.tree,
                    false => self.list,
                };
                unsafe { SetFocus(pane) };
            }
            WM_NOTIFY => return self.on_notify(lparam as *const NMHDR),
            // The address edit box losing the keyboard: back to the clickable path.
            WM_COMMAND if lparam as HWND == self.address => {
                if ((wparam >> 16) & 0xFFFF) as u32 == EN_KILLFOCUS {
                    self.end_address_edit();
                }
                return None;
            }
            WM_COMMAND if lparam as HWND == self.notice => self.notice_menu(),
            WM_COMMAND if lparam as HWND == self.notice_close => {
                self.notice_closed.set(true);
                self.layout();
            }
            WM_COMMAND
                if [self.details.share, self.details.properties].contains(&(lparam as HWND)) =>
            {
                // As with the toolbar, the keyboard goes back to the list.
                unsafe { SetFocus(self.list) };
                if let Some(target) = self.selected_target() {
                    if lparam as HWND == self.details.share {
                        self.share(target);
                    } else {
                        self.show_properties(target);
                    }
                }
            }
            // The cross is there only when there is something to clear.
            WM_COMMAND
                if lparam as HWND == self.search_box && (wparam >> 16) as u32 == EN_CHANGE =>
            {
                self.invalidate_search_box();
            }
            WM_COMMAND => match (wparam & 0xFFFF) as i32 {
                CMD_BACK => self.go_back(),
                CMD_FORWARD => self.go_forward(),
                CMD_UP => self.go_up(),
                CMD_REFRESH => self.reload(),
                CMD_CLOSE_SEARCH => {
                    unsafe { SetFocus(self.list) };
                    self.close_search();
                }
                command @ CMD_CUT..=CMD_DELETE => self.run_command(command),
                CMD_DETAILS => self.toggle_details_pane(),
                _ => return None,
            },
            WM_CONTEXTMENU => {
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                self.context_menu(wparam as HWND, x, y);
            }
            WM_TIMER if wparam == TIMER_WAITING => self.set_waiting(false),
            WM_ACTIVATEAPP => {
                self.set_waiting(false);
                return None;
            }
            // Also for the windows in this one, which ask it first.
            WM_SETCURSOR if self.waiting.get() && (lparam & 0xFFFF) as u32 == HTCLIENT => {
                unsafe { SetCursor(LoadCursorW(null_mut(), IDC_APPSTARTING)) };
                return Some(1);
            }
            WM_SETCURSOR if wparam as HWND == hwnd && (lparam & 0xFFFF) as u32 == HTCLIENT => {
                let mut pt = POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut pt);
                    ScreenToClient(hwnd, &mut pt);
                }
                if self
                    .dragging
                    .get()
                    .or(self.splitter_at(pt.x, pt.y))
                    .is_some()
                {
                    unsafe { SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE)) };
                    return Some(1);
                }
                return None;
            }
            WM_LBUTTONDOWN
                if self
                    .splitter_at(x, ((lparam >> 16) & 0xFFFF) as i16 as i32)
                    .is_some() =>
            {
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                self.dragging.set(self.splitter_at(x, y));
                unsafe { SetCapture(hwnd) };
            }
            WM_MOUSEMOVE if self.dragging.get().is_some() => {
                if let Some(splitter) = self.dragging.get() {
                    self.drag_splitter(splitter, x);
                }
            }
            WM_MOUSEMOVE => {
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                self.crumb_hover_at(x, y);
            }
            WM_MOUSELEAVE => self.crumb_hover_at(-1, -1),
            WM_LBUTTONDOWN if self.in_address_box(x, ((lparam >> 16) & 0xFFFF) as i16 as i32) => {
                self.address_click(x, ((lparam >> 16) & 0xFFFF) as i16 as i32);
            }
            WM_LBUTTONDOWN if self.in_search_frame(x, ((lparam >> 16) & 0xFFFF) as i16 as i32) => {
                self.search_click(x);
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED if self.dragging.get().is_some() => {
                let dragged = self.dragging.take();
                if msg == WM_LBUTTONUP {
                    unsafe { ReleaseCapture() };
                }
                if dragged == Some(Splitter::Details) {
                    self.details_w.set(self.details_width());
                    options::save_details_width(self.details_w.get(), self.scale.get());
                } else {
                    self.split_x.set(self.split());
                    options::save_splitter(self.split_x.get(), self.scale.get());
                }
            }
            // Something else went on the clipboard (here or in another app): cut items are
            // no longer cut, so stop fading them, as Explorer does.
            WM_CLIPBOARDUPDATE => {
                self.update_commands();
                if !self.cut.borrow().is_empty() && unsafe { GetClipboardOwner() } != self.main {
                    self.set_cut(Vec::new());
                }
            }
            WM_TIMER if wparam == TIMER_COLUMNS_RESIZED => {
                unsafe { KillTimer(hwnd, TIMER_COLUMNS_RESIZED) };
                self.save_column_widths();
            }
            WM_TIMER if wparam == TIMER_AFTER_DRAG => {
                unsafe { KillTimer(hwnd, TIMER_AFTER_DRAG) };
                self.after_drag_out();
                self.dragged_out.borrow_mut().clear();
            }
            WM_TIMER if wparam == TIMER_LOOK_AGAIN => {
                let left = self.looks_left.get().saturating_sub(1);
                self.looks_left.set(left);
                if left == 0 {
                    unsafe { KillTimer(hwnd, TIMER_LOOK_AGAIN) };
                }
                self.check_folders();
            }
            WM_PARENT_CHANGED => {
                self.look_again();
                self.branches_event(changed_in(wparam, lparam));
                self.folder_event(false);
            }
            WM_FOLDER_CHANGED => {
                // What changed doesn't matter, as the folder is re-read, but the shell's
                // record of it must be opened and closed to be freed.
                unsafe {
                    let lock = SHChangeNotification_Lock(
                        wparam as HANDLE,
                        lparam as u32,
                        null_mut(),
                        null_mut(),
                    );
                    if !lock.is_null() {
                        SHChangeNotification_Unlock(lock);
                    }
                }
                if self.showing_this_pc() {
                    // Not while it is being searched.
                    if self.showing_drives() {
                        self.read_drives();
                    }
                } else {
                    self.look_again();
                    self.folder_event(true);
                }
            }
            WM_WATCH_BRANCHES => self.watch_branches(),
            WM_BRANCH_CHANGED => {
                self.look_again();
                self.branches_event(changed_in(wparam, lparam));
            }
            // Also sent to the window that saved them, which finds nothing new.
            _ if msg == self.options_message => {
                unsafe { SetTimer(hwnd, TIMER_OPTIONS_CHANGED, 50, None) };
            }
            // Windows is shutting down, and doesn't close the window first.
            WM_ENDSESSION if wparam != 0 => save_place(hwnd),
            WM_DESTROY => unsafe {
                save_place(hwnd);
                self.save_column_widths();
                self.stop_watching();
                stop_watches(self.branch_watches.take());
                let watching = self.quick_watch.replace(0);
                if watching != 0 {
                    SHChangeNotifyDeregister(watching);
                }
                RevokeDragDrop(self.tree);
                RevokeDragDrop(self.list);
                RevokeDragDrop(self.tab_bar.window);
                PostQuitMessage(0)
            },
            _ => return None,
        }
        Some(0)
    }
}

/// Has the details pane's window do something, once there is one.
pub fn with_details(act: &dyn Fn(&DetailsPane)) {
    APP.with(|cell| cell.get().map(|app| act(&app.details)));
}

/// The contents pane, which holds the lists: scrolls the Home page and draws its headings, and
/// passes on what the lists tell their parent.
unsafe extern "system" fn page_proc(
    page: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let with = |act: &dyn Fn(&App)| {
        APP.with(|cell| cell.get().map(act));
        0
    };
    unsafe {
        match msg {
            WM_NOTIFY | WM_COMMAND | WM_CONTEXTMENU => {
                SendMessageW(GetParent(page), msg, wparam, lparam)
            }
            WM_VSCROLL => with(&|app| app.home_scroll_bar((wparam & 0xFFFF) as i32)),
            WM_MOUSEWHEEL => with(&|app| app.home_wheel((wparam >> 16) as i16 as i32)),
            WM_LBUTTONDOWN => {
                with(&|app| app.home_click(lparam as i16 as i32, (lparam >> 16) as i16 as i32))
            }
            WM_MOUSEMOVE => {
                let place = (lparam as i16 as i32, (lparam >> 16) as i16 as i32);
                with(&|app| app.home_hover_at(Some(place)))
            }
            WM_MOUSELEAVE => with(&|app| app.home_hover_at(None)),
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(page, &mut ps);
                with(&|app| app.paint_home_headings(dc));
                EndPaint(page, &ps);
                0
            }
            _ => DefWindowProcW(page, msg, wparam, lparam),
        }
    }
}

/// Used on both lists: while they are on the Home page, which scrolls as one, they leave the mouse
/// wheel to it, it follows the keyboard, and they have no scroll bars of their own.
unsafe extern "system" fn on_page_proc(
    list: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    page: usize,
) -> LRESULT {
    let pass = |wparam| unsafe { DefSubclassProc(list, msg, wparam, lparam) };
    let at_home = || APP.with(|cell| cell.get().is_some_and(App::at_home));
    if !matches!(msg, WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR | WM_NCCALCSIZE) || !at_home() {
        return pass(wparam);
    }
    if msg == WM_NCCALCSIZE {
        // All that is in them fits, but they may think otherwise for a moment while their size
        // changes, and one scroll bar takes room that makes them want the other.
        let bars = (WS_HSCROLL | WS_VSCROLL) as isize;
        unsafe {
            let style = GetWindowLongPtrW(list, GWL_STYLE);
            if style & bars != 0 {
                SetWindowLongPtrW(list, GWL_STYLE, style & !bars);
            }
        }
        return pass(wparam);
    }
    if msg == WM_MOUSEWHEEL {
        return send(page as HWND, msg, wparam, lparam);
    }
    let focused = || APP.with(|cell| cell.get().and_then(|app| app.focused_in(list)));
    let before = focused();
    let key = if msg == WM_KEYDOWN { wparam as u16 } else { 0 };
    let result = match key {
        VK_PRIOR | VK_NEXT => {
            let arrow = if key == VK_PRIOR { VK_UP } else { VK_DOWN };
            let rows = APP.with(|cell| cell.get().map_or(1, |app| app.home_page_rows(list)));
            for _ in 0..rows {
                pass(arrow as usize);
            }
            0
        }
        _ => pass(wparam),
    };
    let after = focused();
    let moves = matches!(
        key,
        VK_PRIOR | VK_NEXT | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END
    );
    if let Some(index) = after
        && (moves || after != before)
    {
        APP.with(|cell| cell.get().map(|app| app.show_on_page(list, index)));
    }
    result
}

/// Watches what the list's headings tell the list, which it doesn't all pass on to us.
unsafe extern "system" fn list_proc(
    list: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    main: usize,
) -> LRESULT {
    let main = main as HWND;
    unsafe {
        if msg == WM_NOTIFY {
            match (*(lparam as *const NMHDR)).code {
                // A heading changed: its width, or only its sort arrow. Comes in a stream
                // while one is being resized.
                HDN_ITEMCHANGEDW | HDN_ITEMCHANGEDA => {
                    SetTimer(main, TIMER_COLUMNS_RESIZED, 300, None);
                }
                HDN_ENDDRAG => {
                    PostMessageW(main, WM_COLUMNS_DRAGGED, 0, 0);
                }
                HDN_DROPDOWN => {
                    let index = (*(lparam as *const NMHEADERW)).iItem;
                    PostMessageW(main, WM_FILTER_OPEN, index as usize, 0);
                }
                _ => {}
            }
        }
        let mut lparam = lparam;
        if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP) {
            let click = APP.with(|cell| {
                let app = cell.get()?;
                if msg == WM_LBUTTONUP {
                    return app.heading_click.take();
                }
                app.press_heading(lparam as i16 as i32, (lparam >> 16) as i16 as i32);
                app.heading_click.get()
            });
            match click {
                Some(HeadingClick::Done) => return 0,
                Some(HeadingClick::Label(x)) => {
                    lparam = (lparam & !0xFFFF) | x as u16 as isize;
                }
                None => {}
            }
        }
        if msg == WM_KEYDOWN
            && APP.with(|cell| {
                let app = cell.get();
                app.is_some_and(|app| app.move_in_columns(wparam as u16))
            })
        {
            return 0;
        }
        // The rows are as wide as the list in the content view, so it never needs to scroll
        // sideways, but it may think so for a moment while its size changes.
        if msg == WM_NCCALCSIZE {
            let content = |app: &App| app.view.get() == View::Content;
            let style = GetWindowLongPtrW(list, GWL_STYLE);
            if style & WS_HSCROLL as isize != 0 && APP.with(|cell| cell.get().is_some_and(content))
            {
                SetWindowLongPtrW(list, GWL_STYLE, style & !(WS_HSCROLL as isize));
            }
        }
        let lift = |start| APP.with(|cell| cell.get().map(|app| app.groups.lift(start)));
        let scrolled = APP.with(|cell| {
            let groups = &cell.get()?.groups;
            (msg == WM_WINDOWPOSCHANGED && groups.in_columns()).then(|| groups.scrolled())
        });
        // Those in which the control can work out how far it can scroll.
        let lifted = matches!(
            msg,
            WM_SIZE | WM_WINDOWPOSCHANGED | WM_SETREDRAW | LVM_SCROLL
        );
        if lifted {
            lift(true);
        }
        // It can draw in the middle of those, and has to draw the items where they are.
        let lifts = APP.with(|cell| {
            let app = cell.get()?;
            (msg == WM_PAINT).then(|| app.groups.set_lifts(0))
        });
        let result = DefSubclassProc(list, msg, wparam, lparam);
        if let Some(lifts) = lifts {
            APP.with(|cell| cell.get().map(|app| app.groups.set_lifts(lifts)));
        }
        if lifted {
            lift(false);
        }
        // The control can scroll to the end when it gets narrower.
        if let Some(left) = scrolled {
            APP.with(|cell| cell.get().map(|app| app.groups.scroll_across(left)));
        }
        // Also sent when a scroll bar comes or goes.
        if msg == WM_SIZE {
            APP.with(|cell| {
                if let Some(app) = cell.get() {
                    app.fit_content();
                    app.fit_files();
                    app.arrange_columns(false);
                }
            });
        }
        result
    }
}

/// Used on the box for typing a new name, in the views where the list would put it in the
/// wrong place: keeps it at `App::rename_box`.
unsafe extern "system" fn rename_box_proc(
    edit: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_WINDOWPOSCHANGING
        && let Some(place) = APP.with(|cell| cell.get().map(|app| app.rename_box.get()))
    {
        let position = unsafe { &mut *(lparam as *mut WINDOWPOS) };
        position.x = place.left;
        position.y = place.top;
        position.cx = place.right - place.left;
        // In the tiles view a long name wraps.
        let lines = send(edit, EM_GETLINECOUNT, 0, 0).max(1) as i32;
        let line_h = APP.with(|cell| cell.get().map_or(0, |app| app.fonts.get().text_h));
        position.cy = place.bottom - place.top + (lines - 1) * line_h;
        position.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
    }
    unsafe { DefSubclassProc(edit, msg, wparam, lparam) }
}

/// Keeps the icons on the toolbars. A toolbar goes back to Windows' own font, which has dots in
/// place of the icons, when it is told that the theme changed. Windows also does that after a
/// change of scaling, once `App::rescale` is done.
unsafe extern "system" fn toolbar_proc(
    toolbar: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(toolbar, msg, wparam, lparam) };
    if msg == WM_THEMECHANGED {
        APP.with(|cell| cell.get().map(App::set_up_toolbars));
    }
    result
}

/// Used on the list's headings while a column's filter is open: they don't hear of the mouse
/// moving away, so the heading that was clicked stays highlighted, as in Explorer.
unsafe extern "system" fn hold_highlight_proc(
    header: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE | WM_MOUSELEAVE => 0,
        _ => unsafe { DefSubclassProc(header, msg, wparam, lparam) },
    }
}

/// Has the strip with the tabs do something, once there is one. False if there is none.
pub fn with_tab_bar(act: &mut dyn FnMut(&TabBar) -> bool) -> bool {
    APP.with(|cell| cell.get().is_some_and(|app| act(&app.tab_bar)))
}

/// What the user did on that strip.
pub fn on_tab_event(event: tab_bar::Event) {
    APP.with(|cell| cell.get().map(|app| app.tab_event(event)));
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if let Some(result) = unsafe { frame_message(hwnd, msg, wparam, lparam) } {
        return result;
    }
    let handled = APP.with(|app| {
        app.get()
            .and_then(|app| app.handle(hwnd, msg, wparam, lparam))
    });
    match handled {
        Some(result) => result,
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The layout of 32-bit pixels, from the top down.
pub fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    info
}

/// Reads a bitmap as 32-bit top-down pixels.
unsafe fn bitmap_pixels(dc: HDC, bitmap: HBITMAP, w: i32, h: i32) -> Vec<u32> {
    let mut pixels = vec![0u32; (w * h) as usize];
    let mut bi = bitmap_info(w, h);
    unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            pixels.as_mut_ptr().cast(),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    pixels
}

/// Adds the icon with an index in the system image lists to `to`, `size` pixels wide and tall
/// and centred in `to`'s images. Returns its index in `to`.
unsafe fn add_system_icon(index: i32, size: i32, to: HIMAGELIST) -> i32 {
    unsafe {
        let (mut tw, mut th) = (0, 0);
        ImageList_GetIconSize(to, &mut tw, &mut th);
        // Windows makes its lists for the scaling of the main monitor. For another, a larger
        // icon is shrunk. Each list is only asked for if it is needed, as Windows loads it.
        let mut lists = SYSTEM_SIZES.into_iter().map(system_icons);
        let large_enough = lists.find(|&(_, w)| w >= size);
        let (from, w) = large_enough.unwrap_or_else(|| system_icons(SHIL_EXTRALARGE));
        let icon = ImageList_GetIcon(from, index, ILD_NORMAL);
        let mut info: ICONINFO = std::mem::zeroed();
        if icon.is_null() || GetIconInfo(icon, &mut info) == 0 || info.hbmColor.is_null() {
            let i = ImageList_ReplaceIcon(to, -1, icon);
            if !icon.is_null() {
                DestroyIcon(icon);
            }
            return i;
        }

        let dc = GetDC(null_mut());
        let mut color = bitmap_pixels(dc, info.hbmColor, w, w);
        let mask = bitmap_pixels(dc, info.hbmMask, w, w);
        ReleaseDC(null_mut(), dc);
        if color.iter().all(|pixel| pixel >> 24 == 0) {
            // An old icon, whose mask says what is see-through.
            for (pixel, mask) in color.iter_mut().zip(mask) {
                if mask & 0xFF_FFFF == 0 {
                    *pixel |= 0xFF00_0000;
                }
            }
        }
        let shrunk = fs_model::shrink_icon(&color, w as usize, size as usize);
        let (color, w) = match shrunk {
            Some(color) => (color, size),
            None => (color, w),
        };

        // New colour image: transparent padding around the icon.
        let top = ((th - w) / 2).max(0);
        let left = ((tw - w) / 2).max(0);
        let (new_color, bits) = create_bitmap(tw, th);
        // New 1-bit mask (rows padded to 16 bits): 1 = transparent.
        let stride = ((tw + 15) / 16 * 2) as usize;
        let mut new_mask = vec![0xFFu8; stride * th as usize];

        if !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits, (tw * th) as usize);
            for y in 0..w.min(th - top) {
                for x in 0..w.min(tw - left) {
                    let pixel = color[(y * w + x) as usize];
                    let (x, y) = ((x + left) as usize, (y + top) as usize);
                    dst[y * tw as usize + x] = pixel;
                    if pixel >> 24 != 0 {
                        new_mask[y * stride + x / 8] &= !(0x80u8 >> (x % 8));
                    }
                }
            }
        }
        let new_mask_bitmap = CreateBitmap(tw, th, 1, 1, new_mask.as_ptr().cast());
        let padded = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: new_mask_bitmap,
            hbmColor: new_color,
        };
        let padded_icon = CreateIconIndirect(&padded);
        let i = ImageList_ReplaceIcon(to, -1, padded_icon);

        DestroyIcon(padded_icon);
        DestroyIcon(icon);
        DeleteObject(new_color);
        DeleteObject(new_mask_bitmap);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
        i
    }
}

/// Loads the embedded app icon at the system's size for `metric` (large or small icon).
unsafe fn load_app_icon(instance: HINSTANCE, metric: SYSTEM_METRICS_INDEX) -> HICON {
    unsafe {
        let size = GetSystemMetrics(metric);
        LoadImageW(instance, 1 as _, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) as HICON
    }
}

/// The current time as a FILETIME (100 ns ticks since 1601), the clock the Recycle Bin uses.
fn filetime_now() -> u64 {
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (since_unix.as_nanos() / 100) as u64 + 116_444_736_000_000_000
}

/// The address bar's parts for a folder: "This PC", whose path is empty, and its drive (by its
/// shell name, "Local Disk (C:)"), or its network share, or Linux and its distribution, then each
/// folder down to it. Home is one part.
fn build_crumbs(path: &Path) -> Vec<Crumb> {
    use std::path::Component;
    if fs_model::is_home(path) {
        return vec![Crumb {
            label: "Home".into(),
            path: path.to_path_buf(),
        }];
    }
    let mut crumbs = Vec::new();
    if let Some((mut so_far, names)) = fs_model::linux_path(path) {
        crumbs.push(Crumb {
            label: "Linux".into(),
            path: so_far.clone(),
        });
        for name in names {
            so_far.push(&name);
            crumbs.push(Crumb {
                label: name,
                path: so_far.clone(),
            });
        }
        return crumbs;
    }
    if let Some(names) = fs_model::network_crumbs(path) {
        let crumb = |(label, path)| Crumb { label, path };
        return names.into_iter().map(crumb).collect();
    }
    let mut so_far = PathBuf::new();
    crumbs.push(Crumb {
        label: "This PC".into(),
        path: so_far.clone(),
    });
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => so_far.push(prefix.as_os_str()),
            Component::RootDir => {
                so_far.push("\\");
                crumbs.push(Crumb {
                    label: display_name(&so_far),
                    path: so_far.clone(),
                });
            }
            Component::Normal(name) => {
                so_far.push(name);
                crumbs.push(Crumb {
                    label: name.to_string_lossy().into_owned(),
                    path: so_far.clone(),
                });
            }
            _ => {}
        }
    }
    crumbs
}

/// Windows Terminal, and its preview, as the shell names them.
const TERMINAL_APPS: [&str; 2] = [
    "shell:AppsFolder\\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
    "shell:AppsFolder\\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe!App",
];

/// The program for "Open in Terminal", and whether it is Windows Terminal. A computer without
/// that has Windows PowerShell.
fn terminal_program() -> (String, bool) {
    let terminal = expand_environment("%LOCALAPPDATA%\\Microsoft\\WindowsApps\\wt.exe");
    // It is an app execution alias, a kind of link that `Path::exists` can't follow.
    if std::fs::symlink_metadata(&terminal).is_ok() {
        return (terminal, true);
    }
    let powershell = "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe";
    (expand_environment(powershell), false)
}

/// Expands environment variables in typed text, e.g. %USERPROFILE%\Documents.
fn expand_environment(text: &str) -> String {
    let source = wide(text);
    unsafe {
        let needed = ExpandEnvironmentStringsW(source.as_ptr(), null_mut(), 0);
        if needed == 0 {
            return text.to_owned();
        }
        let mut buf = vec![0u16; needed as usize];
        let len = ExpandEnvironmentStringsW(source.as_ptr(), buf.as_mut_ptr(), needed);
        if len == 0 || len > needed {
            return text.to_owned();
        }
        String::from_utf16_lossy(&buf[..len as usize - 1])
    }
}

/// A folder's name as the shell shows it: "Documents", or "Local Disk (C:)" for a drive.
fn display_name(path: &Path) -> String {
    if let Some((_, names)) = fs_model::linux_path(path) {
        return names.into_iter().next_back().unwrap_or("Linux".into());
    }
    if fs_model::is_network_root(path) || fs_model::is_server(path) {
        let crumbs = fs_model::network_crumbs(path);
        let name = crumbs.and_then(|crumbs| crumbs.into_iter().next_back());
        return name.map(|(name, _)| name).unwrap_or_default();
    }
    let info = shell_info(&wide_path(path), 0, SHGFI_DISPLAYNAME);
    let name = from_wide(&info.szDisplayName);
    if name.is_empty() {
        path.display().to_string()
    } else {
        name
    }
}

/// Draws the largest size of a system icon that fits in the middle of a square.
pub fn draw_system_icon(dc: HDC, icon: i32, square: &RECT, faded: bool) {
    let size = square.right - square.left;
    // Each list is only asked for if it is needed, as Windows loads it.
    let mut lists = SYSTEM_SIZES.into_iter().rev().map(system_icons);
    let fits = lists.find(|&(_, w)| w <= size);
    let (icons, w) = fits.unwrap_or_else(|| system_icons(SHIL_SMALL));
    unsafe {
        let style = ILD_TRANSPARENT | if faded { ILD_BLEND50 } else { ILD_NORMAL };
        // What a faded icon is blended with.
        let window = GetSysColor(COLOR_WINDOW);
        let (x, y) = (square.left + (size - w) / 2, square.top + (size - w) / 2);
        let none = CLR_NONE as COLORREF;
        ImageList_DrawEx(icons, icon, dc, x, y, 0, 0, none, window, style);
    }
}

/// Draws a system icon as large as a square. Unlike `draw_system_icon`, it shrinks Windows' largest
/// size, whose list takes memory, so it is only for what there is no other picture of.
pub fn draw_large_icon(dc: HDC, icon: i32, square: &RECT, faded: bool) {
    let size = square.right - square.left;
    let (icons, w) = system_icons(SHIL_JUMBO);
    let pixels = unsafe {
        let icon = ImageList_GetIcon(icons, icon, ILD_NORMAL);
        let mut info: ICONINFO = std::mem::zeroed();
        if icon.is_null() || GetIconInfo(icon, &mut info) == 0 {
            return;
        }
        let pixels = bitmap_pixels(dc, info.hbmColor, w, w);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
        DestroyIcon(icon);
        pixels
    };
    // Windows puts an icon that has no such size in the corner, as it is in the next list.
    let (_, small) = system_icons(SHIL_EXTRALARGE);
    match fs_model::shrink_large_icon(pixels, w as usize, small as usize, size as usize) {
        Some(pixels) => {
            let opacity = if faded { 128 } else { 255 };
            blend_square(dc, &pixels, square.left, square.top, opacity);
        }
        None => draw_system_icon(dc, icon, square, faded),
    }
}

/// Draws a status at the left of `place`, in one of the sizes of the icon font. With `fill`,
/// what is under it doesn't show through.
fn draw_status(dc: HDC, status: CloudStatus, font: HFONT, mut place: RECT, fill: bool) {
    const BLUE: COLORREF = 0x00D4_7800;
    const GREEN: COLORREF = 0x0010_7C10;
    const RED: COLORREF = 0x001C_2BC4;
    const ORANGE: COLORREF = 0x0010_5DCA;
    const GREY: COLORREF = 0x0080_8080;
    let (glyph, color) = match status {
        CloudStatus::OnlineOnly => (w!("\u{E753}"), BLUE),
        CloudStatus::Available => (w!("\u{E930}"), GREEN),
        CloudStatus::AlwaysAvailable => (w!("\u{EC61}"), GREEN),
        CloudStatus::Syncing => (w!("\u{E895}"), BLUE),
        CloudStatus::Error => (w!("\u{EB90}"), RED),
        CloudStatus::Warning => (w!("\u{E7BA}"), ORANGE),
        CloudStatus::Excluded => (w!("\u{E733}"), GREY),
    };
    unsafe {
        let window = GetSysColor(COLOR_WINDOW);
        let old_font = SelectObject(dc, font);
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        let old_color = GetTextColor(dc);
        if fill {
            fill_status(dc, status, place);
        }
        // In a high contrast theme, the color of the text there.
        let own_colors = window == 0x00FF_FFFF;
        SetTextColor(dc, if own_colors { color } else { old_color });
        let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP;
        // The font's lines are so thin that they come out faint when small. Drawn again, it is as strong as Explorer's. The solid ones needn't be.
        let solid = matches!(status, CloudStatus::AlwaysAvailable | CloudStatus::Error);
        for _ in 0..if fill && !solid { 3 } else { 1 } {
            DrawTextW(dc, glyph, 1, &mut place, format);
        }
        SetTextColor(dc, old_color);
        SetBkMode(dc, old_mode);
        SelectObject(dc, old_font);
    }
}

/// Fills the inside of a status in the background's color. The edges are under its lines.
fn fill_status(dc: HDC, status: CloudStatus, place: RECT) {
    let size = place.right - place.left;
    // In hundredths of the size.
    let at = |start: i32, part: i32| start + (size * part + 50) / 100;
    let (x, y) = (|part| at(place.left, part), |part| at(place.top, part));
    unsafe {
        let old_brush = SelectObject(dc, GetSysColorBrush(COLOR_WINDOW));
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        match status {
            CloudStatus::OnlineOnly => {
                Ellipse(dc, x(28), y(18), x(74), y(64));
                let round = at(0, 38);
                RoundRect(dc, x(8), y(40), x(94), y(80), round, round);
            }
            CloudStatus::Warning => {
                Ellipse(dc, x(28), y(34), x(74), y(84));
            }
            _ => {
                Ellipse(dc, x(8), y(8), x(94), y(94));
            }
        }
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
    }
}

/// Asks for `WM_MOUSELEAVE` when the mouse leaves a window, to take a highlight off.
fn hear_leaving(window: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&mut track) };
}

/// Fills a shape with round ends, on the window's background. It is drawn larger and then shrunk,
/// as Windows would leave its edges jagged.
fn fill_pill(dc: HDC, place: &RECT, color: COLORREF) {
    const LARGER: i32 = 4;
    let (w, h) = (place.right - place.left, place.bottom - place.top);
    let (large_w, large_h) = (w * LARGER, h * LARGER);
    unsafe {
        let from = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, large_w, large_h);
        let old_bitmap = SelectObject(from, bitmap);
        let all = RECT {
            left: 0,
            top: 0,
            right: large_w,
            bottom: large_h,
        };
        FillRect(from, &all, GetSysColorBrush(COLOR_WINDOW));
        SelectObject(from, GetStockObject(NULL_PEN));
        SelectObject(from, GetStockObject(DC_BRUSH));
        SetDCBrushColor(from, color);
        // Without a line around it, it ends a pixel early.
        RoundRect(from, 0, 0, large_w + 1, large_h + 1, large_h, large_h);
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, null_mut());
        StretchBlt(
            dc, place.left, place.top, w, h, from, 0, 0, large_w, large_h, SRCCOPY,
        );
        SelectObject(from, old_bitmap);
        DeleteDC(from);
        DeleteObject(bitmap);
    }
}

/// The icon that a folder's desktop.ini gives it, in the system image list. None if it has none,
/// or if reading that would download it.
fn own_folder_icon(path: &Path, attributes: u32) -> Option<i32> {
    if !fs_model::may_have_own_icon(attributes) {
        return None;
    }
    // OneDrive makes all its folders read-only, so this is quicker than asking about each.
    let settings = cloud::attributes(&path.join("desktop.ini"));
    if settings == 0 || fs_model::is_online_only(settings) {
        return None;
    }
    Some(shell_info(&wide_path(path), 0, 0).iIcon).filter(|&icon| icon > 0)
}

/// The icon of Explorer's Home page, in the system image list.
fn home_icon() -> Option<i32> {
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let home = wide("shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}");
    unsafe {
        let mut pidl = null_mut();
        if SHParseDisplayName(home.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) < 0 {
            return None;
        }
        let flags = SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON;
        let size = size_of::<SHFILEINFOW>() as u32;
        let found = SHGetFileInfoW(pidl as PCWSTR, 0, &mut info, size, flags);
        ILFree(pidl);
        (found != 0).then_some(info.iIcon)
    }
}

/// Draws the "Explorer" theme's background of an item in a list, if it has one: when it is
/// selected or pointed at. `in_use` is whether the list has the keyboard. Returns whether to use
/// the colors of selected text, which only is so without a theme.
fn paint_item_background(
    list: HWND,
    dc: HDC,
    bounds: &RECT,
    (selected, hot, in_use): (bool, bool, bool),
) -> bool {
    let state = match (selected, hot, in_use) {
        (true, true, _) => LISS_HOTSELECTED,
        (true, false, true) => LISS_SELECTED,
        (true, false, false) => LISS_SELECTEDNOTFOCUS,
        (false, true, _) => LISS_HOT,
        (false, false, _) => return false,
    };
    unsafe {
        let theme = OpenThemeData(list, w!("ListView"));
        let themed = theme != 0 && IsThemePartDefined(theme, LVP_LISTITEM, 0) != 0;
        if themed {
            DrawThemeBackground(theme, dc, LVP_LISTITEM, state, bounds, null());
        }
        if theme != 0 {
            CloseThemeData(theme);
        }
        if !themed && selected {
            FillRect(dc, bounds, GetSysColorBrush(COLOR_HIGHLIGHT));
        }
        !themed && selected
    }
}

/// The Linux distributions, as the contents of Linux.
fn linux_entries() -> Vec<Entry> {
    let entry = |name| Entry {
        name,
        is_dir: true,
        ..Entry::default()
    };
    linux::distributions().into_iter().map(entry).collect()
}

/// Has the box in which a drive is renamed hold only its name, without its letter.
fn name_drive_only(edit: HWND, root: &str) {
    if !edit.is_null() {
        let name = wide(&classic_menu::drive_name(root));
        unsafe { SetWindowTextW(edit, name.as_ptr()) };
        send(edit, EM_SETSEL, 0, -1);
    }
}

/// A drive's real label, such as "Local Disk (C:)", and with it its icon and type, by its root.
fn drive_info(root: &str) -> (String, SHFILEINFOW) {
    let info = shell_info(&wide(root), 0, SHGFI_DISPLAYNAME | SHGFI_TYPENAME);
    let mut name = from_wide(&info.szDisplayName);
    if name.is_empty() {
        name = root.trim_end_matches('\\').to_owned();
    }
    (name, info)
}

/// Shows that the app is busy, until dropped.
struct BusyCursor(HCURSOR);

impl BusyCursor {
    fn new() -> BusyCursor {
        BusyCursor(unsafe { SetCursor(LoadCursorW(null_mut(), IDC_WAIT)) })
    }

    /// For reading a folder, if that is a Linux distribution's: Windows may first have to start
    /// it, which takes a few seconds. Another computer can take as long to answer.
    fn for_folder(path: &Path) -> Option<BusyCursor> {
        let on_network = |root: String| drives::is_network(&root);
        if fs_model::network_path(path).is_some()
            || fs_model::drive_root(path).is_some_and(on_network)
        {
            return Some(BusyCursor::new());
        }
        let (_, names) = fs_model::linux_path(path)?;
        (!names.is_empty()).then(BusyCursor::new)
    }
}

impl Drop for BusyCursor {
    fn drop(&mut self) {
        unsafe { SetCursor(self.0) };
    }
}

/// The cursor a drop shows: copy, move or "no".
fn drop_effect(action: DropAction) -> DROPEFFECT {
    match action {
        DropAction::None => DROPEFFECT_NONE,
        DropAction::Copy => DROPEFFECT_COPY,
        DropAction::Move => DROPEFFECT_MOVE,
        DropAction::Link | DropAction::Pin => DROPEFFECT_LINK,
    }
}

/// Something was made from the New menu, which is still busy: show it once that is done.
fn on_new_item(path: PathBuf, edit: bool) {
    APP.with(|cell| {
        if let Some(app) = cell.get() {
            *app.new_item.borrow_mut() = Some((path, edit));
            unsafe { PostMessageW(app.main, WM_NEW_ITEM, 0, 0) };
        }
    });
}

/// OLE's calls about drags over the tree, the list and the tabs, passed to the app.
fn on_drop_event(pane: HWND, event: DropEvent) -> DROPEFFECT {
    APP.with(|cell| {
        cell.get()
            .map_or(DROPEFFECT_NONE, |app| app.drop_event(pane, event))
    })
}

/// A folder whose branch in the navigation pane has been read.
struct BranchWatch {
    folder: PathBuf,
    /// The shell's change notification for it, or 0 if there is none.
    id: u32,
    /// What `App::last_change` last had for it.
    change: Option<i64>,
}

/// What happens to folders, as the shell tells it.
const FOLDER_EVENTS: u32 = SHCNE_MKDIR | SHCNE_RMDIR | SHCNE_RENAMEFOLDER | SHCNE_UPDATEDIR;

/// Whether a folder is on a drive of this computer, and not on a network or in Linux.
fn is_local(folder: &Path) -> bool {
    let root = folder
        .ancestors()
        .last()
        .unwrap_or(folder)
        .to_string_lossy();
    fs_model::is_drive_root(&root) && unsafe { GetDriveTypeW(wide(&root).as_ptr()) } != DRIVE_REMOTE
}

/// Ends what `App::watch_branches` started.
fn stop_watches(watches: Vec<BranchWatch>) {
    for watch in watches {
        if watch.id != 0 {
            unsafe { SHChangeNotifyDeregister(watch.id) };
        }
    }
}

/// The folders in which other folders came, went or were renamed, from the shell's message about
/// a change.
fn changed_in(wparam: WPARAM, lparam: LPARAM) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    unsafe {
        let mut items = null_mut();
        let mut event = 0;
        let lock =
            SHChangeNotification_Lock(wparam as HANDLE, lparam as u32, &mut items, &mut event);
        if lock.is_null() {
            return folders;
        }
        let event = event as u32;
        let count = match event {
            // The second is its new name.
            SHCNE_RENAMEFOLDER => 2,
            _ if event & FOLDER_EVENTS != 0 => 1,
            _ => 0,
        };
        for index in 0..count {
            let item = *items.add(index);
            let mut path = [0u16; MAX_PATH as usize];
            if !item.is_null() && SHGetPathFromIDListW(item, path.as_mut_ptr()) != 0 {
                let path = PathBuf::from(from_wide(&path));
                folders.extend(fs_model::changed_folder(path, event == SHCNE_UPDATEDIR));
            }
        }
        SHChangeNotification_Unlock(lock);
    }
    folders
}

/// Tells the shell a folder's contents changed, so other Explorer windows and the
/// Recycle Bin update.
fn notify_changed(folder: &Path) {
    let path = wide_path(folder);
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEDIR as i32,
            SHCNF_PATHW,
            path.as_ptr().cast(),
            null(),
        )
    };
}

/// Opens the clipboard, waiting a moment if another program has it open, as those that keep a
/// clipboard history do after each change.
fn open_clipboard(owner: HWND) -> bool {
    for attempt in 0..10 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        if unsafe { OpenClipboard(owner) } != 0 {
            return true;
        }
    }
    false
}

/// "Preferred DropEffect": tells Explorer (and us) whether files on the clipboard were cut.
fn drop_effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) }
}

/// Puts files on the clipboard in the standard file-list format, which Explorer and other
/// apps understand, marked as copied or cut. Returns false if it couldn't.
unsafe fn clipboard_put_files(owner: HWND, paths: &[PathBuf], cut: bool) -> bool {
    unsafe {
        // DROPFILES header, then the paths, each null-terminated, then a final null.
        let mut names: Vec<u16> = paths.iter().flat_map(|p| wide_path(p)).collect();
        names.push(0);
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            pt: POINT { x: 0, y: 0 },
            fNC: 0,
            fWide: 1,
        };
        let bytes = size_of::<DROPFILES>() + names.len() * 2;
        let files = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let effect = GlobalAlloc(GMEM_MOVEABLE, size_of::<u32>());
        if files.is_null() || effect.is_null() {
            return false;
        }
        let p = GlobalLock(files) as *mut u8;
        std::ptr::write_unaligned(p as *mut DROPFILES, header);
        std::ptr::copy_nonoverlapping(
            names.as_ptr() as *const u8,
            p.add(size_of::<DROPFILES>()),
            names.len() * 2,
        );
        GlobalUnlock(files);
        let e = GlobalLock(effect) as *mut u32;
        *e = if cut {
            DROPEFFECT_MOVE
        } else {
            // As Explorer's. Its Paste shortcut needs the second.
            DROPEFFECT_COPY | DROPEFFECT_LINK
        };
        GlobalUnlock(effect);

        if !open_clipboard(owner) {
            GlobalFree(files);
            GlobalFree(effect);
            return false;
        }
        EmptyClipboard();
        // Once set, the clipboard owns the memory.
        let done = !SetClipboardData(CF_HDROP as u32, files).is_null();
        if !done {
            GlobalFree(files);
        }
        if SetClipboardData(drop_effect_format(), effect).is_null() {
            GlobalFree(effect);
        }
        CloseClipboard();
        done
    }
}

/// Reads files from the clipboard: their paths, and whether they were cut (rather than copied).
unsafe fn clipboard_get_files(owner: HWND) -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP as u32) == 0 || !open_clipboard(owner) {
            return None;
        }
        let drop = GetClipboardData(CF_HDROP as u32);
        let paths = if drop.is_null() {
            Vec::new()
        } else {
            dnd::hdrop_paths(drop)
        };
        let mut cut = false;
        let effect = GetClipboardData(drop_effect_format());
        if !effect.is_null() {
            let e = GlobalLock(effect) as *const u32;
            if !e.is_null() {
                cut = *e & DROPEFFECT_MOVE != 0;
                GlobalUnlock(effect);
            }
        }
        CloseClipboard();
        (!paths.is_empty()).then_some((paths, cut))
    }
}

/// Puts text on the clipboard.
unsafe fn clipboard_put_text(owner: HWND, text: &str) {
    unsafe {
        let units = wide(text);
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
        if memory.is_null() {
            return;
        }
        let p = GlobalLock(memory) as *mut u16;
        if p.is_null() {
            GlobalFree(memory);
            return;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
        GlobalUnlock(memory);
        if !open_clipboard(owner) {
            GlobalFree(memory);
            return;
        }
        EmptyClipboard();
        // Once set, the clipboard owns the memory.
        if SetClipboardData(CF_UNICODETEXT as u32, memory).is_null() {
            GlobalFree(memory);
        }
        CloseClipboard();
    }
}

unsafe fn clipboard_clear(owner: HWND) {
    unsafe {
        if open_clipboard(owner) {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}

/// The text and icon of the menu item that does something with Quick access or the favourites.
fn pin_text((pins, choice): &(Pins, PinChoice)) -> (PCWSTR, PCWSTR) {
    match (pins, choice) {
        (Pins::Folders, PinChoice::Pin(_)) => (w!("Pin to &Quick access"), w!("\u{E718}")),
        (Pins::Folders, PinChoice::Unpin(_)) => (w!("Unpin from &Quick access"), w!("\u{E77A}")),
        (Pins::Favourites, PinChoice::Pin(_)) => (w!("Add to &Favourites"), w!("\u{E734}")),
        (Pins::Favourites, PinChoice::Unpin(_)) => (w!("Remove from &Favourites"), w!("\u{E8D9}")),
    }
}

/// Puts the list's columns in the chosen order from left to right.
fn set_column_order(list: HWND, columns: Columns) {
    let order = columns.order();
    send(
        list,
        LVM_SETCOLUMNORDERARRAY,
        order.len(),
        order.as_ptr() as isize,
    );
}

/// Adds a column to the list with the given index and width in pixels.
fn insert_column(list: HWND, index: usize, column: Column, width: i32) {
    let mut text = wide(column.title());
    let mut col: LVCOLUMNW = unsafe { std::mem::zeroed() };
    col.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT;
    col.fmt = match column {
        Column::Size | Column::TotalSize | Column::FreeSpace => LVCFMT_RIGHT,
        _ => LVCFMT_LEFT,
    };
    col.cx = width;
    col.pszText = text.as_mut_ptr();
    send(list, LVM_INSERTCOLUMNW, index, &col as *const _ as isize);
}

fn create_child(
    parent: HWND,
    class: *const u16,
    style: u32,
    ex_style: u32,
    id: usize,
    font: HFONT,
) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            ex_style,
            class,
            null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS | style,
            0,
            0,
            0,
            0,
            parent,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(hwnd, WM_SETFONT, font as usize, 0);
        hwnd
    }
}

/// The icon font Explorer uses: Segoe Fluent Icons on Windows 11, and on Windows 10, which
/// doesn't have it, Segoe MDL2 Assets. Both have the same glyphs at the same characters.
/// `size` is in pixels.
fn create_icon_font(size: f32, weight: u32, quality: FONT_QUALITY) -> HFONT {
    let create = |name| unsafe {
        CreateFontW(
            -size.round() as i32,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            quality as u32,
            0,
            name,
        )
    };
    const FLUENT: &str = "Segoe Fluent Icons";
    let font = create(wide(FLUENT).as_ptr());
    // Windows picks another font in place of one it doesn't have, so ask which it picked.
    let mut face = [0u16; LF_FACESIZE as usize];
    unsafe {
        let dc = GetDC(null_mut());
        let old = SelectObject(dc, font);
        GetTextFaceW(dc, face.len() as i32, face.as_mut_ptr());
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
    }
    if from_wide(&face) == FLUENT {
        return font;
    }
    unsafe { DeleteObject(font) };
    create(w!("Segoe MDL2 Assets"))
}

/// A flat toolbar of buttons `width` wide (at 100%), each a command and the glyph it shows.
fn create_toolbar(
    parent: HWND,
    font: HFONT,
    scale: f32,
    width: f32,
    glyphs: &[(i32, PCWSTR)],
) -> HWND {
    let toolbar = create_child(
        parent,
        TOOLBARCLASSNAMEW,
        TBSTYLE_FLAT
            | TBSTYLE_TOOLTIPS
            | TBSTYLE_TRANSPARENT
            | (CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER) as u32,
        0,
        0,
        font,
    );
    send(toolbar, TB_BUTTONSTRUCTSIZE, size_of::<TBBUTTON>(), 0);
    send(toolbar, TB_SETBITMAPSIZE, 0, 0);
    let buttons: Vec<TBBUTTON> = glyphs
        .iter()
        .map(|&(command, glyph)| {
            let mut button: TBBUTTON = unsafe { std::mem::zeroed() };
            button.iBitmap = I_IMAGENONE;
            button.idCommand = command;
            button.fsState = TBSTATE_ENABLED as u8;
            button.fsStyle = BTNS_BUTTON as u8;
            button.iString = glyph as isize;
            button
        })
        .collect();
    send(
        toolbar,
        TB_ADDBUTTONSW,
        buttons.len(),
        buttons.as_ptr() as isize,
    );
    size_buttons(toolbar, width, scale);
    toolbar
}

/// Makes a toolbar's buttons `width` wide (at 100%). Windows shrinks them to fit their text
/// whenever buttons are added, so this has to be done again after that.
fn size_buttons(toolbar: HWND, width: f32, scale: f32) {
    let button_w = (width * scale).round() as isize;
    let button_h = (BAR_HEIGHT * scale).round() as isize;
    send(toolbar, TB_SETBUTTONSIZE, 0, (button_h << 16) | button_w);
}

/// The numbers on Sort by and Group by (`App::pick_sorting`). A column to sort by has the one after its
/// place in `Column::ALL`.
const SORT_ASCENDING: usize = Column::ALL.len() + 1;
const SORT_DESCENDING: usize = Column::ALL.len() + 2;
const CHOOSE_DETAILS: usize = 99;
/// For grouping, the columns come after this, by number.
const GROUP: usize = 100;
const GROUP_NONE: usize = GROUP + Column::ALL.len();
const GROUP_ASCENDING: usize = GROUP_NONE + 1;
const GROUP_DESCENDING: usize = GROUP_NONE + 2;

/// Adds Ascending and Descending, with these numbers, to the end of a menu. They are grey if there
/// is none in use.
unsafe fn add_directions(menu: HMENU, numbers: (usize, usize), ascending: Option<bool>) {
    let (up, down) = numbers;
    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let grey = if ascending.is_none() { MF_GRAYED } else { 0 };
        AppendMenuW(menu, MF_STRING | grey, up, w!("&Ascending"));
        AppendMenuW(menu, MF_STRING | grey, down, w!("&Descending"));
        if let Some(ascending) = ascending {
            let used = if ascending { up } else { down };
            CheckMenuRadioItem(menu, up as u32, down as u32, used as u32, MF_BYCOMMAND);
        }
    }
}

/// The words on the New, Sort, View, Search options and Close search buttons.
const NEW_TEXT: PCWSTR = w!("New");
const SORT_TEXT: PCWSTR = w!("Sort");
const VIEW_TEXT: PCWSTR = w!("View");
const SEARCH_OPTIONS_TEXT: PCWSTR = w!("Search options");
const CLOSE_SEARCH_TEXT: PCWSTR = w!("Close search");
const DETAILS_TEXT: PCWSTR = w!("Details");

/// Adds the New button at the start of the toolbar, and the Sort, View, Search options, Close
/// search and See more buttons at its end, with separators. The two for searches are hidden for
/// now. `paint_word_button` draws what is on all but See more, and `size_drop_buttons` has to be
/// called after this.
fn add_drop_buttons(toolbar: HWND) {
    let separator = |command| {
        let mut separator: TBBUTTON = unsafe { std::mem::zeroed() };
        separator.fsStyle = BTNS_SEP as u8;
        separator.idCommand = command;
        separator
    };
    let drop_button = |command| {
        let mut button: TBBUTTON = unsafe { std::mem::zeroed() };
        button.iBitmap = I_IMAGENONE;
        button.idCommand = command;
        button.fsState = TBSTATE_ENABLED as u8;
        // The toolbar draws no arrow of its own for this style, unlike BTNS_WHOLEDROPDOWN.
        button.fsStyle = BTNS_DROPDOWN as u8;
        button
    };
    let mut more = drop_button(CMD_MORE);
    more.iString = w!("\u{E712}") as isize;
    let mut search_separator = separator(CMD_SEARCH_SEPARATOR);
    search_separator.fsState = TBSTATE_HIDDEN as u8;
    let mut search_options = drop_button(CMD_SEARCH_OPTIONS);
    search_options.fsState = (TBSTATE_ENABLED | TBSTATE_HIDDEN) as u8;
    let mut close = drop_button(CMD_CLOSE_SEARCH);
    close.fsStyle = BTNS_BUTTON as u8;
    close.fsState = (TBSTATE_ENABLED | TBSTATE_HIDDEN) as u8;
    let buttons = [
        separator(CMD_SEPARATOR),
        drop_button(CMD_SORT),
        drop_button(CMD_VIEW),
        search_separator,
        search_options,
        close,
        separator(CMD_MORE_SEPARATOR),
        more,
    ];
    send(
        toolbar,
        TB_ADDBUTTONSW,
        buttons.len(),
        buttons.as_ptr() as isize,
    );
    for (place, button) in [drop_button(CMD_NEW), separator(CMD_NEW_SEPARATOR)]
        .iter()
        .enumerate()
    {
        let button = button as *const _ as isize;
        send(toolbar, TB_INSERTBUTTONW, place, button);
    }
}

/// Puts the Details button on its toolbar. As in Explorer, it looks the same while the pane is shown.
fn add_details_button(toolbar: HWND) {
    let mut button: TBBUTTON = unsafe { std::mem::zeroed() };
    button.iBitmap = I_IMAGENONE;
    button.idCommand = CMD_DETAILS;
    button.fsState = TBSTATE_ENABLED as u8;
    button.fsStyle = BTNS_BUTTON as u8;
    send(toolbar, TB_ADDBUTTONSW, 1, &raw const button as isize);
}

/// How wide a button with an icon and a word is.
fn word_button_width(text: PCWSTR, font: HFONT, scale: f32) -> i32 {
    let px = |v: f32| (v * scale).round() as i32;
    2 * px(DROP_PAD) + px(DROP_ICON) + px(DROP_GAP) + text_width(font, text)
}

fn set_button_width(toolbar: HWND, command: i32, width: i32) {
    let mut info: TBBUTTONINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<TBBUTTONINFOW>() as u32;
    info.dwMask = TBIF_SIZE;
    info.cx = width as u16;
    let info = &raw const info as isize;
    send(toolbar, TB_SETBUTTONINFOW, command as usize, info);
}

/// Gives the separators and the buttons with words on them their widths, which differ from the
/// other buttons'. `size_buttons` has to come before this.
fn size_drop_buttons(toolbar: HWND, font: HFONT, scale: f32) {
    let px = |v: f32| (v * scale).round() as i32;
    let word_width = |text| word_button_width(text, font, scale);
    let drop_width = |text| word_width(text) + px(DROP_GAP) + px(DROP_ARROW);
    for (command, width) in [
        (CMD_NEW, drop_width(NEW_TEXT)),
        (CMD_NEW_SEPARATOR, px(12.0)),
        (CMD_SEPARATOR, px(12.0)),
        (CMD_SORT, drop_width(SORT_TEXT)),
        (CMD_VIEW, drop_width(VIEW_TEXT)),
        (CMD_SEARCH_SEPARATOR, px(12.0)),
        (CMD_SEARCH_OPTIONS, drop_width(SEARCH_OPTIONS_TEXT)),
        (CMD_CLOSE_SEARCH, word_width(CLOSE_SEARCH_TEXT)),
        (CMD_MORE_SEPARATOR, px(12.0)),
    ] {
        set_button_width(toolbar, command, width);
    }
}

/// The sizes Windows keeps its icons in, smallest first: 16, 32 and 48 pixels at 100%.
const SYSTEM_SIZES: [u32; 3] = [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE];

/// One of Windows' own image lists, and how wide its icons are. An icon has the same index in
/// all of them.
fn system_icons(size: u32) -> (HIMAGELIST, i32) {
    const IID_IIMAGELIST: GUID = GUID::from_u128(0x46eb5926_582e_4017_9fdf_e8998daa0950);
    let mut icons = null_mut();
    let (mut w, mut h) = (0, 0);
    unsafe {
        // An IImageList can be used as an HIMAGELIST. The shell keeps one for the whole process.
        SHGetImageList(size as i32, &IID_IIMAGELIST, &mut icons);
        ImageList_GetIconSize(icons as HIMAGELIST, &mut w, &mut h);
    }
    (icons as HIMAGELIST, w)
}

// windows-sys has these with a feature that isn't otherwise needed.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;

/// Whether Windows' Disk Cleanup and Optimize Drives work on a drive, given by its root. Neither
/// does on network drives and discs, and Disk Cleanup doesn't on USB sticks and cards.
fn drive_tools(root: &str) -> (bool, bool) {
    let kind = unsafe { GetDriveTypeW(wide(root).as_ptr()) };
    let fixed = kind == DRIVE_FIXED;
    (fixed, fixed || kind == DRIVE_REMOVABLE)
}

/// Whether a drive, given by its root, is a card reader or the like with nothing in it. As in
/// Explorer, one for discs isn't left out when it is empty.
fn is_empty_drive(root: &str) -> bool {
    let root = wide(root);
    unsafe {
        if GetDriveTypeW(root.as_ptr()) != DRIVE_REMOVABLE {
            return false;
        }
        // Otherwise Windows may ask for a disk to be put in.
        let mut mode = 0;
        SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut mode);
        let none = null_mut();
        let read = GetVolumeInformationW(
            root.as_ptr(),
            none,
            0,
            none.cast(),
            none.cast(),
            none.cast(),
            none,
            0,
        );
        let error = GetLastError();
        SetThreadErrorMode(mode, null_mut());
        read == 0 && matches!(error, ERROR_NOT_READY | ERROR_NO_MEDIA_IN_DRIVE)
    }
}

/// When Windows shows an extension, given without its dot. It is always shown for types
/// that no app has registered, and for some, such as .dll, that say so themselves. Others, such
/// as shortcuts, say that it never is.
fn extension_shown(extension: &str) -> ExtensionShown {
    let mut key: HKEY = null_mut();
    unsafe {
        let found = AssocQueryKeyW(
            ASSOCF_INIT_IGNOREUNKNOWN,
            ASSOCKEY_CLASS,
            wide(&format!(".{extension}")).as_ptr(),
            null(),
            &mut key,
        );
        if found < 0 || key.is_null() {
            return ExtensionShown::Always;
        }
        let has = |name| {
            let none = null_mut();
            RegGetValueW(key, null(), name, RRF_RT_ANY, none, none.cast(), none) == ERROR_SUCCESS
        };
        let shown = if has(w!("NeverShowExt")) {
            ExtensionShown::Never
        } else if has(w!("AlwaysShowExt")) {
            ExtensionShown::Always
        } else {
            ExtensionShown::Usually
        };
        RegCloseKey(key);
        shown
    }
}

/// The DPI that a scale stands for.
fn dpi(scale: f32) -> u32 {
    (scale * 96.0).round() as u32
}

/// The icons beside the items of a menu. They must outlive the menu, which doesn't own them.
struct MenuIcons {
    /// Their height in pixels.
    size: i32,
    bitmaps: Vec<HBITMAP>,
}

/// What `MenuIcons::add_unmarked` puts beside an item.
#[derive(Clone, Copy)]
enum MenuPicture {
    /// A character of the icon font.
    Glyph(PCWSTR),
    Drawn(&'static Icon),
}

impl MenuIcons {
    fn new(size: i32) -> MenuIcons {
        MenuIcons {
            size,
            bitmaps: Vec::new(),
        }
    }

    /// Puts an icon beside the item at `position` of a menu, with the item's mark. The item
    /// should be checked too: that doesn't show, but screen readers are told.
    fn add(&mut self, menu: HMENU, position: u32, icon: &Icon, mark: Mark) {
        let (color, accent) = MenuIcons::colors();
        let pixels = icons::draw(icon, mark, self.size as usize, color, accent);
        self.set(menu, position, &pixels);
    }

    /// Puts an icon beside an item of a menu that has no ticks or dots, so no space for them.
    fn add_unmarked(&mut self, menu: HMENU, position: u32, picture: MenuPicture, enabled: bool) {
        // Windows doesn't grey the icon of an item that can't be picked.
        let (color, accent) = if enabled {
            MenuIcons::colors()
        } else {
            let grey = unsafe { GetSysColor(COLOR_GRAYTEXT) };
            (grey, grey)
        };
        let size = self.size as usize;
        let pixels: Vec<u32> = match picture {
            MenuPicture::Glyph(glyph) => glyph_coverage(glyph, self.size)
                .into_iter()
                .map(|alpha| icons::tinted(alpha, color))
                .collect(),
            MenuPicture::Drawn(icon) => icons::draw_alone(icon, size, color, accent),
        };
        self.set(menu, position, &pixels);
    }

    /// Adds an item to the end of a menu, with an icon beside it.
    fn append(
        &mut self,
        menu: HMENU,
        command: i32,
        text: PCWSTR,
        picture: MenuPicture,
        enabled: bool,
    ) {
        let flags = if enabled { MF_ENABLED } else { MF_GRAYED };
        let position = unsafe {
            AppendMenuW(menu, MF_STRING | flags, command as usize, text);
            GetMenuItemCount(menu) - 1
        };
        self.add_unmarked(menu, position as u32, picture, enabled);
    }

    /// Explorer's grey, and its blue, unless the menu's colours have been changed (by a high
    /// contrast theme, say) and they might not show up.
    fn colors() -> (COLORREF, COLORREF) {
        let text = unsafe { GetSysColor(COLOR_MENUTEXT) };
        if text == 0 {
            (0x0055_5555, 0x00D4_7800)
        } else {
            (text, text)
        }
    }

    /// Gives an item a picture of `size` rows of pixels, from the top down.
    fn set(&mut self, menu: HMENU, position: u32, pixels: &[u32]) {
        let (bitmap, bits) = create_bitmap(pixels.len() as i32 / self.size, self.size);
        if bits.is_null() {
            return;
        }
        unsafe {
            std::slice::from_raw_parts_mut(bits, pixels.len()).copy_from_slice(pixels);
            let mut info: MENUITEMINFOW = std::mem::zeroed();
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_BITMAP;
            info.hbmpItem = bitmap;
            SetMenuItemInfoW(menu, position, 1, &info);
        }
        self.bitmaps.push(bitmap);
    }
}

/// Draws one of the app's own icons, in the colours it has on menus.
fn draw_icon(dc: HDC, icon: &Icon, left: i32, top: i32, size: i32) {
    let (color, accent) = MenuIcons::colors();
    let pixels = icons::draw_alone(icon, size as usize, color, accent);
    blend_square(dc, &pixels, left, top, 255);
}

/// Draws a square picture, whose colours are premultiplied, over what is there.
fn blend_square(dc: HDC, pixels: &[u32], left: i32, top: i32, opacity: u8) {
    let size = pixels.len().isqrt() as i32;
    let (bitmap, bits) = create_bitmap(size, size);
    if bits.is_null() {
        return;
    }
    unsafe {
        std::slice::from_raw_parts_mut(bits, pixels.len()).copy_from_slice(pixels);
        let from = CreateCompatibleDC(dc);
        let old = SelectObject(from, bitmap);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        GdiAlphaBlend(dc, left, top, size, size, from, 0, 0, size, size, blend);
        SelectObject(from, old);
        DeleteDC(from);
        DeleteObject(bitmap);
    }
}

/// Fills a bitmap from `create_bitmap` with the background of menus, so that it doesn't show on
/// one.
fn fill_with_menu(bitmap: HBITMAP, pixels: &mut [u32]) {
    let mut info: BITMAP = unsafe { std::mem::zeroed() };
    unsafe {
        GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut info).cast());
        let rect = RECT {
            left: 0,
            top: 0,
            right: info.bmWidth,
            bottom: info.bmHeight,
        };
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, bitmap);
        FillRect(dc, &rect, GetSysColorBrush(COLOR_MENU));
        // There is none in a high contrast theme.
        let theme = OpenThemeData(null_mut(), w!("MENU"));
        if theme != 0 {
            DrawThemeBackground(theme, dc, MENU_POPUPBACKGROUND, 0, &rect, null());
            CloseThemeData(theme);
        }
        GdiFlush();
        SelectObject(dc, old);
        DeleteDC(dc);
    }
    for pixel in pixels {
        *pixel |= 0xFF00_0000;
    }
}

/// Makes a bitmap of 32-bit pixels, from the top down. Returns it and its pixels, which are
/// null if it couldn't be made.
pub fn create_bitmap(width: i32, height: i32) -> (HBITMAP, *mut u32) {
    let bi = bitmap_info(width, height);
    let mut bits: *mut core::ffi::c_void = null_mut();
    let bitmap =
        unsafe { CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
    (bitmap, bits as *mut u32)
}

/// How much of each pixel a character of the icon font covers, out of 255, drawn `size` pixels
/// tall and wide.
fn glyph_coverage(glyph: PCWSTR, size: i32) -> Vec<u32> {
    let (bitmap, bits) = create_bitmap(size, size);
    if bits.is_null() {
        return Vec::new();
    }
    unsafe {
        let font = create_icon_font(size as f32, FW_NORMAL, ANTIALIASED_QUALITY);
        let dc = CreateCompatibleDC(null_mut());
        let old_bitmap = SelectObject(dc, bitmap);
        let old_font = SelectObject(dc, font);
        // White on black, so that any of the colours is the coverage.
        SetTextColor(dc, 0x00FF_FFFF);
        SetBkMode(dc, TRANSPARENT as i32);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: size,
            bottom: size,
        };
        let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP;
        DrawTextW(dc, glyph, -1, &mut rect, format);
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits, (size * size) as usize);
        let coverage = pixels.iter().map(|pixel| pixel & 0xFF).collect();
        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        DeleteDC(dc);
        DeleteObject(font);
        DeleteObject(bitmap);
        coverage
    }
}

impl Drop for MenuIcons {
    fn drop(&mut self) {
        for &bitmap in &self.bitmaps {
            unsafe { DeleteObject(bitmap) };
        }
    }
}

/// Draws the bar that shows how full a drive is, in Explorer's colours unless other colours are in
/// use, as with a contrast theme.
fn paint_bar(dc: HDC, place: &RECT, space: Space) {
    let ordinary = unsafe { GetSysColor(COLOR_WINDOW) } == 0x00FF_FFFF;
    let [border, empty, full] = match ordinary {
        true if space.is_nearly_full() => [0x00BC_BCBC, 0x00E6_E6E6, 0x001C_2BC4],
        true => [0x00BC_BCBC, 0x00E6_E6E6, 0x00CB_7000],
        false => [COLOR_WINDOWTEXT, COLOR_WINDOW, COLOR_HIGHLIGHT]
            .map(|color| unsafe { GetSysColor(color) }),
    };
    let inside = RECT {
        left: place.left + 1,
        top: place.top + 1,
        right: place.right - 1,
        bottom: place.bottom - 1,
    };
    let width = (inside.right - inside.left).max(0) as u64;
    let used = RECT {
        right: inside.left + space.used_of(width) as i32,
        ..inside
    };
    unsafe {
        let brush = GetStockObject(DC_BRUSH);
        let old = SetDCBrushColor(dc, border);
        FillRect(dc, place, brush);
        SetDCBrushColor(dc, empty);
        FillRect(dc, &inside, brush);
        SetDCBrushColor(dc, full);
        FillRect(dc, &used, brush);
        SetDCBrushColor(dc, old);
    }
}

/// The colour of group headings: Explorer's, unless other colours are in use, as with a
/// contrast theme.
fn group_color() -> COLORREF {
    unsafe {
        if GetSysColor(COLOR_WINDOW) == 0x00FF_FFFF {
            GROUP_COLOR
        } else {
            GetSysColor(COLOR_WINDOWTEXT)
        }
    }
}

/// How wide a text is in a font, in pixels.
pub fn text_width(font: HFONT, text: PCWSTR) -> i32 {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        let dc = GetDC(null_mut());
        let old = SelectObject(dc, font);
        // Without DT_NOPREFIX, an & would be left out.
        let format = DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(dc, text, -1, &mut rc, format);
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
    }
    rc.right
}

/// Keeps a window that is shown off the screen, or puts it there.
fn cloak(window: HWND, on: bool) {
    let on = i32::from(on);
    let size = size_of::<i32>() as u32;
    unsafe { DwmSetWindowAttribute(window, DWMWA_CLOAK as u32, (&raw const on).cast(), size) };
}

/// Saves where a window is, for the next one that opens.
fn save_place(window: HWND) {
    let mut placement: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    placement.length = size_of::<WINDOWPLACEMENT>() as u32;
    let mut place = RECT::default();
    let (minimized, dpi);
    let mut maximized;
    unsafe {
        if GetWindowPlacement(window, &mut placement) == 0 || GetWindowRect(window, &mut place) == 0
        {
            return;
        }
        minimized = IsIconic(window) != 0;
        maximized = IsZoomed(window) != 0;
        dpi = GetDpiForWindow(window) as i32;
    }
    if minimized || maximized {
        maximized |= placement.flags & WPF_RESTORETOMAXIMIZED != 0;
        place = placement.rcNormalPosition;
        // That is measured from the corner of the monitor's work area, not of the monitor.
        let monitor = monitor_info(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) });
        let (x, y) = (
            monitor.rcWork.left - monitor.rcMonitor.left,
            monitor.rcWork.top - monitor.rcMonitor.top,
        );
        unsafe { OffsetRect(&mut place, x, y) };
    }
    options::save_window_place(WindowPlace {
        left: place.left,
        top: place.top,
        width: place.right - place.left,
        height: place.bottom - place.top,
        dpi,
        maximized,
    });
}

fn monitor_info(monitor: HMONITOR) -> MONITORINFO {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(monitor, &mut info) };
    info
}

/// The corners of the app's other windows.
fn other_windows(window: HWND) -> Vec<(i32, i32)> {
    let class = wide(WINDOW_CLASS);
    let mut corners = Vec::new();
    let mut other = null_mut();
    loop {
        other = unsafe { FindWindowExW(null_mut(), other, class.as_ptr(), null()) };
        if other.is_null() {
            return corners;
        }
        let mut place = RECT::default();
        if other != window && unsafe { GetWindowRect(other, &mut place) } != 0 {
            corners.push((place.left, place.top));
        }
    }
}

/// Puts a window that isn't shown yet where the last one was, or beside it if one is still there.
unsafe fn restore_place(window: HWND, saved: WindowPlace) {
    let put = |place: WindowPlace| unsafe {
        let rect = RECT {
            left: place.left,
            top: place.top,
            right: place.left + place.width,
            bottom: place.top + place.height,
        };
        let work = monitor_info(MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST)).rcWork;
        let place = place.in_sight(
            edge_height(window),
            [work.left, work.top, work.right, work.bottom],
            &|x, y| !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_null(),
        );
        let (x, y, w, h) = (place.left, place.top, place.width, place.height);
        SetWindowPos(
            window,
            null_mut(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    };
    let step = (CASCADE * saved.dpi as f32 / 96.0) as i32;
    let place = saved.beside(&other_windows(window), step);
    put(place);
    // Only now is it known how large things are on the monitor that it is on.
    put(place.at_dpi(unsafe { GetDpiForWindow(window) } as i32));
}

/// Whether the app was started by a shortcut that is set to run it minimized.
fn starts_minimized() -> bool {
    let mut info: STARTUPINFOW = unsafe { std::mem::zeroed() };
    unsafe { GetStartupInfoW(&mut info) };
    let how = i32::from(info.wShowWindow);
    info.dwFlags & STARTF_USESHOWWINDOW != 0
        && matches!(how, SW_SHOWMINIMIZED | SW_MINIMIZE | SW_SHOWMINNOACTIVE)
}

pub fn run() {
    unsafe {
        // DPI awareness and the Common Controls version come from the manifest (see build.rs).
        // The shell calls (icons, opening files) expect COM to be set up on this thread, and
        // drag and drop needs OLE.
        OleInitialize(null());
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES
                | ICC_LISTVIEW_CLASSES
                | ICC_BAR_CLASSES
                | ICC_DATE_CLASSES
                | ICC_TAB_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let instance = GetModuleHandleW(null());
        let class_name = wide(WINDOW_CLASS);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            // The app icon embedded by build.rs (resource id 1), at the sizes Windows asks for.
            hIcon: load_app_icon(instance, SM_CXICON),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: load_app_icon(instance, SM_CXSMICON),
        };
        RegisterClassExW(&class);

        let main = CreateWindowExW(
            0,
            class_name.as_ptr(),
            w!("RS File Explorer"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );

        let options = Options::load();
        // What takes longest, so it goes on while the rest of the window is made.
        quick::start_reading(main, WM_QUICK_READ, options.privacy);

        // For a tab that was dragged out of another window: under the mouse, which was on the tab.
        let dropped = std::env::args_os().nth(2);
        let dropped = dropped.and_then(|arg| tabs::read_place_arg(&arg.to_string_lossy()));
        if let Some((x, y)) = dropped {
            let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(main, null_mut(), x, y, 0, 0, how);
            let scale = GetDpiForWindow(main) as f32 / 96.0;
            let (x, y) = (x - (60.0 * scale) as i32, y - (20.0 * scale) as i32);
            SetWindowPos(main, null_mut(), x, y, 0, 0, how);
        }

        let saved = options::load_window_place();
        if let (Some(saved), None) = (saved, dropped) {
            restore_place(main, saved);
        }
        let dpi = GetDpiForWindow(main);
        let scale = dpi as f32 / 96.0;
        // The first window is sized for the monitor Windows put it on, but no larger than fits
        // there. One for a tab stays under the mouse instead, with its tabs in sight.
        if saved.is_none() || dropped.is_some() {
            let mut place: RECT = std::mem::zeroed();
            GetWindowRect(main, &mut place);
            let work = monitor_info(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST)).rcWork;
            let (w, h) = match saved.map(|saved| saved.at_dpi(dpi as i32)) {
                Some(saved) => (saved.width, saved.height),
                None => (
                    (OPENING_SIZE.0 * scale) as i32,
                    (OPENING_SIZE.1 * scale) as i32,
                ),
            };
            let (mut x, w) = fs_model::fit_between(place.left, w, work.left, work.right);
            let (mut y, h) = fs_model::fit_between(place.top, h, work.top, work.bottom);
            if dropped.is_some() {
                let lowest = work.bottom - (tab_bar::HEIGHT * scale) as i32;
                (x, y) = (place.left, place.top.min(lowest).max(work.top));
            }
            SetWindowPos(main, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let maximized = saved.is_some_and(|saved| saved.maximized) && dropped.is_none();

        let fonts = Fonts::new(scale);
        let (font, icon_font) = (fonts.text, fonts.icon);
        extend_frame(main, scale);
        let tab_style = TCS_FIXEDWIDTH | TCS_FOCUSNEVER;
        let tab_control = create_child(main, WC_TABCONTROLW, tab_style, 0, ID_TABS, font);
        // The status bar sizes itself along the bottom of the window.
        let status = create_child(main, STATUSCLASSNAMEW, SBARS_SIZEGRIP, 0, 0, font);
        // Every button is on a flat toolbar, like Explorer's, and shows a glyph.
        let toolbar = create_toolbar(
            main,
            icon_font,
            scale,
            BUTTON_WIDTH,
            &[
                (CMD_BACK, w!("\u{E72B}")),
                (CMD_FORWARD, w!("\u{E72A}")),
                (CMD_UP, w!("\u{E74A}")),
                (CMD_REFRESH, w!("\u{E72C}")),
            ],
        );
        // In the order Explorer has them.
        let command_bar = create_toolbar(
            main,
            icon_font,
            scale,
            COMMAND_WIDTH,
            &[
                (CMD_CUT, w!("\u{E8C6}")),
                (CMD_COPY, w!("\u{E8C8}")),
                (CMD_PASTE, w!("\u{E77F}")),
                (CMD_RENAME, w!("\u{E8AC}")),
                (CMD_DELETE, w!("\u{E74D}")),
            ],
        );
        add_drop_buttons(command_bar);
        size_buttons(command_bar, COMMAND_WIDTH, scale);
        size_drop_buttons(command_bar, font, scale);
        let details_bar = create_toolbar(main, icon_font, scale, COMMAND_WIDTH, &[]);
        add_details_button(details_bar);
        size_buttons(details_bar, COMMAND_WIDTH, scale);

        let address = create_child(main, w!("EDIT"), ES_AUTOHSCROLL as u32, 0, 0, font);
        let search_box = create_child(main, w!("EDIT"), ES_AUTOHSCROLL as u32, 0, 0, font);
        let tree = create_child(
            main,
            WC_TREEVIEWW,
            TVS_HASBUTTONS
                | TVS_LINESATROOT
                | TVS_SHOWSELALWAYS
                | TVS_FULLROWSELECT
                | TVS_TRACKSELECT // highlights the row under the mouse
                | TVS_EDITLABELS,
            0,
            ID_TREE,
            font,
        );
        let button = BS_PUSHBUTTON as u32;
        let notice = create_child(main, WC_BUTTONW, button, 0, ID_NOTICE, font);
        let notice_close = create_child(main, WC_BUTTONW, button, 0, ID_NOTICE_CLOSE, font);
        SetWindowTextW(notice_close, w!("Close"));
        let page_class = w!("RsFileExplorerPage");
        let class = WNDCLASSEXW {
            lpfnWndProc: Some(page_proc),
            lpszClassName: page_class,
            ..class
        };
        RegisterClassExW(&class);
        let page = create_child(main, page_class, WS_CLIPCHILDREN, 0, 0, font);
        let list = create_child(
            page,
            WC_LISTVIEWW,
            LVS_REPORT | LVS_OWNERDATA | LVS_SHAREIMAGELISTS | LVS_SHOWSELALWAYS | LVS_EDITLABELS,
            0,
            ID_LIST,
            font,
        );

        let tiles = create_child(
            page,
            WC_LISTVIEWW,
            LVS_ICON
                | LVS_OWNERDATA
                | LVS_SHAREIMAGELISTS
                | LVS_SHOWSELALWAYS
                | LVS_SINGLESEL
                | LVS_AUTOARRANGE,
            0,
            ID_TILES,
            font,
        );
        SetWindowTextW(tiles, w!("Quick access"));

        let class = WNDCLASSEXW {
            lpfnWndProc: Some(details_pane::proc),
            lpszClassName: details_pane::CLASS,
            ..class
        };
        RegisterClassExW(&class);
        let details = create_child(main, details_pane::CLASS, WS_CLIPCHILDREN, 0, 0, font);
        let share = create_child(details, WC_BUTTONW, button, 0, ID_DETAILS_SHARE, font);
        let properties = create_child(details, WC_BUTTONW, button, 0, ID_DETAILS_PROPERTIES, font);
        let details_style = details_pane::Style {
            scale,
            text: font,
            heading: fonts.heading,
            title: fonts.title,
            icon: icon_font,
        };

        // The modern Explorer look for both panes.
        SetWindowTheme(list, w!("Explorer"), null());
        SetWindowTheme(page, w!("Explorer"), null());
        SetWindowTheme(tiles, w!("Explorer"), null());
        let tiles_ex = (LVS_EX_DOUBLEBUFFER | LVS_EX_HIDELABELS | LVS_EX_INFOTIP) as usize;
        let set_ex = LVM_SETEXTENDEDLISTVIEWSTYLE;
        SendMessageW(tiles, set_ex, tiles_ex, tiles_ex as isize);
        SetWindowTheme(tree, w!("Explorer"), null());
        SendMessageW(
            tree,
            TVM_SETEXTENDEDSTYLE,
            TVS_EX_DOUBLEBUFFER as usize,
            TVS_EX_DOUBLEBUFFER as isize,
        );
        let list_ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_HEADERDRAGDROP;
        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            list_ex as usize,
            list_ex as isize,
        );

        // Icons come from the system image list, which Windows already has loaded.
        let folder = shell_info(
            &wide("folder"),
            FILE_ATTRIBUTE_DIRECTORY,
            SHGFI_USEFILEATTRIBUTES,
        );
        let folder_open = shell_info(
            &wide("folder"),
            FILE_ATTRIBUTE_DIRECTORY,
            SHGFI_USEFILEATTRIBUTES | SHGFI_OPENICON,
        );
        let columns = options.columns.for_page(false, false);
        for (index, column) in columns.by_index().enumerate() {
            let width = options.widths.pixels(column, scale);
            insert_column(list, index, column, width);
        }
        set_column_order(list, columns);
        SetWindowSubclass(list, Some(list_proc), 1, main as usize);
        for toolbar in [toolbar, command_bar, details_bar] {
            SetWindowSubclass(toolbar, Some(toolbar_proc), 1, 0);
        }
        for list in [list, tiles] {
            SetWindowSubclass(list, Some(on_page_proc), 2, page as usize);
        }

        let app = App {
            main,
            tab_bar: TabBar::new(tab_control, App::tab_bar_style(fonts, scale)),
            tabs: RefCell::new(vec![Tab::first()]),
            active_tab: Cell::new(0),
            switching: Cell::new(false),
            sent_tabs: RefCell::new(Vec::new()),
            address,
            search_box,
            search: RefCell::new(None),
            fonts: Cell::new(fonts),
            underline: Cell::new(Underline::No),
            crumbs: RefCell::new(Vec::new()),
            crumbs_icon: Cell::new(CrumbsIcon::Computer),
            crumb_boxes: RefCell::new(Vec::new()),
            crumbs_hidden: Cell::new(0),
            crumb_hover: Cell::new(None),
            crumb_pressed: Cell::new(None),
            editing_address: Cell::new(false),
            address_error: RefCell::new(String::new()),
            quiet_select: Cell::new(false),
            looked_at: Cell::new(false),
            unreachable: RefCell::new(None),
            marked_item: Cell::new(0),
            selecting: Cell::new(false),
            tree,
            page,
            home_scroll: Cell::new(0),
            home_wheel: Cell::new(0),
            list,
            quick_links: RefCell::new(Vec::new()),
            tiles,
            tile_size: Cell::new(0),
            tile_box: Cell::new((0, 0)),
            home_content: Cell::new(options::load_home_content()),
            recent: RefCell::new(Vec::new()),
            favourites: RefCell::new(Vec::new()),
            files_read: Cell::new(false),
            files_stale: Cell::new(false),
            has_favourites: quick::has_favourites(),
            opening: Cell::new(true),
            favourites_picked: Cell::new(false),
            home_hover: Cell::new(None),
            home_closed: Cell::new([false; 2]),
            options_open: Cell::new(false),
            page_kind: Cell::new(Page::Folder),
            looks: [
                // Set when a folder is left.
                (options::load_view(), None),
                // Explorer's groups there: the computer's own drives, and those of a network.
                (options::load_drive_view(), Some((Column::Type, true))),
                (View::Details, None),
                // As Explorer has Network, by category, and what a computer shares.
                (View::Tiles, Some((Column::Type, true))),
                (View::Tiles, None),
            ]
            .map(|(view, group_by)| {
                Cell::new(Look {
                    view,
                    sort: (Column::Name, true),
                    group_by,
                })
            }),
            look: Cell::new(None),
            drives: RefCell::new(Vec::new()),
            neighbours: RefCell::new(Vec::new()),
            neighbours_seen: RefCell::new(Vec::new()),
            visited: RefCell::new(Vec::new()),
            looking: RefCell::new(None),
            looking_again: Cell::new(false),
            refreshing: Cell::new(false),
            device_menu: RefCell::new(None),
            device_menu_for: RefCell::new(Vec::new()),
            was_focused: Cell::new(null_mut()),
            waiting: Cell::new(false),
            network_opening: Cell::new(false),
            sharing: Cell::new(None),
            notice,
            notice_close,
            notice_closed: Cell::new(false),
            sharing_error: Cell::new(0),
            drive_readings: RefCell::new(Vec::new()),
            drives_read: RefCell::new(Vec::new()),
            quick_watch: Cell::new(quick::watch(main, WM_QUICK_CHANGED)),
            scale: Cell::new(scale),
            split_x: Cell::new(options::load_splitter(scale)),
            details_w: Cell::new(options::load_details_width(scale)),
            details: DetailsPane::new(details, share, properties, details_style),
            place_name: RefCell::new(String::new()),
            dragging: Cell::new(None),
            folder_icon: folder.iIcon,
            folder_open_icon: folder_open.iIcon,
            row_icons: Cell::new(0),
            row_icon_index: RefCell::new(HashMap::new()),
            view: Cell::new(options::load_view()),
            blank_icons: Cell::new(0),
            pictures: Pictures::new(main),
            clouds: RefCell::new(Vec::new()),
            in_cloud: Cell::new(false),
            statuses: Statuses::new(main),
            name_width: Cell::new(0),
            rename_box: Cell::new(std::mem::zeroed()),
            wheel: Cell::new(0),
            current: RefCell::new(PathBuf::new()),
            entries: RefCell::new(Vec::new()),
            filtered_out: RefCell::new(Vec::new()),
            filters: RefCell::new(Filters::default()),
            filter_popup: Cell::new(null_mut()),
            filter_column: Cell::new(Column::Name),
            filter_choices: RefCell::new(Vec::new()),
            filter_closed: Cell::new(None),
            kinds: RefCell::new(Vec::new()),
            terminal_icon_for: RefCell::new((0, String::new())),
            terminal_icon: RefCell::new(None),
            kind_by_ext: RefCell::new(HashMap::new()),
            file_icons: RefCell::new(HashMap::new()),
            sort: Cell::new((Column::Name, true)),
            group_by: Cell::new(None),
            groups: Groups::new(list),
            heading_click: Cell::new(None),
            toolbar,
            command_bar,
            details_bar,
            options: Cell::new(options),
            options_message: options::changed_message(),
            status,
            status_pending: Cell::new(false),
            status_h: Cell::new(0),
            back: RefCell::new(Vec::new()),
            forward: RefCell::new(Vec::new()),
            moving_through_history: Cell::new(false),
            history: RefCell::new(History::default()),
            cut: RefCell::new(Vec::new()),
            drop_image: dnd::DropImage::new(),
            drop_right: Cell::new(false),
            drop_folders: Cell::new(None),
            pin_mark: Cell::new(false),
            drop_files: RefCell::new(Vec::new()),
            drop_data: Cell::new(null_mut()),
            drop_text: RefCell::new((DropAction::None, PathBuf::new())),
            drop_insert: RefCell::new(String::new()),
            drop_highlight: Cell::new((null_mut(), -1)),
            drop_hover: Cell::new((0, None)),
            drop_scrolled: Cell::new(None),
            dragged_out: RefCell::new(Vec::new()),
            open_with: RefCell::new(None),
            new_menu: RefCell::new(None),
            classic_menu_open: Cell::new(false),
            menu_pictures: RefCell::new(Vec::new()),
            new_item: RefCell::new(None),
            new_in: RefCell::new(None),
            drive_commands: RefCell::new(HashMap::new()),
            watches: Cell::new([0; 2]),
            branch_watches: RefCell::new(Vec::new()),
            watching_branches: Cell::new(false),
            changed_branches: RefCell::new(Vec::new()),
            shown_change: Cell::new(None),
            looks_left: Cell::new(0),
            update_waiting: Cell::new(false),
            contents_changed: Cell::new(false),
            read_time: Cell::new(Duration::ZERO),
        };
        APP.with(|cell| {
            let _ = cell.set(app);
            let app = cell.get().expect("app was just set");
            for pictures in [&app.pictures, &app.details.pictures] {
                pictures.set_icons_only(options.explorer.icons_only, options.share);
            }
            app.set_clicks();
            app.size_rows();
            *app.clouds.borrow_mut() = cloud::clouds();
            app.fill_quick_panel();
            app.add_this_pc();
            app.watch_tree_states();
            app.update_buttons();
            app.update_status();
            // The list asks us, item by item, whether to draw it as cut or as a drop target.
            SendMessageW(
                app.list,
                LVM_SETCALLBACKMASK,
                (LVIS_CUT | LVIS_DROPHILITED) as usize,
                0,
            );
            dnd::register(app.tree, on_drop_event);
            dnd::register(app.list, on_drop_event);
            dnd::register(app.tab_bar.window, on_drop_event);
            AddClipboardFormatListener(main);
            app.update_headings();
            if app.view.get() != View::Details {
                app.show_view();
            }
            app.layout();
            ShowWindow(app.address, SW_HIDE);
            // Shows the drives.
            app.select_tree_item(app.this_pc());
        });
        // Back shouldn't lead to "This PC", which was only passed through.
        let start_at = |path: &Path| {
            APP.with(|cell| {
                if let Some(app) = cell.get() {
                    app.moving_through_history.set(true);
                    app.go_to(path);
                    app.moving_through_history.set(false);
                }
            })
        };
        // A folder to open with, from "Open in new window" (or a shortcut or command line).
        let arg = std::env::args_os().nth(1).map(PathBuf::from);
        let asked = |place: &str| arg.as_ref().is_some_and(|arg| arg.as_os_str() == place);
        let to_open = match &arg {
            _ if asked(fs_model::HOME) => fs_model::HOME.into(),
            _ if asked(fs_model::THIS_PC) => PathBuf::new(),
            Some(path) if path.is_dir() || fs_model::holds_only_roots(path) => path.clone(),
            _ => APP.with(|cell| cell.get().map(App::start_place).unwrap_or_default()),
        };
        let app = |act: &dyn Fn(&App)| APP.with(|cell| cell.get().map(act));
        let at_home = fs_model::is_home(&to_open);
        if at_home {
            start_at(Path::new(fs_model::HOME));
            // Show the page when there is something on it, not blank first.
            quick::wait(LONGEST_OPENING);
            app(&App::show_quick_links);
        }

        // Not on the screen before it is drawn, as Windows would show it white until then.
        cloak(main, true);
        let show = match maximized && !starts_minimized() {
            true => SW_SHOWMAXIMIZED,
            false => SW_SHOWDEFAULT,
        };
        ShowWindow(main, show);
        app(&|app| app.opening.set(false));
        // Which passes it on to the pane that shows where we are.
        SetFocus(main);
        RedrawWindow(main, null(), null_mut(), RDW_UPDATENOW | RDW_ALLCHILDREN);
        GdiFlush();
        cloak(main, false);
        if !at_home && !to_open.as_os_str().is_empty() {
            start_at(&to_open);
        }
        app(&|app| {
            if app.showing_drives() {
                app.read_drives();
            }
        });

        // What was read and wasn't waited for. If there is nothing yet, `WM_QUICK_READ` comes later.
        app(&App::show_quick_links);
        options::watch_explorer(main);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            // Handled only here, so it waits while a menu, message box, drag or file
            // operation (which run message loops of their own) is using the list's items.
            if msg.message == WM_TIMER
                && msg.hwnd == main
                && matches!(
                    msg.wParam,
                    TIMER_FOLDER_CHANGED
                        | TIMER_OPTIONS_CHANGED
                        | TIMER_QUICK_LINKS
                        | TIMER_SEARCH
                        | TIMER_KEEP_FAILED
                        | TIMER_DRIVES_CHANGED
                        | TIMER_DRIVES_READ
                        | TIMER_NETWORK
                        | TIMER_SHARING
                        | TIMER_UNREACHABLE
                        | TIMER_BRANCHES_CHANGED
                )
            {
                APP.with(|cell| match cell.get() {
                    Some(app) if msg.wParam == TIMER_FOLDER_CHANGED => app.update_changed_folder(),
                    Some(app) if msg.wParam == TIMER_SEARCH => app.update_search(),
                    Some(app) if msg.wParam == TIMER_QUICK_LINKS => app.show_quick_links(),
                    Some(app) if msg.wParam == TIMER_KEEP_FAILED => app.say_keep_failed(),
                    Some(app) if msg.wParam == TIMER_DRIVES_CHANGED => app.update_drives(),
                    Some(app) if msg.wParam == TIMER_DRIVES_READ => app.show_drives_read(),
                    Some(app) if msg.wParam == TIMER_NETWORK => app.show_neighbours(),
                    Some(app) if msg.wParam == TIMER_SHARING => app.say_sharing_failed(),
                    Some(app) if msg.wParam == TIMER_UNREACHABLE => app.say_unreachable(),
                    Some(app) if msg.wParam == TIMER_BRANCHES_CHANGED => app.update_branches(),
                    Some(app) => app.load_options(),
                    None => {}
                });
                continue;
            }
            // Explorer's navigation shortcuts: Alt+Left/Right/Up and the mouse's back and
            // forward buttons, wherever the focus or mouse is in the window.
            // Escape in the tree or list cancels a cut, as in Explorer.
            // In the address bar, Enter goes to the path typed and Escape puts it back.
            // Ctrl+T, Ctrl+W, Ctrl+Tab and Ctrl+1 to 9 are for tabs (see `App::tab_key`).
            // Ctrl+L, Alt+D and F4 start typing a path, as in Explorer, and Ctrl+F, Ctrl+E and F3
            // a search.
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                let key = msg.wParam as u16;
                let ctrl = ctrl_held();
                let handled = APP.with(|cell| {
                    let app = cell.get()?;
                    let in_address = GetFocus() == app.address;
                    let in_search = GetFocus() == app.search_box;
                    match (msg.message, key) {
                        (WM_KEYDOWN, VK_ESCAPE) if app.tab_bar.cancel_drag() => {}
                        (WM_KEYDOWN, _)
                            if ctrl && app.tab_key(key, GetKeyState(VK_SHIFT as i32) < 0) => {}
                        (WM_KEYDOWN, VK_RETURN) if in_address => app.address_enter(),
                        (WM_KEYDOWN, VK_ESCAPE) if in_address => app.cancel_address_edit(),
                        (WM_KEYDOWN, VK_RETURN) if in_search => app.search_enter(),
                        (WM_KEYDOWN, VK_ESCAPE) if in_search => app.cancel_search(),
                        (WM_KEYDOWN, VK_F5) if in_search => app.reload(),
                        (WM_KEYDOWN, VK_F3) => app.begin_search(),
                        // E and F
                        (WM_KEYDOWN, 0x45 | 0x46) if ctrl => app.begin_search(),
                        (WM_KEYDOWN, VK_F4) => app.begin_address_edit(),
                        (WM_KEYDOWN, 0x4C) if ctrl => app.begin_address_edit(),
                        (WM_SYSKEYDOWN, 0x44) => app.begin_address_edit(),
                        _ => return None,
                    }
                    Some(())
                });
                if handled.is_some() {
                    continue;
                }
            }
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                let cancelled = APP.with(|cell| {
                    let app = cell.get()?;
                    let focus = GetFocus();
                    let in_panes = [app.tree, app.list, app.tiles].contains(&focus);
                    (in_panes && !app.cut.borrow().is_empty()).then(|| app.cancel_cut())
                });
                if cancelled.is_some() {
                    continue;
                }
            }
            // Ctrl+Z (undo), Ctrl+Y (redo), Ctrl+A (select all), Ctrl+Shift+N (new folder), and
            // Ctrl+C, Ctrl+X, Ctrl+V in the tree and list.
            if msg.message == WM_KEYDOWN && ctrl_held() {
                let handled = APP.with(|cell| {
                    let app = cell.get()?;
                    match msg.wParam as u8 {
                        key @ (b'Z' | b'Y') if msg.wParam < 0x100 => {
                            // While a name is being edited, they belong to the edit box.
                            let focus = GetFocus();
                            if ![app.tree, app.list, app.tiles, main].contains(&focus) {
                                return None;
                            }
                            if key == b'Z' {
                                app.undo()
                            } else {
                                app.redo()
                            }
                            Some(())
                        }
                        b'A' if msg.wParam < 0x100 => {
                            app.select_all();
                            Some(())
                        }
                        b'N' if msg.wParam < 0x100
                            && GetKeyState(VK_SHIFT as i32) < 0
                            && !app.items_in_use() =>
                        {
                            app.new_folder();
                            Some(())
                        }
                        // Explorer's shortcuts for its views.
                        key @ b'1'..=b'8'
                            if msg.wParam < 0x100
                                && GetKeyState(VK_SHIFT as i32) < 0
                                && !app.items_in_use() =>
                        {
                            app.set_view(View::from_number(u64::from(key - b'0'))?);
                            Some(())
                        }
                        key if msg.wParam < 0x100 => app.clipboard_key(key).then_some(()),
                        _ => None,
                    }
                });
                if handled.is_some() {
                    continue;
                }
            }
            if msg.message == WM_MOUSEWHEEL && msg.wParam as u32 & dnd::MK_CONTROL != 0 {
                let over = WindowFromPoint(msg.pt);
                let turn = (msg.wParam >> 16) as i16 as i32;
                let zoomed = APP.with(|cell| {
                    let app = cell.get()?;
                    (over == app.list).then(|| app.zoom(turn))
                });
                if zoomed.is_some() {
                    continue;
                }
            }
            // The middle mouse button, wherever it does something.
            if msg.message == WM_MBUTTONUP {
                let at = POINT {
                    x: msg.lParam as i16 as i32,
                    y: (msg.lParam >> 16) as i16 as i32,
                };
                let opened = |app: &App| app.middle_click(msg.hwnd, at);
                if APP.with(|cell| cell.get().is_some_and(opened)) {
                    continue;
                }
            }
            let navigation = match msg.message {
                WM_SYSKEYDOWN => match msg.wParam as u16 {
                    VK_LEFT => Some(CMD_BACK),
                    VK_RIGHT => Some(CMD_FORWARD),
                    VK_UP => Some(CMD_UP),
                    _ => None,
                },
                WM_XBUTTONUP => match (msg.wParam >> 16) as u16 {
                    XBUTTON1 => Some(CMD_BACK),
                    _ => Some(CMD_FORWARD),
                },
                _ => None,
            };
            if let Some(command) = navigation {
                SendMessageW(main, WM_COMMAND, command as usize, 0);
                continue;
            }
            // Alt+Shift+P: the details pane, as in Explorer.
            if msg.message == WM_SYSKEYDOWN
                && msg.wParam == usize::from(b'P')
                && GetKeyState(VK_SHIFT as i32) < 0
            {
                APP.with(|cell| cell.get().map(App::toggle_details_pane));
                continue;
            }
            // Alt+Enter: Properties, as in Explorer.
            if msg.message == WM_SYSKEYDOWN && msg.wParam == VK_RETURN as usize {
                let handled = APP.with(|cell| {
                    let app = cell.get()?;
                    let target = app.focused_target()?;
                    app.show_properties(target);
                    Some(())
                });
                if handled.is_some() {
                    continue;
                }
            }
            // In a column's filter, Enter and Escape close it and Tab moves between its parts.
            let popup = APP.with(|cell| cell.get().map(|app| app.filter_popup.get()));
            if let Some(popup) = popup
                && !popup.is_null()
                && (msg.hwnd == popup || IsChild(popup, msg.hwnd) != 0)
            {
                if msg.message == WM_KEYDOWN && matches!(msg.wParam as u16, VK_ESCAPE | VK_RETURN) {
                    APP.with(|cell| cell.get().map(App::close_filter));
                    continue;
                }
                if IsDialogMessageW(popup, &msg) != 0 {
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|cell| {
            cell.get().map(|app| {
                app.fonts.get().delete();
                ImageList_Destroy(app.row_icons.get());
                ImageList_Destroy(app.tile_size.get());
                ImageList_Destroy(app.blank_icons.get())
            })
        });
    }
}

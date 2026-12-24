//! The settings kept in the registry, and the Options dialog that changes some of them.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, REG_QWORD, REG_ROUTINE_FLAGS, REG_VALUE_TYPE,
    RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_QWORD, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Controls::{
    BST_CHECKED, BST_UNCHECKED, CheckDlgButton, IsDlgButtonChecked,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::fs_model::{Columns, SearchOptions, View, Widths};

// These match the dialog's layout in build.rs.
const DIALOG: PCWSTR = 2 as PCWSTR;
const CHECK_SHOW_HIDDEN: i32 = 101;
const CHECK_CALENDAR: i32 = 102;
const CHECK_QUICK_ACCESS: i32 = 103;
const CHECK_LINK_IN_TREE: i32 = 104;

const KEY: PCWSTR = w!("Software\\RS File Explorer");
const SHOW_HIDDEN: PCWSTR = w!("ShowHidden");
const CALENDAR: PCWSTR = w!("FilterCalendar");
const QUICK_ACCESS: PCWSTR = w!("QuickAccess");
const LINK_IN_TREE: PCWSTR = w!("QuickAccessInTree");
const NAVIGATION_PANE: PCWSTR = w!("NavigationPane");
const COMPACT: PCWSTR = w!("CompactView");
const COLUMNS: PCWSTR = w!("ColumnOrder");
const WIDTHS: PCWSTR = w!("ColumnWidths");
const VIEW: PCWSTR = w!("View");
const SEARCH: PCWSTR = w!("SearchOptions");
const SPLITTER: PCWSTR = w!("SplitterPosition");

/// How wide the navigation pane is until the user drags the splitter, at 100% scaling.
const DEFAULT_SPLITTER: u32 = 300;

/// The settings every window of the app shares.
#[derive(Clone, Copy, PartialEq)]
pub struct Options {
    /// Show hidden files and folders.
    pub show_hidden: bool,
    /// Show a calendar in the filters of date columns.
    pub calendar: bool,
    /// Show the panel of Quick access links above the tree. On unless turned off.
    pub quick_access: bool,
    /// When a Quick access link is clicked, open the tree to its folder and highlight it
    /// there too. On unless turned off.
    pub link_in_tree: bool,
    /// Show the pane on the left, with the Quick access links and the tree. On unless turned
    /// off, which is done from the View menu.
    pub navigation_pane: bool,
    /// Less space between the items in both panes, as in Explorer's compact view. Off unless
    /// turned on, which is done from the View menu.
    pub compact: bool,
    /// The columns of the contents pane, picked from the menu on its headings and
    /// reordered by dragging them.
    pub columns: Columns,
    /// How wide the columns are.
    pub widths: Widths,
}

impl Options {
    /// Reads the saved options, or the defaults for those that haven't been saved.
    pub fn load() -> Options {
        // A DWORD is read into the low half, which on Windows comes first.
        let number = |name| read(name, RRF_RT_REG_DWORD | RRF_RT_REG_QWORD).map(u64::from_le_bytes);
        Options {
            show_hidden: number(SHOW_HIDDEN).is_some_and(|value| value != 0),
            calendar: number(CALENDAR).is_some_and(|value| value != 0),
            quick_access: number(QUICK_ACCESS).is_none_or(|value| value != 0),
            link_in_tree: number(LINK_IN_TREE).is_none_or(|value| value != 0),
            navigation_pane: number(NAVIGATION_PANE).is_none_or(|value| value != 0),
            compact: number(COMPACT).is_some_and(|value| value != 0),
            columns: number(COLUMNS).map_or(Columns::default(), Columns::from_bits),
            widths: read(WIDTHS, RRF_RT_REG_BINARY).map_or(Widths::default(), Widths::from_bytes),
        }
    }

    /// Saves the options and tells every window of the app to load them.
    /// Returns false if they couldn't be saved.
    pub fn save(self) -> bool {
        let show_hidden = u32::from(self.show_hidden).to_le_bytes();
        let calendar = u32::from(self.calendar).to_le_bytes();
        let quick_access = u32::from(self.quick_access).to_le_bytes();
        let link_in_tree = u32::from(self.link_in_tree).to_le_bytes();
        let navigation_pane = u32::from(self.navigation_pane).to_le_bytes();
        let compact = u32::from(self.compact).to_le_bytes();
        let saved = write(SHOW_HIDDEN, REG_DWORD, &show_hidden)
            && write(CALENDAR, REG_DWORD, &calendar)
            && write(QUICK_ACCESS, REG_DWORD, &quick_access)
            && write(LINK_IN_TREE, REG_DWORD, &link_in_tree)
            && write(NAVIGATION_PANE, REG_DWORD, &navigation_pane)
            && write(COMPACT, REG_DWORD, &compact)
            && write(COLUMNS, REG_QWORD, &self.columns.bits().to_le_bytes())
            && write(WIDTHS, REG_BINARY, &self.widths.to_bytes());
        if saved {
            unsafe { PostMessageW(HWND_BROADCAST, changed_message(), 0, 0) };
        }
        saved
    }
}

/// The view last picked in any window, which new windows start with. It isn't one of the
/// `Options`, so that windows side by side can each have their own.
pub fn load_view() -> View {
    read(VIEW, RRF_RT_REG_DWORD)
        .and_then(|value| View::from_number(u32::from_le_bytes(value).into()))
        .unwrap_or_default()
}

pub fn save_view(view: View) {
    // Not worth a message if it can't be saved: it still applies to this window.
    write(VIEW, REG_DWORD, &(view as u32).to_le_bytes());
}

/// What was last picked from Search options in any window. Read for each search, so the other
/// windows use it too.
pub fn load_search() -> SearchOptions {
    let bits = read(SEARCH, RRF_RT_REG_DWORD).map_or(0, u32::from_le_bytes);
    SearchOptions::from_bits(bits)
}

pub fn save_search(options: SearchOptions) {
    // Not worth a message if it can't be saved: it still applies to this search.
    write(SEARCH, REG_DWORD, &options.to_bits().to_le_bytes());
}

/// One of Windows' own search settings, which Explorer's Search options and Folder Options also
/// change. The part of Windows that searches reads them itself, at the start of each search. They
/// are for folders that aren't indexed.
pub struct WindowsSetting {
    key: PCWSTR,
    name: PCWSTR,
    on: u32,
    off: u32,
    /// When it was never changed.
    default: bool,
}

/// Also look inside files.
pub const FILE_CONTENTS: WindowsSetting = WindowsSetting {
    key: w!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Search\\PrimaryProperties\\UnindexedLocations"
    ),
    // Only the names.
    name: w!("SearchOnly"),
    on: 0,
    off: 1,
    default: false,
};

/// Also look in Windows' and programs' own folders when searching the drive they are on.
pub const SYSTEM_FILES: WindowsSetting = WindowsSetting {
    key: w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Search\\Preferences"),
    name: w!("SystemFolders"),
    on: 1,
    off: 0,
    default: true,
};

impl WindowsSetting {
    pub fn is_on(&self) -> bool {
        read_from(self.key, self.name, RRF_RT_REG_DWORD)
            .map_or(self.default, |value| u32::from_le_bytes(value) == self.on)
    }

    /// Returns false if it couldn't be changed.
    pub fn set(&self, on: bool) -> bool {
        let value = if on { self.on } else { self.off };
        write_to(self.key, self.name, REG_DWORD, &value.to_le_bytes())
    }
}

/// Where the splitter was last dragged to in any window, in pixels at this scale. Like the
/// view, new windows start with it and those already open keep their own.
pub fn load_splitter(scale: f32) -> i32 {
    let position = read(SPLITTER, RRF_RT_REG_DWORD).map_or(DEFAULT_SPLITTER, u32::from_le_bytes);
    (position as f32 * scale).round() as i32
}

/// Saves the splitter's position as it would be at 100% scaling, so that it suits any monitor.
pub fn save_splitter(pixels: i32, scale: f32) {
    // Not worth a message if it can't be saved: it still applies to this window.
    let position = (pixels as f32 / scale).round() as u32;
    write(SPLITTER, REG_DWORD, &position.to_le_bytes());
}

/// Reads a value of up to `N` bytes from the app's registry key, if it is there. The rest
/// of the bytes are zero.
fn read<const N: usize>(name: PCWSTR, kinds: REG_ROUTINE_FLAGS) -> Option<[u8; N]> {
    read_from(KEY, name, kinds)
}

/// The same, from any of the user's keys.
fn read_from<const N: usize>(
    key: PCWSTR,
    name: PCWSTR,
    kinds: REG_ROUTINE_FLAGS,
) -> Option<[u8; N]> {
    let mut value = [0u8; N];
    let mut size = N as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            kinds,
            null_mut(),
            value.as_mut_ptr() as *mut _,
            &mut size,
        )
    };
    (result == ERROR_SUCCESS).then_some(value)
}

/// Writes a value to the app's registry key. Returns false if it couldn't.
fn write(name: PCWSTR, kind: REG_VALUE_TYPE, value: &[u8]) -> bool {
    write_to(KEY, name, kind, value)
}

/// The same, to any of the user's keys.
fn write_to(key: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, value: &[u8]) -> bool {
    let data = value.as_ptr() as *const _;
    let size = value.len() as u32;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, kind, data, size) == ERROR_SUCCESS }
}

/// The message windows of this app (each one its own process) get when options are saved.
pub fn changed_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("RsFileExplorerOptionsChanged")) }
}

const SHOW_HIDDEN_BIT: isize = 1;
const CALENDAR_BIT: isize = 2;
const OK_BIT: isize = 4;
const QUICK_ACCESS_BIT: isize = 8;
const LINK_IN_TREE_BIT: isize = 16;

/// Shows the Options dialog over `owner`. Returns what was picked, or None if cancelled.
pub fn show_dialog(owner: HWND, options: Options) -> Option<Options> {
    // The dialog is given, and ends with, a bit for each box that is ticked. OK adds another,
    // as it ends with 0 if cancelled.
    let result = unsafe {
        DialogBoxParamW(
            GetModuleHandleW(null()),
            DIALOG,
            owner,
            Some(dialog_proc),
            options.show_hidden as LPARAM * SHOW_HIDDEN_BIT
                + options.calendar as LPARAM * CALENDAR_BIT
                + options.quick_access as LPARAM * QUICK_ACCESS_BIT
                + options.link_in_tree as LPARAM * LINK_IN_TREE_BIT,
        )
    };
    (result > 0).then_some(Options {
        show_hidden: result & SHOW_HIDDEN_BIT != 0,
        calendar: result & CALENDAR_BIT != 0,
        quick_access: result & QUICK_ACCESS_BIT != 0,
        link_in_tree: result & LINK_IN_TREE_BIT != 0,
        ..options
    })
}

unsafe extern "system" fn dialog_proc(
    dialog: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                for (check, bit) in [
                    (CHECK_SHOW_HIDDEN, SHOW_HIDDEN_BIT),
                    (CHECK_CALENDAR, CALENDAR_BIT),
                    (CHECK_QUICK_ACCESS, QUICK_ACCESS_BIT),
                    (CHECK_LINK_IN_TREE, LINK_IN_TREE_BIT),
                ] {
                    let state = if lparam & bit != 0 {
                        BST_CHECKED
                    } else {
                        BST_UNCHECKED
                    };
                    CheckDlgButton(dialog, check, state);
                }
                1
            }
            WM_COMMAND => match (wparam & 0xFFFF) as i32 {
                IDOK => {
                    let ticked =
                        |check| (IsDlgButtonChecked(dialog, check) == BST_CHECKED) as isize;
                    let hidden = ticked(CHECK_SHOW_HIDDEN) * SHOW_HIDDEN_BIT;
                    let calendar = ticked(CHECK_CALENDAR) * CALENDAR_BIT;
                    let quick_access = ticked(CHECK_QUICK_ACCESS) * QUICK_ACCESS_BIT;
                    let link_in_tree = ticked(CHECK_LINK_IN_TREE) * LINK_IN_TREE_BIT;
                    let window = quick_access | link_in_tree;
                    EndDialog(dialog, OK_BIT | hidden | calendar | window);
                    1
                }
                IDCANCEL => {
                    EndDialog(dialog, 0);
                    1
                }
                _ => 0,
            },
            _ => 0,
        }
    }
}

//! The settings kept in the registry, and the Folder Options dialog that changes some of them.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_BINARY, REG_DWORD,
    REG_NOTIFY_CHANGE_LAST_SET, REG_OPTION_NON_VOLATILE, REG_QWORD, REG_ROUTINE_FLAGS,
    REG_VALUE_TYPE, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_QWORD, RRF_RT_REG_SZ,
    RegCreateKeyExW, RegGetValueW, RegNotifyChangeKeyValue, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, VK_RETURN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::com::wide;
use crate::fs_model::{
    Columns, HiddenItems, SearchOptions, View, Widths, WindowPlace, start_choice, switch_ticks,
};

// These match the dialog's layout in build.rs.
const GENERAL: PCWSTR = 2 as PCWSTR;
const VIEW_TAB: PCWSTR = 3 as PCWSTR;
const SEARCH_TAB: PCWSTR = 4 as PCWSTR;
const LIST: i32 = 100;
const APPLY_TO_FOLDERS: i32 = 101;
const RESET_FOLDERS: i32 = 102;
const VIEWS_PICTURE: i32 = 103;
const SAME_WINDOW: i32 = 110;
const OWN_WINDOW: i32 = 111;
const SINGLE_CLICK: i32 = 120;
const DOUBLE_CLICK: i32 = 121;
const UNDERLINE_AS_BROWSER: i32 = 122;
const UNDERLINE_POINTED: i32 = 123;
/// The list of what to open the app to, and what is on it before the clouds (see
/// `fs_model::start_choice`). The place of what is picked comes after the bits of all options.
const START: i32 = 140;
const START_CHOICES: [PCWSTR; 2] = [w!("Home"), w!("This PC")];
const START_HOME_BIT: isize = 17;
const START_SHIFT: isize = 25;
const START_MASK: isize = 0x1F;
/// The Privacy group on the General tab: the places of its tick boxes in `Options::ticks`, its
/// button and its picture, which is Explorer's.
const PRIVACY_BOXES: [(isize, i32); 2] = [(18, 150), (19, 151)];
const CLEAR: i32 = 152;
const PRIVACY_PICTURE: i32 = 153;
const PRIVACY_ICON: PCWSTR = 327 as PCWSTR;
const NO_INDEX_BOX: i32 = 130;
const SYSTEM_FILES_BOX: i32 = 131;
const ARCHIVES_BOX: i32 = 132;
const FILE_CONTENTS_BOX: i32 = 133;
/// The pictures beside the choices of window and of click, and the icons of shell32.dll that
/// Explorer has there: one window or several, and a hand or an arrow.
const WINDOW_PICTURE: i32 = 112;
const VIEWS_ICON: PCWSTR = 20 as PCWSTR;
const CLICK_PICTURE: i32 = 124;
const ONE_WINDOW_ICON: PCWSTR = 184 as PCWSTR;
const WINDOWS_ICON: PCWSTR = 185 as PCWSTR;
const HAND_ICON: PCWSTR = 186 as PCWSTR;
const ARROW_ICON: PCWSTR = 187 as PCWSTR;
/// The choices on the General tab: their places in `Options::ticks`, and the buttons for on and
/// off. The options before them are on the View tab.
const CHOICES: [(isize, i32, i32); 3] = [
    (OWN_WINDOW_BIT, OWN_WINDOW, SAME_WINDOW),
    (SINGLE_CLICK_BIT, SINGLE_CLICK, DOUBLE_CLICK),
    (16, UNDERLINE_AS_BROWSER, UNDERLINE_POINTED),
];
const SHARE_BIT: isize = 13;
const OWN_WINDOW_BIT: isize = 14;
const SINGLE_CLICK_BIT: isize = 15;
/// The tick boxes on the Search tab. They are Windows' own settings and not in `Options`, so
/// their bits come after those of `Options::ticks`.
const SEARCH_BOXES: [(isize, i32, WindowsSetting); 4] = [
    (21, NO_INDEX_BOX, NO_INDEX),
    (22, SYSTEM_FILES_BOX, SYSTEM_FILES),
    (23, ARCHIVES_BOX, ARCHIVES),
    (24, FILE_CONTENTS_BOX, FILE_CONTENTS),
];
/// Where a dialog has room for a number of ours, which windows-sys doesn't say.
pub const DWLP_USER: i32 = 2 * size_of::<isize>() as i32;

/// The list on the View tab, laid out like Advanced settings in Explorer's Folder Options, whose
/// words the shared ones have. Each has its place in `Options::ticks`, or None for a heading.
const LISTED: [(Option<isize>, PCWSTR); 18] = [
    (None, w!("Files and folders")),
    (
        Some(SHARE_BIT),
        w!("Share these settings with File Explorer"),
    ),
    (Some(4), w!("Always show icons, never thumbnails")),
    (Some(6), w!("Decrease space between items (compact view)")),
    (Some(7), w!("Display the full path in the title bar")),
    (Some(3), w!("Hide empty drives")),
    (Some(2), w!("Hide extensions for known file types")),
    (
        Some(1),
        w!("Hide protected operating system files (Recommended)"),
    ),
    (
        Some(5),
        w!("Show encrypted or compressed NTFS files in color"),
    ),
    (Some(0), w!("Show hidden files, folders, and drives")),
    (Some(8), w!("Show status bar")),
    (None, w!("Navigation pane")),
    (Some(9), w!("Always show availability status")),
    (None, w!("Only in this app")),
    (Some(20), w!("Remember each folder's view settings")),
    (
        Some(10),
        w!("Show a calendar in the filters of date columns"),
    ),
    (Some(12), w!("Show a clicked link's folder in the tree too")),
    (Some(11), w!("Show the Quick access panel")),
];

const KEY: PCWSTR = w!("Software\\RS File Explorer");
const SHARE: PCWSTR = w!("ShareWithExplorer");
const CALENDAR: PCWSTR = w!("FilterCalendar");
const QUICK_ACCESS: PCWSTR = w!("QuickAccess");
const LINK_IN_TREE: PCWSTR = w!("QuickAccessInTree");
const OPEN_IN_OWN_WINDOW: PCWSTR = w!("OpenInOwnWindow");
const OPEN_WITH_SINGLE_CLICK: PCWSTR = w!("SingleClick");
const UNDERLINE: PCWSTR = w!("UnderlineAsBrowser");
const START_AT_HOME: PCWSTR = w!("StartAtHome");
const START_CLOUD: PCWSTR = w!("StartCloud");
const SHOW_RECENT: PCWSTR = w!("ShowRecent");
const SHOW_FREQUENT: PCWSTR = w!("ShowFrequent");
const NAVIGATION_PANE: PCWSTR = w!("NavigationPane");
const DETAILS_PANE: PCWSTR = w!("DetailsPane");
const COLUMNS: PCWSTR = w!("ColumnOrder");
const WIDTHS: PCWSTR = w!("ColumnWidths");
const VIEW: PCWSTR = w!("View");
const DRIVE_VIEW: PCWSTR = w!("DriveView");
const DRIVE_COLUMNS: PCWSTR = w!("DriveColumns");
const DRIVE_WIDTHS: PCWSTR = w!("DriveColumnWidths");
const HOME_CONTENT: PCWSTR = w!("HomeContent");
const FOLDER_VIEWS: PCWSTR = w!("FolderViews");
const SEARCH: PCWSTR = w!("SearchOptions");
const SPLITTER: PCWSTR = w!("SplitterPosition");

/// How wide the navigation pane is until the user drags the splitter, at 100% scaling.
const DEFAULT_SPLITTER: u32 = 300;
/// The same for the details pane.
const DETAILS_WIDTH: PCWSTR = w!("DetailsPaneWidth");
const DEFAULT_DETAILS_WIDTH: u32 = 280;

/// Where the last window was.
const WINDOW_PLACE: PCWSTR = w!("WindowPlace");

/// The settings every window of the app shares.
#[derive(Clone, Copy, PartialEq)]
pub struct Options {
    /// Those that File Explorer has too, and shares with the app unless `share` is off.
    pub explorer: ExplorerSettings,
    /// Use File Explorer's own values of the settings above, and change them there too. On
    /// unless turned off; the app then keeps values of its own.
    pub share: bool,
    /// Show a calendar in the filters of date columns.
    pub calendar: bool,
    /// Show the panel of Quick access links above the tree. On unless turned off.
    pub quick_access: bool,
    /// When a Quick access link is clicked, open the tree to its folder and highlight it
    /// there too. On unless turned off.
    pub link_in_tree: bool,
    /// Open a folder from the contents pane in a window of its own. Off unless turned on.
    /// Explorer has this too, but the two are separate.
    pub own_window: bool,
    /// Open an item in the contents pane with one click, and select it by pointing at it. Off
    /// unless turned on, and separate from Explorer's, like the next.
    pub single_click: bool,
    /// With `single_click`, underline names as the browser does links, and not only the one
    /// that is pointed at. Off unless turned on.
    pub underline_as_browser: bool,
    /// Start at the Home page, and not at This PC. On unless turned off, as in Explorer, whose
    /// own choice is separate.
    pub start_at_home: bool,
    /// The cloud to start at instead, by `Cloud::class`, for as long as it is set up.
    pub start_cloud: Option<u128>,
    /// What to show of Windows' lists of what was used. Separate from Explorer's own choices,
    /// though the lists are the same.
    pub privacy: Privacy,
    /// Show the pane on the left, with the Quick access links and the tree. On unless turned
    /// off, which is done from the View menu.
    pub navigation_pane: bool,
    /// Show the pane on the right, with the details of what is selected. Off unless turned on, as
    /// in Explorer, whose own choice is separate.
    pub details_pane: bool,
    /// Show each folder as it was shown last (see `folder_views.rs`), and not all of them in the
    /// same way. On unless turned off.
    pub folder_views: bool,
    /// The columns of the contents pane, picked from the menu on its headings and
    /// reordered by dragging them. With `folder_views`, only of folders without their own.
    pub columns: Columns,
    /// How wide the columns are.
    pub widths: Widths,
    /// The columns of This PC, which has its own, and how wide they are there.
    pub drive_columns: Columns,
    pub drive_widths: Widths,
}

/// Which of Windows' lists of what was used the app shows.
#[derive(Clone, Copy, PartialEq)]
pub struct Privacy {
    /// The recent files.
    pub recent: bool,
    /// The folders used often.
    pub frequent: bool,
}

impl Options {
    /// Reads the saved options, or the defaults for those that haven't been saved.
    pub fn load() -> Options {
        // A DWORD is read into the low half, which on Windows comes first.
        let number = |name| read(name, RRF_RT_REG_DWORD | RRF_RT_REG_QWORD).map(u64::from_le_bytes);
        let share = number(SHARE).is_none_or(|value| value != 0);
        Options {
            explorer: ExplorerSettings::load(share),
            share,
            calendar: number(CALENDAR).is_some_and(|value| value != 0),
            quick_access: number(QUICK_ACCESS).is_none_or(|value| value != 0),
            link_in_tree: number(LINK_IN_TREE).is_none_or(|value| value != 0),
            own_window: number(OPEN_IN_OWN_WINDOW).is_some_and(|value| value != 0),
            single_click: number(OPEN_WITH_SINGLE_CLICK).is_some_and(|value| value != 0),
            underline_as_browser: number(UNDERLINE).is_some_and(|value| value != 0),
            start_at_home: number(START_AT_HOME).is_none_or(|value| value != 0),
            start_cloud: read(START_CLOUD, RRF_RT_REG_BINARY)
                .map(u128::from_le_bytes)
                .filter(|&class| class != 0),
            privacy: Privacy {
                recent: number(SHOW_RECENT).is_none_or(|value| value != 0),
                frequent: number(SHOW_FREQUENT).is_none_or(|value| value != 0),
            },
            navigation_pane: number(NAVIGATION_PANE).is_none_or(|value| value != 0),
            details_pane: number(DETAILS_PANE).is_some_and(|value| value != 0),
            folder_views: number(FOLDER_VIEWS).is_none_or(|value| value != 0),
            columns: number(COLUMNS).map_or(Columns::default(), Columns::from_bits),
            widths: read(WIDTHS, RRF_RT_REG_BINARY).map_or(Widths::default(), Widths::from_bytes),
            drive_columns: number(DRIVE_COLUMNS)
                .map_or(Columns::for_drives(), Columns::from_drive_bits),
            drive_widths: read(DRIVE_WIDTHS, RRF_RT_REG_BINARY)
                .map_or(Widths::default(), Widths::from_bytes),
        }
    }

    /// Saves the app's own options and tells every window of the app to load them.
    /// Returns false if they couldn't be saved. See `save_shared` for the others.
    pub fn save(mut self) -> bool {
        let share = u32::from(self.share).to_le_bytes();
        let calendar = u32::from(self.calendar).to_le_bytes();
        let quick_access = u32::from(self.quick_access).to_le_bytes();
        let link_in_tree = u32::from(self.link_in_tree).to_le_bytes();
        let own_window = u32::from(self.own_window).to_le_bytes();
        let single_click = u32::from(self.single_click).to_le_bytes();
        let underline = u32::from(self.underline_as_browser).to_le_bytes();
        let start_at_home = u32::from(self.start_at_home).to_le_bytes();
        let start_cloud = self.start_cloud.unwrap_or(0).to_le_bytes();
        let show_recent = u32::from(self.privacy.recent).to_le_bytes();
        let show_frequent = u32::from(self.privacy.frequent).to_le_bytes();
        let navigation_pane = u32::from(self.navigation_pane).to_le_bytes();
        let details_pane = u32::from(self.details_pane).to_le_bytes();
        let folder_views = u32::from(self.folder_views).to_le_bytes();
        // The settings first, so that a window that sees `SHARE` off finds them.
        let saved = (self.share || self.explorer.save_own())
            && write(SHARE, REG_DWORD, &share)
            && write(CALENDAR, REG_DWORD, &calendar)
            && write(QUICK_ACCESS, REG_DWORD, &quick_access)
            && write(LINK_IN_TREE, REG_DWORD, &link_in_tree)
            && write(OPEN_IN_OWN_WINDOW, REG_DWORD, &own_window)
            && write(OPEN_WITH_SINGLE_CLICK, REG_DWORD, &single_click)
            && write(UNDERLINE, REG_DWORD, &underline)
            && write(START_AT_HOME, REG_DWORD, &start_at_home)
            && write(START_CLOUD, REG_BINARY, &start_cloud)
            && write(SHOW_RECENT, REG_DWORD, &show_recent)
            && write(SHOW_FREQUENT, REG_DWORD, &show_frequent)
            && write(NAVIGATION_PANE, REG_DWORD, &navigation_pane)
            && write(DETAILS_PANE, REG_DWORD, &details_pane)
            && write(FOLDER_VIEWS, REG_DWORD, &folder_views)
            && write(COLUMNS, REG_QWORD, &self.columns.bits().to_le_bytes())
            // An older version of the app can't read more than it had columns.
            && write(WIDTHS, REG_BINARY, &self.widths.to_bytes()[..Widths::FOLDER_BYTES])
            && write(DRIVE_COLUMNS, REG_QWORD, &self.drive_columns.drive_bits().to_le_bytes())
            && write(DRIVE_WIDTHS, REG_BINARY, &self.drive_widths.to_bytes());
        if saved {
            unsafe { PostMessageW(HWND_BROADCAST, changed_message(), 0, 0) };
        }
        saved
    }

    /// Saves what was changed from `old` of the settings shared with File Explorer, if they are
    /// shared. Returns false if any couldn't be saved.
    pub fn save_shared(self, old: Options) -> bool {
        if !self.share {
            return true;
        }
        // If they weren't shared before, only Explorer's own values say what is different.
        self.explorer.save(if old.share {
            old.explorer
        } else {
            ExplorerSettings::load(true)
        })
    }

    /// The same options, but with what was picked on a tab of the dialog, as
    /// `WM_OPTIONS_PICKED` gives it.
    pub fn with_picked(mut self, bits: isize, on_tab: isize) -> Options {
        for (on, bit) in self.ticks().into_iter().zip(0..) {
            if on_tab >> bit & 1 != 0 {
                *on = bits >> bit & 1 != 0;
            }
        }
        if on_tab >> START_SHIFT & START_MASK != 0 {
            let place = (bits >> START_SHIFT & START_MASK) as usize;
            let cloud = place.checked_sub(START_CHOICES.len());
            self.start_cloud = CLOUDS.with_borrow(|clouds| Some(clouds.get(cloud?)?.1));
        }
        self
    }

    /// What can be picked in the dialog, in the order that `LISTED` counts in.
    fn ticks(&mut self) -> [&mut bool; 21] {
        let [a, b, c, d, e, f, g, h, i, j] = self.explorer.all();
        let own = [
            &mut self.calendar,
            &mut self.quick_access,
            &mut self.link_in_tree,
            &mut self.share,
            &mut self.own_window,
            &mut self.single_click,
            &mut self.underline_as_browser,
            &mut self.start_at_home,
            &mut self.privacy.recent,
            &mut self.privacy.frequent,
            &mut self.folder_views,
        ];
        let [k, l, m, n, o, p, q, r, s, t, u] = own;
        [
            a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r, s, t, u,
        ]
    }
}

/// Which names are underlined in the contents pane.
#[derive(Clone, Copy, PartialEq)]
pub enum Underline {
    No,
    /// The one that is pointed at.
    Pointed,
    All,
}

impl Options {
    pub fn underline(&self) -> Underline {
        if !self.single_click {
            return Underline::No;
        }
        if !self.underline_as_browser {
            return Underline::Pointed;
        }
        // Explorer asks Internet Explorer's setting, which is still in Internet Options, and
        // then the computer's, which an administrator can set. Without either, all are.
        let key = w!("Software\\Microsoft\\Internet Explorer\\Main");
        let links = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .find_map(|root| read_in::<16>(root, key, w!("Anchor Underline"), RRF_RT_REG_SZ));
        // The first letter of yes, hover or no is enough.
        match links.map(|value| value[0].to_ascii_lowercase()) {
            Some(b'n') => Underline::No,
            Some(b'h') => Underline::Pointed,
            _ => Underline::All,
        }
    }
}

/// The settings that are File Explorer's own, on the Advanced settings list of its Folder
/// Options. While `Options::share` is on, a change made there applies here too, and the other way
/// round. While it is off, the app has values of its own, in its own registry key but with
/// Explorer's names and numbers.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct ExplorerSettings {
    pub show_hidden: bool,
    /// Leave out Windows' own files, such as desktop.ini, even when showing hidden ones.
    pub hide_protected: bool,
    /// Leave out the extensions of file types that Windows knows.
    pub hide_extensions: bool,
    /// Leave out card readers and the like with nothing in them.
    pub hide_empty_drives: bool,
    /// Show icons in place of thumbnails.
    pub icons_only: bool,
    /// Show the names of encrypted and compressed files in color.
    pub color: bool,
    /// Less space between the items in both panes. Also on the View menu, as in Explorer.
    pub compact: bool,
    /// Show the folder's whole path in the title bar.
    pub full_path: bool,
    pub status_bar: bool,
    /// Show in the navigation pane too whether folders in OneDrive are on this device.
    pub cloud_states: bool,
}

impl ExplorerSettings {
    /// Explorer's, or else the app's own. Those that the app has none of yet start as Explorer's.
    fn load(shared: bool) -> ExplorerSettings {
        let mut settings = ExplorerSettings::default();
        for (value, setting) in settings.all().into_iter().zip(&EXPLORER_SETTINGS) {
            let own = if shared { None } else { setting.is_on_in(KEY) };
            *value = own.unwrap_or_else(|| setting.is_on());
        }
        settings
    }

    /// Saves all of them as the app's own. Returns false if any couldn't be saved.
    fn save_own(&mut self) -> bool {
        let mut values = self.all().into_iter().zip(&EXPLORER_SETTINGS);
        values.all(|(value, setting)| setting.set_in(KEY, *value))
    }

    /// As bits, in the order of `Options::ticks`.
    fn bits(mut self) -> isize {
        let values = self.all().into_iter().zip(0..);
        values.map(|(on, bit)| isize::from(*on) << bit).sum()
    }

    /// In the order of `EXPLORER_SETTINGS`.
    fn all(&mut self) -> [&mut bool; 10] {
        [
            &mut self.show_hidden,
            &mut self.hide_protected,
            &mut self.hide_extensions,
            &mut self.hide_empty_drives,
            &mut self.icons_only,
            &mut self.color,
            &mut self.compact,
            &mut self.full_path,
            &mut self.status_bar,
            &mut self.cloud_states,
        ]
    }

    /// Saves those that differ from `old` as Explorer's, and has the open Explorer windows use them. The
    /// others are left alone, as Explorer may have changed them meanwhile. The app's windows
    /// notice by themselves (see `watch_explorer`). Returns false if any couldn't be saved.
    fn save(mut self, mut old: ExplorerSettings) -> bool {
        if self == old {
            return true;
        }
        let mut saved = true;
        let values = self.all().into_iter().zip(old.all());
        for ((new, old), setting) in values.zip(&EXPLORER_SETTINGS) {
            if new != old {
                saved &= setting.set(*new);
            }
        }
        // What Refresh on its menu sent when it had one. It reads the settings again for it.
        const REFRESH: WPARAM = 41504;
        let mut window = null_mut();
        loop {
            window = unsafe { FindWindowExW(null_mut(), window, w!("CabinetWClass"), null()) };
            if window.is_null() {
                return saved;
            }
            unsafe { PostMessageW(window, WM_COMMAND, REFRESH, 0) };
        }
    }

    pub fn hidden_items(&self) -> HiddenItems {
        HiddenItems::from_settings(self.show_hidden, self.hide_protected)
    }
}

/// Starts a thread that sends `window` the `changed_message` when Explorer's settings change,
/// whoever changes them.
pub fn watch_explorer(window: HWND) {
    let window = window as usize;
    std::thread::spawn(move || unsafe {
        let mut keys: Vec<HKEY> = Vec::new();
        let mut events: Vec<HANDLE> = Vec::new();
        let watch = |key, event| {
            RegNotifyChangeKeyValue(key, 0, REG_NOTIFY_CHANGE_LAST_SET, event, 1) == ERROR_SUCCESS
        };
        for name in [ADVANCED, CABINET] {
            // Made if it isn't there, as it may not be until Folder Options is first used.
            let mut key: HKEY = null_mut();
            let opened = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                name,
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_NOTIFY,
                null(),
                &mut key,
                null_mut(),
            );
            if opened != ERROR_SUCCESS {
                continue;
            }
            let event = CreateEventW(null(), 0, 0, null());
            if watch(key, event) {
                keys.push(key);
                events.push(event);
            }
        }
        if events.is_empty() {
            return;
        }
        // They may have changed since the window read them.
        PostMessageW(window as HWND, changed_message(), 0, 0);
        loop {
            let which = WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, INFINITE);
            let which = which.wrapping_sub(WAIT_OBJECT_0) as usize;
            // Watched again before they are read, so that no change is missed.
            if which >= keys.len() || !watch(keys[which], events[which]) {
                return;
            }
            PostMessageW(window as HWND, changed_message(), 0, 0);
        }
    });
}

/// The view last picked in any window, which new windows start with, or with
/// `Options::folder_views`, folders without a view of their own. It isn't one of the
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

/// The view last picked in This PC, which has its own. Tiles until then, as in Explorer.
pub fn load_drive_view() -> View {
    read(DRIVE_VIEW, RRF_RT_REG_DWORD)
        .and_then(|value| View::from_number(u32::from_le_bytes(value).into()))
        .unwrap_or(View::Tiles)
}

pub fn save_drive_view(view: View) {
    // As in `save_view`.
    write(DRIVE_VIEW, REG_DWORD, &(view as u32).to_le_bytes());
}

/// Whether the Home page was last seen in the content view, and not in tiles.
pub fn load_home_content() -> bool {
    read(HOME_CONTENT, RRF_RT_REG_DWORD).is_some_and(|value| u32::from_le_bytes(value) != 0)
}

pub fn save_home_content(content: bool) {
    // As in `save_view`.
    write(HOME_CONTENT, REG_DWORD, &u32::from(content).to_le_bytes());
}

/// The colour that Windows gives what is picked in light windows, which goes with the accent colour
/// chosen in its settings. A little lighter while the mouse is on it.
pub fn accent(hot: bool) -> COLORREF {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent");
    // Eight shades, from light to dark, with the accent colour itself fourth.
    let shades: Option<[u8; 32]> = read_from(key, w!("AccentPalette"), RRF_RT_REG_BINARY);
    let shade = shades.map_or([0x00, 0x67, 0xC0], |all| [all[16], all[17], all[18]]);
    let [red, green, blue] = shade.map(|part| match hot {
        true => u32::from(part) + (0xFF - u32::from(part)) / 10,
        false => u32::from(part),
    });
    blue << 16 | green << 8 | red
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

/// One of Windows' own settings, which Explorer uses and changes too.
pub struct WindowsSetting {
    key: PCWSTR,
    name: PCWSTR,
    on: u32,
    off: u32,
    /// When it was never changed.
    default: bool,
}

const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
const CABINET: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\CabinetState");

const fn setting(
    key: PCWSTR,
    name: PCWSTR,
    (on, off): (u32, u32),
    default: bool,
) -> WindowsSetting {
    WindowsSetting {
        key,
        name,
        on,
        off,
        default,
    }
}

/// In the order of `ExplorerSettings::all`.
const EXPLORER_SETTINGS: [WindowsSetting; 10] = [
    setting(ADVANCED, w!("Hidden"), (1, 2), false),
    setting(ADVANCED, w!("ShowSuperHidden"), (0, 1), true),
    setting(ADVANCED, w!("HideFileExt"), (1, 0), true),
    setting(ADVANCED, w!("HideDrivesWithNoMedia"), (1, 0), true),
    setting(ADVANCED, w!("IconsOnly"), (1, 0), false),
    setting(ADVANCED, w!("ShowEncryptCompressedColor"), (1, 0), false),
    setting(ADVANCED, w!("UseCompactMode"), (1, 0), false),
    setting(CABINET, w!("FullPath"), (1, 0), false),
    setting(ADVANCED, w!("ShowStatusBar"), (1, 0), true),
    setting(ADVANCED, w!("NavPaneShowAllCloudStates"), (1, 0), false),
];

// The search settings are also on the Search tab of Explorer's Folder Options, and some on its
// Search options. The part of Windows that searches reads them itself, at the start of each
// search. All but `NO_INDEX` are for folders that aren't indexed.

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

const SEARCH_PREFERENCES: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Search\\Preferences");

/// Also look in Windows' and programs' own folders when searching the drive they are on.
pub const SYSTEM_FILES: WindowsSetting =
    setting(SEARCH_PREFERENCES, w!("SystemFolders"), (1, 0), true);

/// Also look inside ZIP files and the like.
pub const ARCHIVES: WindowsSetting =
    setting(SEARCH_PREFERENCES, w!("ArchivedFiles"), (1, 0), false);

/// Go through the files even where there is an index.
const NO_INDEX: WindowsSetting = setting(SEARCH_PREFERENCES, w!("WholeFileSystem"), (1, 0), false);

impl WindowsSetting {
    pub fn is_on(&self) -> bool {
        self.is_on_in(self.key).unwrap_or(self.default)
    }

    /// The same for what is in another key, if it is there.
    fn is_on_in(&self, key: PCWSTR) -> Option<bool> {
        read_from(key, self.name, RRF_RT_REG_DWORD)
            .map(|value| u32::from_le_bytes(value) == self.on)
    }

    /// Returns false if it couldn't be changed.
    pub fn set(&self, on: bool) -> bool {
        self.set_in(self.key, on)
    }

    fn set_in(&self, key: PCWSTR, on: bool) -> bool {
        let value = if on { self.on } else { self.off };
        write_to(key, self.name, REG_DWORD, &value.to_le_bytes())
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

/// How wide the details pane is, in the same way.
pub fn load_details_width(scale: f32) -> i32 {
    let width = read(DETAILS_WIDTH, RRF_RT_REG_DWORD);
    let width = width.map_or(DEFAULT_DETAILS_WIDTH, u32::from_le_bytes);
    (width as f32 * scale).round() as i32
}

pub fn save_details_width(pixels: i32, scale: f32) {
    let width = (pixels as f32 / scale).round() as u32;
    write(DETAILS_WIDTH, REG_DWORD, &width.to_le_bytes());
}

/// Where the last window that was closed was, or the one that this one was opened from.
pub fn load_window_place() -> Option<WindowPlace> {
    WindowPlace::from_bytes(&read(WINDOW_PLACE, RRF_RT_REG_BINARY)?)
}

pub fn save_window_place(place: WindowPlace) {
    // Not worth a message if it can't be saved.
    write(WINDOW_PLACE, REG_BINARY, &place.to_bytes());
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
    read_in(HKEY_CURRENT_USER, key, name, kinds)
}

/// The same, from any key.
fn read_in<const N: usize>(
    root: HKEY,
    key: PCWSTR,
    name: PCWSTR,
    kinds: REG_ROUTINE_FLAGS,
) -> Option<[u8; N]> {
    let mut value = [0u8; N];
    let mut size = N as u32;
    let result = unsafe {
        RegGetValueW(
            root,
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

/// Saves what is different of what was picked on the Search tab, as `WM_OPTIONS_PICKED` gives it.
/// None if that was on another tab, or else whether it could all be saved.
pub fn save_searching(bits: isize, on_tab: isize) -> Option<bool> {
    let mut saved = None;
    for (bit, _, setting) in SEARCH_BOXES {
        if on_tab >> bit & 1 != 0 {
            let on = bits >> bit & 1 != 0;
            let done = setting.is_on() == on || setting.set(on);
            saved = Some(done && saved != Some(false));
        }
    }
    saved
}

/// Sent to the window that shows the dialog when OK or Apply is clicked, for each tab with
/// something changed. `wparam` has a bit for each option that is on, and `lparam` one for each
/// that the tab has (see `Options::with_picked` and `save_searching`).
pub const WM_OPTIONS_PICKED: u32 = WM_APP + 15;
/// Sent to the same window when Clear is clicked, which doesn't wait for OK, as in Explorer.
pub const WM_CLEAR_HISTORY: u32 = WM_APP + 16;
/// Sent to the same window to ask whether the folder it shows has a look that can be given to others,
/// with `VIEWS_ASK`, and for Apply to Folders and Reset Folders, which don't wait for OK either.
pub const WM_FOLDER_VIEWS: u32 = WM_APP + 26;
pub const VIEWS_ASK: usize = 0;
pub const VIEWS_APPLY: usize = 1;
pub const VIEWS_RESET: usize = 2;

thread_local! {
    /// The clouds that the dialog has in the list of what to open to: names and classes. Kept
    /// here, as those of the window could change while the dialog is open.
    static CLOUDS: RefCell<Vec<(String, u128)>> = const { RefCell::new(Vec::new()) };
}

/// Shows the Folder Options dialog over `owner`, until it is closed. The app can be opened to any
/// of `clouds`, given by their names and classes.
pub fn show_dialog(owner: HWND, mut options: Options, mut clouds: Vec<(String, u128)>) {
    clouds.truncate(START_MASK as usize + 1 - START_CHOICES.len());
    let classes: Vec<u128> = clouds.iter().map(|&(_, class)| class).collect();
    let start = start_choice(options.start_at_home, options.start_cloud, &classes);
    CLOUDS.set(clouds);
    let ticked = options.ticks().into_iter().zip(0..);
    let mut bits: isize = ticked.map(|(on, bit)| isize::from(*on) << bit).sum();
    for (bit, _, setting) in SEARCH_BOXES {
        bits |= isize::from(setting.is_on()) << bit;
    }
    bits |= (start as isize) << START_SHIFT;
    let app = unsafe { GetModuleHandleW(null()) };
    let mut pages = [GENERAL, VIEW_TAB, SEARCH_TAB].map(|template| PROPSHEETPAGEW {
        dwSize: size_of::<PROPSHEETPAGEW>() as u32,
        hInstance: app,
        Anonymous1: PROPSHEETPAGEW_0 {
            pszTemplate: template,
        },
        pfnDlgProc: Some(page_proc),
        lParam: bits,
        ..Default::default()
    });
    let mut sheet = PROPSHEETHEADERW_V2 {
        dwSize: size_of::<PROPSHEETHEADERW_V2>() as u32,
        dwFlags: PSH_PROPSHEETPAGE | PSH_NOCONTEXTHELP,
        hwndParent: owner,
        hInstance: app,
        pszCaption: w!("Folder Options"),
        nPages: pages.len() as u32,
        Anonymous3: PROPSHEETHEADERW_V2_2 {
            ppsp: pages.as_mut_ptr(),
        },
        ..Default::default()
    };
    unsafe { PropertySheetW(&mut sheet) };
}

/// Whether a tab has this control, by which the tabs are told apart.
fn has(page: HWND, control: i32) -> bool {
    unsafe { !GetDlgItem(page, control).is_null() }
}

/// The bits of the options that are on, on one tab, and of those that the tab has.
fn read_page(page: HWND) -> (isize, isize) {
    if has(page, LIST) {
        let list = unsafe { GetDlgItem(page, LIST) };
        let listed = LISTED.iter().filter_map(|&(bit, _)| bit);
        return (read_list(list), listed.map(|bit| 1 << bit).sum());
    }
    let choices = CHOICES.iter().map(|&(bit, on, _)| (bit, on));
    let boxes = SEARCH_BOXES.iter().map(|&(bit, on, _)| (bit, on));
    let mut bits = (0, 0);
    for (bit, button) in choices.chain(boxes).chain(PRIVACY_BOXES) {
        if has(page, button) {
            let picked = unsafe { IsDlgButtonChecked(page, button) } == BST_CHECKED;
            bits.0 |= isize::from(picked) << bit;
            bits.1 |= 1 << bit;
        }
    }
    if has(page, START) {
        let place = unsafe { SendDlgItemMessageW(page, START, CB_GETCURSEL, 0, 0) }.max(0);
        // Home also takes the place of a cloud that is no longer there.
        bits.0 |= isize::from(place != 1) << START_HOME_BIT | place << START_SHIFT;
        bits.1 |= 1 << START_HOME_BIT | START_MASK << START_SHIFT;
    }
    bits
}

/// Ticks an item of the View tab's list, or takes its tick away.
fn set_tick(list: HWND, item: HTREEITEM, on: bool) {
    // The pictures of the boxes are counted from 1.
    set_box(list, item, 1 + u32::from(on));
}

/// Gives an item one of the pictures of a box, or none for 0.
fn set_box(list: HWND, item: HTREEITEM, picture: u32) {
    let mut tv: TVITEMW = unsafe { std::mem::zeroed() };
    tv.mask = TVIF_STATE;
    tv.hItem = item;
    tv.stateMask = TVIS_STATEIMAGEMASK;
    tv.state = picture << 12;
    unsafe { SendMessageW(list, TVM_SETITEMW, 0, &tv as *const _ as isize) };
}

fn is_ticked(list: HWND, item: HTREEITEM) -> bool {
    let mask = TVIS_STATEIMAGEMASK as isize;
    let state = unsafe { SendMessageW(list, TVM_GETITEMSTATE, item as usize, mask) };
    state & mask == 2 << 12
}

fn fill_list(list: HWND, bits: isize) {
    unsafe {
        // The boxes don't work if the list is made with this style.
        let style = GetWindowLongPtrW(list, GWL_STYLE) | TVS_CHECKBOXES as isize;
        SetWindowLongPtrW(list, GWL_STYLE, style);
        SetWindowLongPtrW(list, GWLP_USERDATA, bits >> SHARE_BIT & 1); // for show_shared
        let mut heading = 0;
        for (bit, text) in LISTED {
            let mut insert: TVINSERTSTRUCTW = std::mem::zeroed();
            insert.hParent = if bit.is_some() { heading } else { TVI_ROOT };
            insert.hInsertAfter = TVI_LAST;
            insert.Anonymous.item.mask = TVIF_TEXT | TVIF_PARAM | TVIF_STATE;
            insert.Anonymous.item.pszText = text as *mut u16;
            insert.Anonymous.item.lParam = bit.unwrap_or(-1);
            insert.Anonymous.item.state = TVIS_EXPANDED;
            insert.Anonymous.item.stateMask = TVIS_EXPANDED;
            let item = SendMessageW(list, TVM_INSERTITEMW, 0, &insert as *const _ as isize);
            match bit {
                Some(bit) => set_tick(list, item, bits >> bit & 1 != 0),
                None => {
                    set_box(list, item, 0);
                    heading = item;
                }
            }
        }
    }
}

/// The items of the list that have a box, with their bits.
fn list_items(list: HWND) -> impl Iterator<Item = (isize, HTREEITEM)> {
    let next = move |which: u32, item| unsafe {
        SendMessageW(list, TVM_GETNEXTITEM, which as usize, item)
    };
    let mut following = next(TVGN_ROOT, 0);
    // As nothing is closed, the next one in sight is the next in the list.
    LISTED.into_iter().filter_map(move |(bit, _)| {
        let item = following;
        following = next(TVGN_NEXTVISIBLE, item);
        Some((bit?, item))
    })
}

/// The bits of the items that are ticked.
fn read_list(list: HWND) -> isize {
    list_items(list)
        .map(|(bit, item)| isize::from(is_ticked(list, item)) << bit)
        .sum()
}

/// If the tick for sharing the settings with File Explorer has changed, shows the values that
/// they then have: Explorer's or the app's own. Those changed in the dialog stay as picked.
fn show_shared(list: HWND) {
    let bits = read_list(list);
    let share = bits >> SHARE_BIT & 1;
    // The list remembers what the tick was.
    if unsafe { SetWindowLongPtrW(list, GWLP_USERDATA, share) } == share {
        return;
    }
    let [from, to] = [share == 0, share != 0].map(|shared| ExplorerSettings::load(shared).bits());
    let settings = (1 << EXPLORER_SETTINGS.len()) - 1;
    let picked = switch_ticks(bits & settings, from, to);
    for (bit, item) in list_items(list) {
        if settings >> bit & 1 != 0 {
            set_tick(list, item, picked >> bit & 1 != 0);
        }
    }
}

/// Sets a picture on the General tab to an icon of shell32.dll, or takes it away.
fn set_picture(page: HWND, picture: i32, name: Option<PCWSTR>) {
    unsafe {
        let icon = name.map_or(null_mut(), |name| {
            let size = GetSystemMetricsForDpi(SM_CXICON, GetDpiForWindow(page));
            let shell = GetModuleHandleW(w!("shell32.dll"));
            LoadImageW(shell, name, IMAGE_ICON, size, size, 0)
        });
        let set = (STM_SETIMAGE, IMAGE_ICON as usize, icon as isize);
        let old = SendDlgItemMessageW(page, picture, set.0, set.1, set.2);
        if old != 0 {
            DestroyIcon(old as HICON);
        }
    }
}

/// Makes the General tab show what goes with the choices picked on it: the pictures, and
/// whether there is a choice of underlines.
fn show_choices(page: HWND, bits: isize) {
    let icon = |bit, on, off| Some(if bits >> bit & 1 != 0 { on } else { off });
    let window = icon(OWN_WINDOW_BIT, WINDOWS_ICON, ONE_WINDOW_ICON);
    set_picture(page, WINDOW_PICTURE, window);
    set_picture(
        page,
        CLICK_PICTURE,
        icon(SINGLE_CLICK_BIT, HAND_ICON, ARROW_ICON),
    );
    for button in [UNDERLINE_AS_BROWSER, UNDERLINE_POINTED] {
        let single = bits >> SINGLE_CLICK_BIT & 1;
        unsafe { EnableWindow(GetDlgItem(page, button), single as i32) };
    }
}

/// Posted to a tab when a tick may have changed, for when the list is done with the click or key.
const WM_TICKED: u32 = WM_APP;

/// Handles the messages of all the tabs. Each keeps the bits of what the window was last given.
unsafe extern "system" fn page_proc(page: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    unsafe {
        let list = GetDlgItem(page, LIST);
        let is_general = has(page, SAME_WINDOW);
        let sheet = GetParent(page);
        match msg {
            WM_INITDIALOG => {
                let bits = (*(lparam as *const PROPSHEETPAGEW)).lParam;
                if is_general {
                    for (bit, on, off) in CHOICES {
                        let picked = if bits >> bit & 1 != 0 { on } else { off };
                        CheckDlgButton(page, picked, BST_CHECKED);
                    }
                    for (bit, button) in PRIVACY_BOXES {
                        CheckDlgButton(page, button, (bits >> bit & 1) as u32);
                    }
                    set_picture(page, PRIVACY_PICTURE, Some(PRIVACY_ICON));
                    for text in START_CHOICES {
                        SendDlgItemMessageW(page, START, CB_ADDSTRING, 0, text as isize);
                    }
                    CLOUDS.with_borrow(|clouds| {
                        for (name, _) in clouds {
                            let name = wide(name);
                            let text = name.as_ptr() as isize;
                            SendDlgItemMessageW(page, START, CB_ADDSTRING, 0, text);
                        }
                    });
                    let start = (bits >> START_SHIFT & START_MASK) as usize;
                    SendDlgItemMessageW(page, START, CB_SETCURSEL, start, 0);
                    show_choices(page, bits);
                } else if !list.is_null() {
                    fill_list(list, bits);
                    set_picture(page, VIEWS_PICTURE, Some(VIEWS_ICON));
                    let window = GetWindow(sheet, GW_OWNER);
                    let can_use = SendMessageW(window, WM_FOLDER_VIEWS, VIEWS_ASK, 0) as i32;
                    for button in [APPLY_TO_FOLDERS, RESET_FOLDERS] {
                        EnableWindow(GetDlgItem(page, button), can_use);
                    }
                } else {
                    for (bit, button, _) in SEARCH_BOXES {
                        CheckDlgButton(page, button, (bits >> bit & 1) as u32);
                    }
                }
                SetWindowLongPtrW(page, DWLP_USER, read_page(page).0);
                1
            }
            // Windows has Enter press a button of the tab that had the focus before. It is for OK.
            WM_COMMAND
                if [CLEAR, APPLY_TO_FOLDERS, RESET_FOLDERS].contains(&(wparam as i32))
                    && GetFocus() != lparam as HWND
                    && GetKeyState(VK_RETURN.into()) < 0 =>
            {
                PostMessageW(sheet, PSM_PRESSBUTTON, PSBTN_OK as usize, 0);
                1
            }
            // The high half is what happened to the button: 0 for a click.
            WM_COMMAND if wparam == CLEAR as usize => {
                SendMessageW(GetWindow(sheet, GW_OWNER), WM_CLEAR_HISTORY, 0, 0);
                1
            }
            WM_COMMAND if [APPLY_TO_FOLDERS, RESET_FOLDERS].contains(&(wparam as i32)) => {
                let (question, what) = match wparam as i32 {
                    APPLY_TO_FOLDERS => (
                        w!(
                            "Do you want all folders of this type to match this folder's view settings?"
                        ),
                        VIEWS_APPLY,
                    ),
                    _ => (
                        w!(
                            "Do you want to reset all folders of this type to the default view settings?"
                        ),
                        VIEWS_RESET,
                    ),
                };
                let look = MB_YESNO | MB_ICONINFORMATION;
                if MessageBoxW(sheet, question, w!("Folder Views"), look) == IDYES {
                    SendMessageW(GetWindow(sheet, GW_OWNER), WM_FOLDER_VIEWS, what, 0);
                }
                1
            }
            // Makes Apply available if there is something to apply.
            WM_TICKED | WM_COMMAND => {
                if !list.is_null() {
                    show_shared(list);
                }
                let bits = read_page(page).0;
                if is_general {
                    show_choices(page, bits);
                }
                let changed = bits != GetWindowLongPtrW(page, DWLP_USER);
                let message = if changed { PSM_CHANGED } else { PSM_UNCHANGED };
                SendMessageW(sheet, message, page as usize, 0);
                1
            }
            WM_DESTROY if is_general => {
                set_picture(page, WINDOW_PICTURE, None);
                set_picture(page, CLICK_PICTURE, None);
                set_picture(page, PRIVACY_PICTURE, None);
                1
            }
            WM_DESTROY if !list.is_null() => {
                set_picture(page, VIEWS_PICTURE, None);
                1
            }
            WM_NOTIFY => {
                let refuse = match (*(lparam as *const NMHDR)).code {
                    // OK or Apply was clicked.
                    PSN_APPLY => {
                        let (bits, on_tab) = read_page(page);
                        if SetWindowLongPtrW(page, DWLP_USER, bits) != bits {
                            let window = GetWindow(sheet, GW_OWNER);
                            SendMessageW(window, WM_OPTIONS_PICKED, bits as usize, on_tab);
                        }
                        false
                    }
                    // A click on the text ticks it too, as in Explorer. The list itself only
                    // sees to the boxes and the space bar.
                    NM_CLICK | NM_DBLCLK if wparam == LIST as usize => {
                        let mut hit: TVHITTESTINFO = std::mem::zeroed();
                        GetCursorPos(&mut hit.pt);
                        ScreenToClient(list, &mut hit.pt);
                        let hit_ref = &mut hit as *mut _ as isize;
                        let item = SendMessageW(list, TVM_HITTEST, 0, hit_ref);
                        if item != 0 && hit.flags & TVHT_ONITEMLABEL != 0 {
                            set_tick(list, item, !is_ticked(list, item));
                        }
                        PostMessageW(page, WM_TICKED, 0, 0);
                        false
                    }
                    TVN_KEYDOWN => {
                        PostMessageW(page, WM_TICKED, 0, 0);
                        false
                    }
                    // Starts in the list, not on the first button, which Enter would press.
                    PSN_QUERYINITIALFOCUS if !list.is_null() => {
                        SetWindowLongPtrW(page, DWLP_MSGRESULT as i32, list as isize);
                        return 1;
                    }
                    // So a button used before shouldn't look as if Enter presses it.
                    NM_SETFOCUS if wparam == LIST as usize => {
                        for button in [APPLY_TO_FOLDERS, RESET_FOLDERS] {
                            let button = GetDlgItem(page, button);
                            PostMessageW(button, BM_SETSTYLE, BS_PUSHBUTTON as usize, 1);
                        }
                        PostMessageW(sheet, DM_SETDEFID, IDOK as usize, 0);
                        false
                    }
                    // The headings can't be closed,
                    TVN_ITEMEXPANDINGW => true,
                    // or ticked.
                    TVN_ITEMCHANGINGW => {
                        let change = &*(lparam as *const NMTVITEMCHANGE);
                        change.lParam < 0 && change.uStateNew & TVIS_STATEIMAGEMASK != 0
                    }
                    _ => return 0,
                };
                SetWindowLongPtrW(page, DWLP_MSGRESULT as i32, refuse as isize);
                1
            }
            _ => 0,
        }
    }
}

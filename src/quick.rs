//! Windows' own Quick access list: reading what is pinned to it, pinning and unpinning, and
//! hearing when it changes. Nothing is stored by the app, so its panel and Explorer's
//! always hold the same links. Also reads what else is on Explorer's Home page: the folders
//! used often, the recent files and the favourites, which are files pinned in the same way.
//!
//! Windows has no documented calls for this. The links are read as the items of two shell
//! folders, and pinned with the commands behind Explorer's own right-click menu.

use std::ffi::c_void;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::Registry::HKEY_CLASSES_ROOT;
use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR, PWSTR, w};

use crate::com::{Com, create, get, get_text, method, wide_path};
use crate::fs_model::{self, Entry, HiddenItems, QuickChange};
use crate::jump_list;
use crate::options::Privacy;
use crate::recycle;
use crate::registry;
use crate::search;
use crate::win;

/// The pinned and often used folders. Can hold a pinned Desktop that Explorer doesn't show,
/// so it is only used to look up, pin and unpin.
const FOLDERS: PCWSTR = w!("shell:::{3936E9E4-D92C-4EEE-A85A-BC16D5EA0819}");
/// Quick access as Explorer shows it, with the pinned folders in their order.
/// Also holds the rest of Explorer's Home page: folders used often, recent files, the latest
/// first, and before them the favourites, the oldest first.
const HOME: PCWSTR = w!("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}");

pub const IID_ISHELLITEM2: GUID = GUID::from_u128(0x7e9fb0d3_919f_4307_ab2e_9b1860310c93);
const IID_IENUMSHELLITEMS: GUID = GUID::from_u128(0x70629033_e363_4a28_a567_0db78006e6d7);
const IID_IAPPLICATIONDESTINATIONS: GUID = GUID::from_u128(0x12337d35_94c6_48a0_bce7_6a9c69d4d600);
/// System.Home.IsPinned
const IS_PINNED: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x30c8eef4_a832_41e2_ab32_e3c3ca28fd29),
    pid: 4,
};
const DATE_ACCESSED: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac),
    pid: 16,
};
/// System.Home.Grouping of a recent file or a favourite. The folders have 1.
const RECENT: i32 = 3;
pub const SFGAO_STREAM: u32 = 0x0040_0000;
pub const SFGAO_FOLDER: u32 = 0x2000_0000;

/// The two kinds of things that are pinned.
#[derive(Clone, Copy, PartialEq)]
pub enum Pins {
    /// Folders, to Quick access.
    Folders,
    /// Files, which are then favourites.
    Favourites,
}

impl Pins {
    /// The shell folder to look them up in.
    fn list(self) -> PCWSTR {
        match self {
            Pins::Folders => FOLDERS,
            Pins::Favourites => HOME,
        }
    }

    /// Explorer's command that pins and unpins them, and the class that has it in the registry.
    fn command(self) -> (PCWSTR, PCWSTR) {
        match self {
            Pins::Folders => (w!("pintohome"), w!("Folder")),
            Pins::Favourites => (w!("pintohomefile"), w!("*")),
        }
    }
}

/// Whether Windows has favourites. Windows 10 doesn't.
pub fn has_favourites() -> bool {
    !registry::subkeys(HKEY_CLASSES_ROOT, "*\\shell\\pintohomefile").is_empty()
}

/// A folder or drive in Quick access.
#[derive(Clone, PartialEq)]
pub struct QuickLink {
    /// As the shell shows it, which for "Documents" and such may not be the folder's name.
    pub name: String,
    pub path: PathBuf,
    /// In the system image list.
    pub icon: i32,
    /// Or else there because it is used often.
    pub pinned: bool,
    /// Where it is, in Explorer's words: "Stored locally", say.
    pub location: String,
    /// When the folder was last used, as a FILETIME. 0 if it isn't known, or not yet.
    pub accessed: u64,
}

/// An IShellItem2.
struct Item(Com);

impl Item {
    /// IShellItem::GetDisplayName
    fn text(&self, kind: SIGDN) -> Option<String> {
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, SIGDN, *mut PWSTR) -> HRESULT =
                method(self.0.0, 5);
            get_text(|text| get(self.0.0, kind, text))
        }
    }

    /// Its path, if it is on a disk or the network. Windows doesn't count a computer in Network as
    /// such, and only has another kind of name for it.
    fn path(&self) -> Option<String> {
        self.text(SIGDN_FILESYSPATH).or_else(|| {
            let name = self.text(SIGDN_DESKTOPABSOLUTEPARSING)?;
            fs_model::server_from_shell(&name).map(str::to_owned)
        })
    }

    /// Whether it is a folder. A zip file is one to the shell, but not here.
    fn is_dir(&self) -> bool {
        unsafe {
            // IShellItem::GetAttributes
            let get: unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> HRESULT =
                method(self.0.0, 6);
            let mut found = 0;
            get(self.0.0, SFGAO_FOLDER | SFGAO_STREAM, &mut found) >= 0
                && found & (SFGAO_FOLDER | SFGAO_STREAM) == SFGAO_FOLDER
        }
    }

    fn is_pinned(&self) -> bool {
        unsafe {
            // IShellItem2::GetBool
            let get: unsafe extern "system" fn(
                *mut c_void,
                *const PROPERTYKEY,
                *mut BOOL,
            ) -> HRESULT = method(self.0.0, 20);
            let mut pinned = 0;
            get(self.0.0, &IS_PINNED, &mut pinned) >= 0 && pinned != 0
        }
    }

    /// Its group on Explorer's Home page.
    fn group(&self) -> Option<i32> {
        let key = property_key(w!("System.Home.Grouping"))?;
        let mut group = 0;
        unsafe {
            // IShellItem2::GetInt32
            let get: unsafe extern "system" fn(
                *mut c_void,
                *const PROPERTYKEY,
                *mut i32,
            ) -> HRESULT = method(self.0.0, 16);
            (get(self.0.0, &key, &mut group) >= 0).then_some(group)
        }
    }

    /// When it was last used, as a FILETIME, or 0.
    fn accessed(&self) -> u64 {
        let mut time = FILETIME::default();
        unsafe {
            // IShellItem2::GetFileTime
            let get: unsafe extern "system" fn(
                *mut c_void,
                *const PROPERTYKEY,
                *mut FILETIME,
            ) -> HRESULT = method(self.0.0, 15);
            if get(self.0.0, &DATE_ACCESSED, &mut time) < 0 {
                return 0;
            }
        }
        u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
    }

    fn location(&self) -> Option<String> {
        let key = property_key(w!("System.Home.ItemFolderPathDisplay"))?;
        unsafe {
            // IShellItem2::GetString
            let get: unsafe extern "system" fn(
                *mut c_void,
                *const PROPERTYKEY,
                *mut PWSTR,
            ) -> HRESULT = method(self.0.0, 17);
            get_text(|text| get(self.0.0, &key, text))
        }
    }

    fn with_id_list<T>(&self, f: impl FnOnce(*mut ITEMIDLIST) -> T) -> Option<T> {
        let mut pidl: *mut ITEMIDLIST = null_mut();
        unsafe {
            if SHGetIDListFromObject(self.0.0, &mut pidl) < 0 || pidl.is_null() {
                return None;
            }
            let result = f(pidl);
            ILFree(pidl);
            Some(result)
        }
    }
}

/// A folder's icon in the system image list, whose numbers are only good in this process.
fn folder_icon(path: &Path) -> i32 {
    if fs_model::is_server(path)
        && let Some(icon) = win::stock_icon(SIID_SERVER)
    {
        return icon;
    }
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    // Asking a network folder for its own icon can hang while the computer it is on can't be
    // reached.
    let (name, attributes, flags) = if path.as_os_str().as_encoded_bytes().starts_with(b"\\\\") {
        let any = wide_path(Path::new("folder"));
        (any, FILE_ATTRIBUTE_DIRECTORY, SHGFI_USEFILEATTRIBUTES)
    } else {
        (wide_path(path), 0, 0)
    };
    unsafe {
        SHGetFileInfoW(
            name.as_ptr(),
            attributes,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            flags | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        )
    };
    info.iIcon
}

fn property_key(name: PCWSTR) -> Option<PROPERTYKEY> {
    let mut key = PROPERTYKEY::default();
    (unsafe { PSGetPropertyKeyFromName(name, &mut key) } >= 0).then_some(key)
}

/// Goes through what is in one of the two shell folders, until `f` returns false.
fn for_each_item(folder: PCWSTR, mut f: impl FnMut(&Item) -> bool) {
    unsafe {
        let Ok(parent) =
            get(|out| SHCreateItemFromParsingName(folder, null_mut(), &IID_ISHELLITEM2, out))
        else {
            return;
        };
        // IShellItem::BindToHandler
        let bind: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const GUID,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(parent.0, 3);
        let Ok(items) = get(|out| {
            bind(
                parent.0,
                null_mut(),
                &BHID_EnumItems,
                &IID_IENUMSHELLITEMS,
                out,
            )
        }) else {
            return;
        };
        // IEnumShellItems::Next
        let next: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *mut *mut c_void,
            *mut u32,
        ) -> HRESULT = method(items.0, 3);
        loop {
            let mut found: *mut c_void = null_mut();
            if next(items.0, 1, &mut found, null_mut()) != S_OK || found.is_null() {
                break;
            }
            // It hands out IShellItem: ask for the rest of the interface.
            let Ok(item) = Com(found).query(&IID_ISHELLITEM2).map(Item) else {
                continue;
            };
            if !f(&item) {
                break;
            }
        }
    }
}

/// The same, for only what is pinned.
fn for_each_pinned(pins: Pins, mut f: impl FnMut(&Item) -> bool) {
    for_each_item(pins.list(), |item| !item.is_pinned() || f(item));
}

/// The paths of files, with when each was used.
type Files = Vec<(String, u64)>;

/// The links, the recent files and the favourites.
#[derive(Default)]
struct Lists {
    links: Vec<QuickLink>,
    recent: Files,
    favourites: Files,
}

/// The folders in Quick access, the pinned ones first, in Explorer's order, the recent files and
/// the favourites. Leaves out what isn't on a disk or network, such as a
/// phone. The links have no icons or dates yet.
fn read() -> Lists {
    let mut lists = Lists::default();
    let mut often = Vec::new();
    for_each_item(HOME, |item| {
        let Some(path) = item.path() else {
            return true;
        };
        if item.is_dir() {
            let pinned = item.is_pinned();
            let list = if pinned { &mut lists.links } else { &mut often };
            list.push(QuickLink {
                pinned,
                location: item.location().unwrap_or_default(),
                name: item
                    .text(SIGDN_NORMALDISPLAY)
                    .unwrap_or_else(|| path.clone()),
                icon: 0,
                accessed: 0,
                path: PathBuf::from(path),
            });
        } else if item.group() == Some(RECENT) {
            // A favourite is usually among the recent files as well, as an item of its own.
            let list = if item.is_pinned() {
                &mut lists.favourites
            } else {
                &mut lists.recent
            };
            if !list.iter().any(|(other, _)| *other == path) {
                list.push((path, item.accessed()));
            }
        }
        true
    });
    lists.links.append(&mut often);
    lists
}

/// The argument that makes the app read the lists instead of opening a window.
pub const ARG: &str = "--quick-access";

/// The work of the process that is started to read the lists. It writes a line for each link,
/// recent file and favourite, and then an empty one. If it is given a line after that, it puts the pinned links
/// on the taskbar's list.
pub fn run() -> ! {
    unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    let Lists {
        mut links,
        recent,
        favourites,
    } = read();
    let mut lines = String::new();
    for link in &links {
        let (pinned, path) = (u8::from(link.pinned), link.path.display());
        lines += &format!("{pinned}\t{path}\t{}\t{}\n", link.name, link.location);
    }
    for (path, accessed) in &recent {
        lines += &format!("{accessed}\t{path}\n");
    }
    for (path, accessed) in &favourites {
        lines += &format!("{accessed}\t{path}\tfavourite\n");
    }
    lines.push('\n');
    let written = std::io::stdout().write_all(lines.as_bytes());
    let mut go = String::new();
    if written.is_ok() && std::io::stdin().read_line(&mut go).is_ok() && !go.is_empty() {
        links.retain(|link| link.pinned);
        jump_list::update(&links);
    }
    std::process::exit(0)
}

/// Starts the process above and takes in what it writes. Returns its input and itself too.
fn read_in_process() -> Option<(OwnedHandle, File, Lists)> {
    let (process, input, output) = search::start_process(&[ARG])?;
    let mut lists = Lists::default();
    for line in BufReader::new(output).lines() {
        let line = line.ok()?;
        let parts: Vec<&str> = line.split('\t').collect();
        match parts[..] {
            [pinned, path, name, location] => lists.links.push(QuickLink {
                name: name.to_owned(),
                path: PathBuf::from(path),
                icon: folder_icon(Path::new(path)),
                pinned: pinned == "1",
                location: location.to_owned(),
                accessed: 0,
            }),
            [accessed, path] => (lists.recent).push((path.to_owned(), accessed.parse().ok()?)),
            [accessed, path, _] => {
                (lists.favourites).push((path.to_owned(), accessed.parse().ok()?))
            }
            _ => return Some((process, input, lists)),
        }
    }
    // It ended before the empty line.
    None
}

/// The files on the Home page, named by their full paths, as search results are.
#[derive(Clone)]
pub struct HomeFiles {
    /// The latest first.
    pub recent: Vec<Entry>,
    /// In the order they were added.
    pub favourites: Vec<Entry>,
}

/// What was read and not yet taken. The files are ready later than the links.
#[derive(Default)]
pub struct Found {
    pub links: Option<Vec<QuickLink>>,
    pub files: Option<HomeFiles>,
    /// Whether nothing more is coming, as the lists couldn't be read.
    failed: bool,
}

/// How many readings have been started, and what the last of them found.
static READING: Mutex<(u32, Found)> = Mutex::new((
    0,
    Found {
        links: None,
        files: None,
        failed: false,
    },
));

/// Told each time something is put in `READING`.
static FOUND: Condvar = Condvar::new();

/// Held by the thread that is changing the taskbar's list.
static UPDATING_JUMP_LIST: Mutex<()> = Mutex::new(());

/// Reads the links and the files on a thread of its own, as Windows takes over a tenth of a
/// second to give them, and sends `message` to `window` each time `take` has some of it. The
/// pinned links are then put on the taskbar's list too. The parts of Windows this needs take a
/// lot of memory, over a megabyte, and stay loaded, so a process of its own does it (see `run`). `privacy` says what to leave out.
pub fn start_reading(window: HWND, message: u32, privacy: Privacy) {
    let number = {
        let mut reading = READING.lock().unwrap();
        reading.0 += 1;
        reading.0
    };
    // Window handles can be used from any thread, but the type doesn't say so.
    let window = window as usize;
    std::thread::spawn(move || {
        // For the icons.
        unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        // If another reading was started since, this one may be out of date.
        let give = |put: &dyn Fn(&mut Found)| {
            let mut reading = READING.lock().unwrap();
            if reading.0 == number {
                put(&mut reading.1);
                FOUND.notify_all();
                unsafe { PostMessageW(window as HWND, message, 0, 0) };
            }
        };
        let Some((process, mut input, lists)) = read_in_process() else {
            give(&|found| found.failed = true);
            unsafe { CoUninitialize() };
            return;
        };
        let Lists {
            mut links,
            mut recent,
            favourites,
        } = lists;
        links.retain(|link| link.pinned || privacy.frequent);
        if !privacy.recent {
            recent.clear();
        }
        give(&|found| found.links = Some(links.clone()));
        // Those on a network can take long, and so can looking at the folders on the disk. The
        // shell has no dates for these.
        for link in &mut links {
            link.accessed = fs_model::accessed(&link.path);
        }
        give(&|found| found.links = Some(links.clone()));
        // Windows also lists files that have been deleted.
        let look_up = |files: Files| -> Vec<Entry> {
            let found = files.into_iter().filter_map(|(path, accessed)| {
                let file = fs_model::read_found(Path::new(&path), HiddenItems::All)?;
                // The disk's own date is often not kept up to date.
                Some(Entry { accessed, ..file })
            });
            found.collect()
        };
        let files = HomeFiles {
            recent: look_up(recent),
            favourites: look_up(favourites),
        };
        give(&|found| found.files = Some(files.clone()));
        // One at a time, so that an older reading can't be the last to change the list.
        let updating = UPDATING_JUMP_LIST.lock().unwrap();
        let latest = READING.lock().unwrap().0 == number;
        if latest && writeln!(input).is_ok() {
            unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) };
        }
        drop(updating);
        unsafe { CoUninitialize() };
    });
}

/// Gives links that were only just read the dates that the ones before had, until their own are
/// known. Returns whether they are the same apart from that.
pub fn keep_dates(links: &mut [QuickLink], old: &[QuickLink]) -> bool {
    let mut same = links.len() == old.len();
    for (index, link) in links.iter_mut().enumerate() {
        let before = old.iter().find(|before| before.path == link.path);
        if let Some(before) = before.filter(|_| link.accessed == 0) {
            link.accessed = before.accessed;
        }
        let as_now = |before: &QuickLink| QuickLink {
            accessed: link.accessed,
            ..before.clone()
        };
        same &= old.get(index).map(as_now).as_ref() == Some(link);
    }
    same
}

/// Waits until the reading that was started has everything, or for this long.
pub fn wait(longest: Duration) {
    let reading = READING.lock().unwrap();
    let missing = |reading: &mut (u32, Found)| reading.1.files.is_none() && !reading.1.failed;
    drop(FOUND.wait_timeout_while(reading, longest, missing));
}

pub fn take() -> Found {
    std::mem::take(&mut READING.lock().unwrap().1)
}

/// Runs Explorer's "Pin to Quick access" command on a folder, or "Add to Favorites" on a file,
/// which unpins one that is pinned. Windows can say that this failed when it worked (seen with files in OneDrive), so
/// when it returns false, look at what is pinned.
///
/// The command is taken from a class in the registry. Asking for it by the item's
/// own right-click menu (SEE_MASK_INVOKEIDLIST) builds the whole menu, which loads every
/// program's menu extension into this process for good: 10 MB, and more with each pin.
fn toggle_pin(owner: HWND, pins: Pins, pidl: *mut ITEMIDLIST) -> bool {
    let (verb, class) = pins.command();
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_IDLIST | SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.hwnd = owner;
    info.lpVerb = verb;
    info.lpClass = class;
    info.lpIDList = pidl.cast();
    info.nShow = SW_SHOWNORMAL;
    unsafe { ShellExecuteExW(&mut info) != 0 }
}

fn is_link_to(item: &Item, path: &Path) -> bool {
    item.path()
        .is_some_and(|found| recycle::same_path(found.as_ref(), path))
}

fn is_pinned(pins: Pins, path: &Path) -> bool {
    let mut found = false;
    for_each_pinned(pins, |item| {
        found = is_link_to(item, path);
        !found
    });
    found
}

/// Pins a folder or file. Returns false if Windows wouldn't.
pub fn pin(owner: HWND, pins: Pins, path: &Path) -> bool {
    // On one that is already pinned, the command would unpin it.
    if is_pinned(pins, path) {
        return true;
    }
    unsafe {
        let pidl = ILCreateFromPathW(wide_path(path).as_ptr());
        if pidl.is_null() {
            return false;
        }
        let done = toggle_pin(owner, pins, pidl);
        ILFree(pidl);
        done || is_pinned(pins, path)
    }
}

/// Unpins a folder or file. Returns false if Windows wouldn't. Uses the item in Windows' list,
/// not the folder or file itself, so this works for one that is gone.
pub fn unpin(owner: HWND, pins: Pins, path: &Path) -> bool {
    let mut done = false;
    for_each_pinned(pins, |item| {
        let same = is_link_to(item, path);
        if same {
            done = item
                .with_id_list(|pidl| toggle_pin(owner, pins, pidl))
                .unwrap_or(false);
        }
        !same
    });
    done || !is_pinned(pins, path)
}

/// Asks the shell to send `message` to `window` when Quick access may have changed. Returns
/// an id for SHChangeNotifyDeregister, or 0.
pub fn watch(window: HWND, message: u32) -> u32 {
    unsafe {
        // The list is kept in a file in this folder, which is written whoever changes it.
        let recent = get_text(|text| SHGetKnownFolderPath(&FOLDERID_Recent, 0, null_mut(), text));
        let Some(recent) = recent else {
            return 0;
        };
        let path = PathBuf::from(recent).join("AutomaticDestinations");
        let folder = ILCreateFromPathW(wide_path(&path).as_ptr());
        if folder.is_null() {
            return 0;
        }
        let entry = SHChangeNotifyEntry {
            pidl: folder,
            fRecursive: 0,
        };
        let id = SHChangeNotifyRegister(
            window,
            SHCNRF_InterruptLevel | SHCNRF_ShellLevel | SHCNRF_NewDelivery,
            SHCNE_DISKEVENTS as i32,
            message,
            1,
            &entry,
        );
        ILFree(folder);
        id
    }
}

/// Clears Windows' lists of the files and folders used, which Explorer shows too. The pinned
/// folders stay.
pub fn clear_history() {
    unsafe {
        SHAddToRecentDocs(SHARD_PATHW as u32, null());
        // Explorer's own list, which has how often each folder was used, isn't in that.
        if let Ok(lists) = create(&ApplicationDestinations, &IID_IAPPLICATIONDESTINATIONS) {
            let set_app: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT =
                method(lists.0, 3);
            let remove_all: unsafe extern "system" fn(*mut c_void) -> HRESULT = method(lists.0, 5);
            if set_app(lists.0, w!("Microsoft.Windows.Explorer")) >= 0 {
                remove_all(lists.0);
            }
        }
    }
}

/// Which of the lists the message sent for `watch` is about, if any. The same folder holds the lists of every other program, which change much more
/// often.
pub fn change(wparam: WPARAM, lparam: LPARAM) -> Option<QuickChange> {
    unsafe {
        let mut pidls: *mut *mut ITEMIDLIST = null_mut();
        let mut event = 0;
        let lock =
            SHChangeNotification_Lock(wparam as HANDLE, lparam as u32, &mut pidls, &mut event);
        if lock.is_null() {
            return None;
        }
        // The file, and for a rename its new name. An update of the whole folder names no
        // file, and could be about any.
        let list_of = |pidl: *const ITEMIDLIST| {
            let mut path = [0u16; MAX_PATH as usize];
            if pidl.is_null() || SHGetPathFromIDListW(pidl, path.as_mut_ptr()) == 0 {
                return None;
            }
            fs_model::quick_access_file(&String::from_utf16_lossy(&path))
        };
        let changed = match fs_model::read_pair(pidls) {
            None => None,
            Some(_) if event as u32 == SHCNE_UPDATEDIR => Some(QuickChange::Folders),
            Some([file, new_name]) => list_of(file).max(list_of(new_name)),
        };
        SHChangeNotification_Unlock(lock);
        changed
    }
}

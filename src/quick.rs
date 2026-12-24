//! Windows' own Quick access list: reading what is pinned to it, pinning and unpinning, and
//! hearing when it changes. Nothing is stored by the app, so its panel and Explorer's
//! always hold the same links.
//!
//! Windows has no documented calls for this. The links are read as the items of two shell
//! folders, and pinned with the commands behind Explorer's own right-click menu.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR, PWSTR, w};

use crate::dnd::{method, release};
use crate::fs_model;
use crate::jump_list;
use crate::recycle;

/// The pinned and often used folders. Can hold a pinned Desktop that Explorer doesn't show,
/// so it is only used to look up, pin and unpin.
const FOLDERS: PCWSTR = w!("shell:::{3936E9E4-D92C-4EEE-A85A-BC16D5EA0819}");
/// Quick access as Explorer shows it, with the pinned folders in their order.
/// Also holds recent files, and those pinned as Favorites, which Explorer's panel leaves out.
const HOME: PCWSTR = w!("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}");

const IID_ISHELLITEM2: GUID = GUID::from_u128(0x7e9fb0d3_919f_4307_ab2e_9b1860310c93);
const IID_IENUMSHELLITEMS: GUID = GUID::from_u128(0x70629033_e363_4a28_a567_0db78006e6d7);
/// System.Home.IsPinned
const IS_PINNED: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x30c8eef4_a832_41e2_ab32_e3c3ca28fd29),
    pid: 4,
};
const SFGAO_STREAM: u32 = 0x0040_0000;
const SFGAO_FOLDER: u32 = 0x2000_0000;

/// A folder or drive pinned to Quick access.
#[derive(Clone, PartialEq)]
pub struct QuickLink {
    /// As the shell shows it, which for "Documents" and such may not be the folder's name.
    pub name: String,
    pub path: PathBuf,
    /// In the system image list.
    pub icon: i32,
}

/// An IShellItem2, released when dropped.
struct Item(*mut c_void);

impl Drop for Item {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

impl Item {
    /// IShellItem::GetDisplayName
    fn text(&self, kind: SIGDN) -> Option<String> {
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, SIGDN, *mut PWSTR) -> HRESULT =
                method(self.0, 5);
            let mut text: PWSTR = null_mut();
            if get(self.0, kind, &mut text) < 0 || text.is_null() {
                return None;
            }
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            CoTaskMemFree(text.cast());
            Some(result)
        }
    }

    /// Whether it is a folder. A zip file is one to the shell, but not here.
    fn is_dir(&self) -> bool {
        unsafe {
            // IShellItem::GetAttributes
            let get: unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> HRESULT =
                method(self.0, 6);
            let mut found = 0;
            get(self.0, SFGAO_FOLDER | SFGAO_STREAM, &mut found) >= 0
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
            ) -> HRESULT = method(self.0, 19);
            let mut pinned = 0;
            get(self.0, &IS_PINNED, &mut pinned) >= 0 && pinned != 0
        }
    }

    fn with_id_list<T>(&self, f: impl FnOnce(*mut ITEMIDLIST) -> T) -> Option<T> {
        let mut pidl: *mut ITEMIDLIST = null_mut();
        unsafe {
            if SHGetIDListFromObject(self.0, &mut pidl) < 0 || pidl.is_null() {
                return None;
            }
            let result = f(pidl);
            ILFree(pidl);
            Some(result)
        }
    }

    fn icon(&self, path: &str) -> i32 {
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        let mut look_up = |name: PCWSTR, attributes, flags| {
            unsafe {
                SHGetFileInfoW(
                    name,
                    attributes,
                    &mut info,
                    size_of::<SHFILEINFOW>() as u32,
                    flags | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
                )
            };
        };
        // Asking a network folder for its own icon can hang the window while the computer it
        // is on can't be reached.
        if path.starts_with("\\\\") {
            look_up(
                w!("folder"),
                FILE_ATTRIBUTE_DIRECTORY,
                SHGFI_USEFILEATTRIBUTES,
            );
        } else {
            self.with_id_list(|pidl| look_up(pidl as PCWSTR, 0, SHGFI_PIDL));
        }
        info.iIcon
    }
}

/// Goes through what is pinned in one of the two shell folders, until `f` returns false.
fn for_each_pinned(folder: PCWSTR, mut f: impl FnMut(&Item) -> bool) {
    unsafe {
        let mut parent: *mut c_void = null_mut();
        if SHCreateItemFromParsingName(folder, null_mut(), &IID_ISHELLITEM2, &mut parent) < 0 {
            return;
        }
        let parent = Item(parent);
        // IShellItem::BindToHandler
        let bind: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const GUID,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(parent.0, 3);
        let mut items: *mut c_void = null_mut();
        if bind(
            parent.0,
            null_mut(),
            &BHID_EnumItems,
            &IID_IENUMSHELLITEMS,
            &mut items,
        ) < 0
            || items.is_null()
        {
            return;
        }
        // IEnumShellItems::Next
        let next: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *mut *mut c_void,
            *mut u32,
        ) -> HRESULT = method(items, 3);
        loop {
            let mut found: *mut c_void = null_mut();
            if next(items, 1, &mut found, null_mut()) != S_OK || found.is_null() {
                break;
            }
            // It hands out IShellItem: ask for the rest of the interface.
            let query: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = method(found, 0);
            let mut item: *mut c_void = null_mut();
            let queried = query(found, &IID_ISHELLITEM2, &mut item);
            release(found);
            if queried < 0 || item.is_null() {
                continue;
            }
            let item = Item(item);
            if item.is_pinned() && !f(&item) {
                break;
            }
        }
        release(items);
    }
}

/// The folders pinned to Quick access, in Explorer's order. Leaves out what isn't on a disk
/// or network, such as a phone.
fn read() -> Vec<QuickLink> {
    let mut links = Vec::new();
    for_each_pinned(HOME, |item| {
        if item.is_dir()
            && let Some(path) = item.text(SIGDN_FILESYSPATH)
        {
            links.push(QuickLink {
                name: item
                    .text(SIGDN_NORMALDISPLAY)
                    .unwrap_or_else(|| path.clone()),
                icon: item.icon(&path),
                path: PathBuf::from(path),
            });
        }
        true
    });
    links
}

/// How many readings have been started, and what the last of them found, until it is taken.
static READING: Mutex<(u32, Option<Vec<QuickLink>>)> = Mutex::new((0, None));

/// Held by the thread that is changing the taskbar's list.
static UPDATING_JUMP_LIST: Mutex<()> = Mutex::new(());

/// Reads the links on a thread of its own, as Windows takes over a tenth of a second to give
/// them, and sends `message` to `window` when `take_links` has them. The thread then puts them
/// on the taskbar's list too.
pub fn start_reading(window: HWND, message: u32) {
    let number = {
        let mut reading = READING.lock().unwrap();
        reading.0 += 1;
        reading.0
    };
    // Window handles can be used from any thread, but the type doesn't say so.
    let window = window as usize;
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        let links = read();
        // If another reading was started since, this one may be out of date.
        let mut reading = READING.lock().unwrap();
        if reading.0 == number {
            reading.1 = Some(links.clone());
            unsafe { PostMessageW(window as HWND, message, 0, 0) };
        }
        drop(reading);
        // One at a time, so that an older reading can't be the last to change the list.
        let updating = UPDATING_JUMP_LIST.lock().unwrap();
        let latest = READING.lock().unwrap().0 == number;
        if latest {
            jump_list::update(&links);
        }
        drop(updating);
        unsafe { CoUninitialize() };
    });
}

pub fn take_links() -> Option<Vec<QuickLink>> {
    READING.lock().unwrap().1.take()
}

/// Runs Explorer's "Pin to Quick access" command on a folder, which unpins one that is
/// pinned. Windows can say that this failed when it worked (seen with files in OneDrive), so
/// when it returns false, look at what is pinned.
///
/// The command is taken from the registry's "Folder" class. Asking for it by the item's
/// own right-click menu (SEE_MASK_INVOKEIDLIST) builds the whole menu, which loads every
/// program's menu extension into this process for good: 10 MB, and more with each pin.
fn toggle_pin(owner: HWND, pidl: *mut ITEMIDLIST) -> bool {
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_IDLIST | SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.hwnd = owner;
    info.lpVerb = w!("pintohome");
    info.lpClass = w!("Folder");
    info.lpIDList = pidl.cast();
    info.nShow = SW_SHOWNORMAL;
    unsafe { ShellExecuteExW(&mut info) != 0 }
}

fn is_link_to(item: &Item, path: &Path) -> bool {
    item.text(SIGDN_FILESYSPATH)
        .is_some_and(|found| recycle::same_path(found.as_ref(), path))
}

fn is_pinned(path: &Path) -> bool {
    let mut found = false;
    for_each_pinned(FOLDERS, |item| {
        found = is_link_to(item, path);
        !found
    });
    found
}

/// Pins a folder. Returns false if Windows wouldn't.
pub fn pin(owner: HWND, path: &Path) -> bool {
    // On one that is already pinned, the command would unpin it.
    if is_pinned(path) {
        return true;
    }
    unsafe {
        let pidl = ILCreateFromPathW(wide_path(path).as_ptr());
        if pidl.is_null() {
            return false;
        }
        let done = toggle_pin(owner, pidl);
        ILFree(pidl);
        done || is_pinned(path)
    }
}

/// Unpins a folder. Returns false if Windows wouldn't. Uses the item in Quick
/// access, not the folder itself, so this works for one that is gone.
pub fn unpin(owner: HWND, path: &Path) -> bool {
    let mut done = false;
    for_each_pinned(FOLDERS, |item| {
        let same = is_link_to(item, path);
        if same {
            done = item
                .with_id_list(|pidl| toggle_pin(owner, pidl))
                .unwrap_or(false);
        }
        !same
    });
    done || !is_pinned(path)
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Asks the shell to send `message` to `window` when Quick access may have changed. Returns
/// an id for SHChangeNotifyDeregister, or 0.
pub fn watch(window: HWND, message: u32) -> u32 {
    unsafe {
        // The list is kept in a file in this folder, which is written whoever changes it.
        let mut recent: PWSTR = null_mut();
        let found = SHGetKnownFolderPath(&FOLDERID_Recent, 0, null_mut(), &mut recent) >= 0;
        let mut folder: *mut ITEMIDLIST = null_mut();
        if found {
            let len = (0..).take_while(|&i| *recent.add(i) != 0).count();
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(recent, len));
            let path = PathBuf::from(path).join("AutomaticDestinations");
            folder = ILCreateFromPathW(wide_path(&path).as_ptr());
        }
        CoTaskMemFree(recent.cast());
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

/// Whether the message sent for `watch` is about Quick access. The same folder holds the
/// recent files of every other program, which change much more often.
pub fn is_change(wparam: WPARAM, lparam: LPARAM) -> bool {
    unsafe {
        let mut pidls: *mut *mut ITEMIDLIST = null_mut();
        let mut event = 0;
        let lock =
            SHChangeNotification_Lock(wparam as HANDLE, lparam as u32, &mut pidls, &mut event);
        if lock.is_null() {
            return false;
        }
        // The file, and for a rename its new name. An update of the whole folder names no
        // file, and could be about any.
        let ours = !pidls.is_null()
            && (event as u32 == SHCNE_UPDATEDIR
                || [*pidls, *pidls.add(1)].into_iter().any(|pidl| {
                    let mut path = [0u16; MAX_PATH as usize];
                    !pidl.is_null()
                        && SHGetPathFromIDListW(pidl, path.as_mut_ptr()) != 0
                        && fs_model::is_quick_access_file(&String::from_utf16_lossy(&path))
                }));
        SHChangeNotification_Unlock(lock);
        ours
    }
}

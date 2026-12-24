//! Explorer's own "Open with" item for the right-click menu of files: the apps that can open
//! them, the Microsoft Store and "Choose another app".
//!
//! It comes from a menu extension that is part of Windows, the one Explorer uses, so its
//! texts, icons and apps are Explorer's too. Only that extension is loaded: asking for the
//! files' whole menu would load every program's into this process for good (see `quick.rs`).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW};
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STGM_READ};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{HMENU, SW_SHOWNORMAL};
use windows_sys::core::{GUID, HRESULT};

use crate::dnd::{self, method, release};

/// Registered as the "Open With" context menu handler of all files.
const CLSID_OPEN_WITH: GUID = GUID::from_u128(0x09799afb_ad67_11d1_abcd_00c04fc30936);
const IID_ISHELLEXTINIT: GUID = GUID::from_u128(0x000214e8_0000_0000_c000_000000000046);
/// It has the methods of IContextMenu and IContextMenu2 too.
const IID_ICONTEXTMENU3: GUID = GUID::from_u128(0xbcfce0a0_ec17_11d0_8d10_00a0c90f2719);

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_ISHELLLINKW: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_IPERSISTFILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

/// The commands that the item and its submenu can use. The menu's own must be below these.
const FIRST: u32 = 1000;
const LAST: u32 = 1999;

/// A COM object, released when dropped.
struct Object(*mut c_void);

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

/// The "Open with" extension, for a file. Must be kept until the menu it is on is
/// closed and its command, if picked, has been run.
pub struct OpenWith(Object);

impl OpenWith {
    /// None if Windows won't give it. For a shortcut to a file, it is for that file, as in
    /// Explorer: the extension has nothing for the shortcut itself.
    pub fn new(file: PathBuf) -> Option<OpenWith> {
        let is_shortcut = (file.extension()).is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        let data = Object(if is_shortcut {
            shortcut_target(&file)
        } else {
            dnd::data_object_for(&[file])
        });
        if data.0.is_null() {
            return None;
        }
        unsafe {
            let mut menu = Object(null_mut());
            CoCreateInstance(
                &CLSID_OPEN_WITH,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ICONTEXTMENU3,
                &mut menu.0,
            );
            if menu.0.is_null() {
                return None;
            }
            let query: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = method(menu.0, 0);
            let mut init = Object(null_mut());
            query(menu.0, &IID_ISHELLEXTINIT, &mut init.0);
            if init.0.is_null() {
                return None;
            }
            // IShellExtInit::Initialize
            let initialize: unsafe extern "system" fn(
                *mut c_void,
                *const c_void,
                *mut c_void,
                *mut c_void,
            ) -> HRESULT = method(init.0, 3);
            (initialize(init.0, null(), data.0, null_mut()) >= 0).then_some(OpenWith(menu))
        }
    }

    /// Puts the item at `position` of a menu. It adds none for a file that can't be opened
    /// with another app, such as a program.
    pub fn add_to(&self, menu: HMENU, position: u32) {
        unsafe {
            // IContextMenu::QueryContextMenu
            let add: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT =
                method(self.0.0, 3);
            add(self.0.0, menu, position, FIRST, LAST, CMF_NORMAL);
        }
    }

    /// Handles a message that the menu sent its window: the extension fills the submenu when
    /// it opens, and draws its icons. Returns None if the message isn't for it.
    pub fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        unsafe {
            // IContextMenu3::HandleMenuMsg2
            let handle: unsafe extern "system" fn(
                *mut c_void,
                u32,
                WPARAM,
                LPARAM,
                *mut LRESULT,
            ) -> HRESULT = method(self.0.0, 7);
            let mut result = 0;
            (handle(self.0.0, msg, wparam, lparam, &mut result) == S_OK).then_some(result)
        }
    }

    /// Runs a command picked from the menu, if it is one of these. The menu must still exist.
    pub fn run(&self, owner: HWND, command: i32) {
        let command = command as u32;
        if !(FIRST..=LAST).contains(&command) {
            return;
        }
        let mut info: CMINVOKECOMMANDINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<CMINVOKECOMMANDINFO>() as u32;
        info.hwnd = owner;
        // A command's number, in place of its name.
        info.lpVerb = (command - FIRST) as usize as *const u8;
        info.nShow = SW_SHOWNORMAL;
        unsafe {
            // IContextMenu::InvokeCommand
            let invoke: unsafe extern "system" fn(
                *mut c_void,
                *const CMINVOKECOMMANDINFO,
            ) -> HRESULT = method(self.0.0, 4);
            invoke(self.0.0, &info);
        }
    }
}

/// A data object for the file that a shortcut leads to; null if that isn't a file. It goes by
/// what the shortcut has stored, without looking for the file: Windows would ask whether to
/// delete a shortcut whose file is gone, and wait for a network that can't be reached.
fn shortcut_target(shortcut: &Path) -> *mut c_void {
    use std::os::windows::ffi::OsStrExt;
    let name: Vec<u16> = shortcut.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut data = null_mut();
    unsafe {
        let mut link = Object(null_mut());
        CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELLLINKW,
            &mut link.0,
        );
        if link.0.is_null() {
            return data;
        }
        let query: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(link.0, 0);
        let mut file = Object(null_mut());
        query(link.0, &IID_IPERSISTFILE, &mut file.0);
        if file.0.is_null() {
            return data;
        }
        // IPersistFile::Load
        let load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT =
            method(file.0, 5);
        if load(file.0, name.as_ptr(), STGM_READ) < 0 {
            return data;
        }
        // IShellLinkW::GetPath, which finds none for a page of Settings, say.
        let get_path: unsafe extern "system" fn(
            *mut c_void,
            *mut u16,
            i32,
            *mut WIN32_FIND_DATAW,
            u32,
        ) -> HRESULT = method(link.0, 3);
        let mut path = [0u16; MAX_PATH as usize];
        let mut found: WIN32_FIND_DATAW = std::mem::zeroed();
        let result = get_path(link.0, path.as_mut_ptr(), MAX_PATH as i32, &mut found, 0);
        if result != S_OK || found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return data;
        }
        // IShellLinkW::GetIDList
        let get_id_list: unsafe extern "system" fn(*mut c_void, *mut *mut ITEMIDLIST) -> HRESULT =
            method(link.0, 4);
        let mut target: *mut ITEMIDLIST = null_mut();
        get_id_list(link.0, &mut target);
        if target.is_null() {
            return data;
        }
        let folder = ILClone(target);
        ILRemoveLastID(folder);
        let child = ILFindLastID(target) as *const ITEMIDLIST;
        SHCreateDataObject(
            folder,
            1,
            &child,
            null_mut(),
            &dnd::IID_IDATAOBJECT,
            &mut data,
        );
        // The data object keeps copies of the IDs.
        ILFree(folder);
        ILFree(target);
    }
    data
}

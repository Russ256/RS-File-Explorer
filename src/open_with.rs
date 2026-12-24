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
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{HMENU, SW_SHOWNORMAL};
use windows_sys::core::{GUID, HRESULT, PWSTR};

use crate::dnd::{self, method, release};

/// Registered as the "Open With" context menu handler of all files.
const CLSID_OPEN_WITH: GUID = GUID::from_u128(0x09799afb_ad67_11d1_abcd_00c04fc30936);
const IID_ISHELLEXTINIT: GUID = GUID::from_u128(0x000214e8_0000_0000_c000_000000000046);
/// It has the methods of IContextMenu and IContextMenu2 too.
const IID_ICONTEXTMENU3: GUID = GUID::from_u128(0xbcfce0a0_ec17_11d0_8d10_00a0c90f2719);

const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);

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
        let file = if is_shortcut {
            shortcut_target(&file).filter(|target| target.is_file())?
        } else {
            file
        };
        let data = Object(dnd::data_object_for(&[file]));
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

/// What a shortcut leads to, if that is on a disk or network.
fn shortcut_target(shortcut: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    let name: Vec<u16> = shortcut.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut item = Object(null_mut());
        SHCreateItemFromParsingName(name.as_ptr(), null_mut(), &IID_ISHELLITEM, &mut item.0);
        if item.0.is_null() {
            return None;
        }
        // IShellItem::BindToHandler
        let bind: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const GUID,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(item.0, 3);
        let mut target = Object(null_mut());
        bind(
            item.0,
            null_mut(),
            &BHID_LinkTargetItem,
            &IID_ISHELLITEM,
            &mut target.0,
        );
        if target.0.is_null() {
            return None;
        }
        // IShellItem::GetDisplayName
        let get: unsafe extern "system" fn(*mut c_void, SIGDN, *mut PWSTR) -> HRESULT =
            method(target.0, 5);
        let mut text: PWSTR = null_mut();
        if get(target.0, SIGDN_FILESYSPATH, &mut text) < 0 || text.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        CoTaskMemFree(text.cast());
        Some(PathBuf::from(path))
    }
}

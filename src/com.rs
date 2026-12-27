//! What the modules that call Windows' COM objects share, and the conversions to and from
//! Windows' UTF-16 text.
//!
//! windows-sys has raw functions only, no COM interfaces, so methods are called by their
//! place in the object's vtable.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::E_FAIL;
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::{
    ILClone, ILFree, SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_PIDL, SHGFI_SMALLICON,
    SHGFI_SYSICONINDEX, SHGetFileInfoW, SHParseDisplayName,
};
use windows_sys::core::{GUID, HRESULT, PCWSTR, PWSTR};

use crate::fs_model;

pub const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// Reads entry `index` of a COM object's vtable as a function of type `F`.
pub unsafe fn method<F: Copy>(object: *mut c_void, index: usize) -> F {
    unsafe {
        let vtable = *(object as *const *const usize);
        std::mem::transmute_copy(&*vtable.add(index))
    }
}

/// IUnknown::Release.
pub unsafe fn release(object: *mut c_void) {
    if !object.is_null() {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 = method(object, 2);
            f(object);
        }
    }
}

pub fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

/// A COM object, released when dropped.
pub struct Com(pub *mut c_void);

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

impl Com {
    /// Another of the object's interfaces.
    pub fn query(&self, kind: &GUID) -> Result<Com, HRESULT> {
        get(|out| unsafe {
            let query: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = method(self.0, 0);
            query(self.0, kind, out)
        })
    }
}

/// What the shell itself calls the item that has a path, or that `ID_LIST` stands before. Null if
/// there is none; otherwise to be freed with `ILFree`.
pub fn id_list_of(path: &Path) -> *mut ITEMIDLIST {
    let text = path.to_string_lossy();
    if let Some(bytes) = text
        .strip_prefix(fs_model::ID_LIST)
        .and_then(fs_model::from_hex)
    {
        return unsafe { ILClone(bytes.as_ptr().cast()) };
    }
    let mut id_list = null_mut();
    let name = wide_path(path);
    unsafe { SHParseDisplayName(name.as_ptr(), null_mut(), &mut id_list, 0, null_mut()) };
    id_list
}

/// Calls something that hands out a COM object.
pub fn get(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, HRESULT> {
    let mut object = null_mut();
    match call(&mut object) {
        error if error < 0 => Err(error),
        _ if object.is_null() => Err(E_FAIL),
        _ => Ok(Com(object)),
    }
}

pub fn check(result: HRESULT) -> Result<(), HRESULT> {
    if result < 0 { Err(result) } else { Ok(()) }
}

pub fn create(class: &GUID, kind: &GUID) -> Result<Com, HRESULT> {
    get(|out| unsafe { CoCreateInstance(class, null_mut(), CLSCTX_INPROC_SERVER, kind, out) })
}

/// The name that Windows shows for one of its folders that aren't on the disk, given as
/// "::{class}", and its icon in the system image list. None if Windows doesn't have it.
pub fn shell_folder(class: &str) -> Option<(String, i32)> {
    let mut id_list = null_mut();
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    unsafe {
        let name = wide(class);
        SHParseDisplayName(name.as_ptr(), null_mut(), &mut id_list, 0, null_mut());
        if id_list.is_null() {
            return None;
        }
        let found = SHGetFileInfoW(
            id_list as PCWSTR,
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_DISPLAYNAME,
        );
        ILFree(id_list);
        (found != 0).then(|| (from_wide(&info.szDisplayName), info.iIcon))
    }
}

// ---- Text ----

/// Text as Windows takes it, with a null at the end.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// The text in a buffer, up to the null if there is one.
pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Reads text that ends with a null.
pub unsafe fn from_wide_ptr(text: *const u16) -> String {
    unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

/// Calls something that hands out text, and reads and frees that. None if it fails: what it then
/// leaves in place of the text can be anything.
pub fn get_text(call: impl FnOnce(*mut PWSTR) -> HRESULT) -> Option<String> {
    let mut text: PWSTR = null_mut();
    if call(&mut text) < 0 || text.is_null() {
        return None;
    }
    unsafe {
        let result = from_wide_ptr(text);
        CoTaskMemFree(text.cast());
        Some(result)
    }
}

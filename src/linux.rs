//! The Linux distributions installed with the Windows Subsystem for Linux (WSL), which Explorer
//! shows under "Linux" in its navigation pane. Windows gives their files as network shares, and
//! starts a distribution when its files are asked for. Nothing here does that: what is
//! installed is read from the registry.

use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows_sys::Win32::UI::Shell::{
    ILFree, SHFILEINFOW, SHGFI_PIDL, SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGetFileInfoW,
    SHParseDisplayName,
};
use windows_sys::core::{PCWSTR, w};

use crate::com::from_wide;

/// Explorer's "Linux".
const SHELL_FOLDER: PCWSTR = w!("::{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}");
/// Where the user's choice to leave it out of the navigation pane is.
const SHELL_FOLDER_KEY: PCWSTR =
    w!("Software\\Classes\\CLSID\\{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}");
const DISTRIBUTIONS_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Lxss");
const WINDOWS_KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");

/// The path that holds the distributions, as Explorer has it: Windows 10 only knows the older
/// name for certain. (`fs_model::linux_path` takes both.)
pub fn root() -> &'static str {
    static ROOT: OnceLock<&str> = OnceLock::new();
    const WINDOWS_11: u32 = 22000;
    ROOT.get_or_init(|| {
        let build = read_text(HKEY_LOCAL_MACHINE, WINDOWS_KEY, w!("CurrentBuildNumber"));
        match build.and_then(|build| build.parse::<u32>().ok()) {
            Some(build) if build < WINDOWS_11 => "\\\\wsl$",
            _ => "\\\\wsl.localhost",
        }
    })
}

/// The names of the installed distributions, in order.
pub fn distributions() -> Vec<String> {
    const INSTALLED: u32 = 1; // and not still being installed or removed
    let mut names = Vec::new();
    let mut key: HKEY = null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, DISTRIBUTIONS_KEY, 0, KEY_READ, &mut key)
            != ERROR_SUCCESS
        {
            return names;
        }
        for index in 0.. {
            // Each has a key named by a GUID.
            let mut id = [0u16; 256];
            let mut len = id.len() as u32;
            let none = null_mut();
            if RegEnumKeyExW(
                key,
                index,
                id.as_mut_ptr(),
                &mut len,
                null(),
                none,
                null_mut(),
                null_mut(),
            ) != ERROR_SUCCESS
            {
                break;
            }
            if read_number(key, id.as_ptr(), w!("State")) == Some(INSTALLED) {
                names.extend(read_text(key, id.as_ptr(), w!("DistributionName")));
            }
        }
        RegCloseKey(key);
    }
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Whether the user has taken Linux out of Explorer's navigation pane, which is done with this
/// value in the registry.
pub fn is_unpinned() -> bool {
    let name = w!("System.IsPinnedToNameSpaceTree");
    read_number(HKEY_CURRENT_USER, SHELL_FOLDER_KEY, name) == Some(0)
}

/// Explorer's icon for Linux, in the system image list. None if Windows doesn't have it.
pub fn icon() -> Option<i32> {
    let mut id_list = null_mut();
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    unsafe {
        SHParseDisplayName(SHELL_FOLDER, null_mut(), &mut id_list, 0, null_mut());
        if id_list.is_null() {
            return None;
        }
        let found = SHGetFileInfoW(
            id_list as PCWSTR,
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        );
        ILFree(id_list);
        (found != 0).then_some(info.iIcon)
    }
}

fn read_number(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let to = (&raw mut value).cast();
    let kind = null_mut();
    let result = unsafe { RegGetValueW(root, key, name, RRF_RT_REG_DWORD, kind, to, &mut size) };
    (result == ERROR_SUCCESS).then_some(value)
}

fn read_text(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut value = [0u16; 260];
    let mut size = size_of_val(&value) as u32;
    let to = value.as_mut_ptr().cast();
    let kind = null_mut();
    let result = unsafe { RegGetValueW(root, key, name, RRF_RT_REG_SZ, kind, to, &mut size) };
    (result == ERROR_SUCCESS).then(|| from_wide(&value))
}

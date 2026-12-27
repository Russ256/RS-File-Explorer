//! Reads what This PC shows of the drives: how big and how full each is, and what else its
//! columns have.
//!
//! A network drive that doesn't answer can take half a minute to say so, and a disk that was
//! at rest has to start turning, so each drive is read on a thread of its own, which ends then.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, PROPERTYKEY};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW,
};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows_sys::Win32::UI::Shell::SHCreateItemFromParsingName;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_sys::core::{GUID, HRESULT, PWSTR};

use crate::com::{from_wide, get, get_text, method, wide};
use crate::fs_model::{Drive, Space};
use crate::quick::IID_ISHELLITEM2;

/// Posted to the window when a drive has been read. `lparam` is a `Box<Drive>`.
pub const WM_DRIVE_READ: u32 = WM_APP + 21;

/// What `GetDriveTypeW` gives for a network drive.
const DRIVE_REMOTE: u32 = 4;

const COMMENT: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 6,
};
const STATUS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x000214a1_0000_0000_c000_000000000046),
    pid: 9,
};
const NETWORK_LOCATION: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x28636aa6_953d_11d2_b5d6_00c04fd918d0),
    pid: 4,
};

/// Whether a drive, given by its root, is a folder on another computer. Windows knows this
/// without asking the drive.
pub fn is_network(root: &str) -> bool {
    unsafe { GetDriveTypeW(wide(root).as_ptr()) == DRIVE_REMOTE }
}

/// Starts reading a drive, given by its root. `WM_DRIVE_READ` follows. Its texts are asked of
/// the shell, which takes some memory, so they are left out unless a column shows them.
pub fn start_reading(window: HWND, root: String, texts: bool) {
    let window = window as usize;
    std::thread::spawn(move || {
        let drive = Box::into_raw(Box::new(read(root, texts)));
        unsafe {
            if PostMessageW(window as HWND, WM_DRIVE_READ, 0, drive as isize) == 0 {
                drop(Box::from_raw(drive));
            }
        }
    });
}

fn read(root: String, texts: bool) -> Drive {
    let path = wide(&root);
    let mut drive = Drive {
        is_network: is_network(&root),
        root,
        ..Drive::default()
    };
    unsafe {
        // Otherwise Windows may ask for a disk to be put in.
        SetThreadErrorMode(SEM_FAILCRITICALERRORS, null_mut());
        let (mut free, mut total) = (0, 0);
        if GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, null_mut()) != 0 {
            drive.space = Some(Space { total, free });
        }
        let mut name = [0u16; 64];
        let none = null_mut();
        let (text, size) = (name.as_mut_ptr(), name.len() as u32);
        if GetVolumeInformationW(
            path.as_ptr(),
            none,
            0,
            none.cast(),
            none.cast(),
            none.cast(),
            text,
            size,
        ) != 0
        {
            drive.file_system = from_wide(&name);
        }
        if texts && CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0 {
            read_texts(&path, &mut drive);
            CoUninitialize();
        }
    }
    drive
}

/// Asks the shell for the texts, as Explorer does. Most drives have none of them.
fn read_texts(path: &[u16], drive: &mut Drive) {
    let item = get(|out| unsafe {
        SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &IID_ISHELLITEM2, out)
    });
    let Ok(item) = item else {
        return;
    };
    let text = |key: &PROPERTYKEY| {
        get_text(|out| unsafe {
            // IShellItem2::GetString
            let get: unsafe extern "system" fn(
                *mut std::ffi::c_void,
                *const PROPERTYKEY,
                *mut PWSTR,
            ) -> HRESULT = method(item.0, 17);
            get(item.0, key, out)
        })
        .unwrap_or_default()
    };
    drive.comments = text(&COMMENT);
    drive.status = text(&STATUS);
    drive.network_location = text(&NETWORK_LOCATION);
}

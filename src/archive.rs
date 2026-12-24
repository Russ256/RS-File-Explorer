//! Unpacks a file that a search found inside a ZIP file or the like, so that its app can open it.
//! The shell copies it, showing how far it is and asking for a password if there is one. Its own
//! Open only works in an Explorer window.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{E_FAIL, HWND};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::Shell::SHCreateItemFromParsingName;
use windows_sys::core::{GUID, HRESULT, PCWSTR};

use crate::com::{Com, check, create, get, method, wide_path};
use crate::fs_model;

const CLSID_FILE_OPERATION: GUID = GUID::from_u128(0x3ad05575_8857_4850_9277_11b85bdb8e09);
const IID_IFILEOPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);

/// Unpacks a file into a new temporary folder and returns where it is, or None if the user
/// cancelled that. It stays there, as nothing says when its app is done with it.
pub fn unpack(owner: HWND, path: &Path) -> Result<Option<PathBuf>, HRESULT> {
    let fail = |_| E_FAIL;
    let archive = fs_model::archive_of(path).ok_or(E_FAIL)?;
    let name = path.file_name().ok_or(E_FAIL)?;
    let id = format!("{}-{}", std::process::id(), unsafe { GetTickCount64() });
    let folder = std::env::temp_dir().join("RS File Explorer").join(id);
    std::fs::create_dir_all(&folder).map_err(fail)?;
    copy(owner, path, &folder)?;
    let file = folder.join(name);
    if !file.exists() {
        let _ = std::fs::remove_dir(&folder);
        return Ok(None);
    }
    // Windows warns about files from the internet by this mark, which the archive has if it is
    // from there. Without it the file isn't to be opened.
    let mark = |path: &Path| {
        let mut path = path.as_os_str().to_owned();
        path.push(":Zone.Identifier");
        path
    };
    if let Ok(zone) = std::fs::read(mark(archive)) {
        std::fs::write(mark(&file), zone).map_err(fail)?;
    }
    // Changes wouldn't get into the archive, so the app is to ask where to save them.
    if let Ok(meta) = file.metadata() {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        let _ = std::fs::set_permissions(&file, permissions);
    }
    Ok(Some(file))
}

/// Has the shell copy an item into a folder.
fn copy(owner: HWND, from: &Path, folder: &Path) -> Result<(), HRESULT> {
    type SetOwner = unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT;
    type CopyItem = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        PCWSTR,
        *mut c_void,
    ) -> HRESULT;
    type Perform = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    let item = |path: &Path| {
        let path = wide_path(path);
        get(|out| unsafe {
            SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &IID_ISHELLITEM, out)
        })
    };
    let (from, folder): (Com, Com) = (item(from)?, item(folder)?);
    let operation = create(&CLSID_FILE_OPERATION, &IID_IFILEOPERATION)?;
    unsafe {
        // IFileOperation::SetOwnerWindow, CopyItem and PerformOperations
        let set_owner: SetOwner = method(operation.0, 9);
        check(set_owner(operation.0, owner))?;
        let copy_item: CopyItem = method(operation.0, 16);
        check(copy_item(
            operation.0,
            from.0,
            folder.0,
            null_mut(),
            null_mut(),
        ))?;
        let perform: Perform = method(operation.0, 21);
        // It fails if it was cancelled too. Whether the file is there tells.
        perform(operation.0);
    }
    Ok(())
}

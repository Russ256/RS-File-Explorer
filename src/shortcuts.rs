//! Makes shortcuts, named and set up as Explorer's are.
//!
//! The shell has a command for this, but it doesn't say what it made, which Undo has to know.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{E_FAIL, MAX_PATH};
use windows_sys::Win32::Storage::FileSystem::CopyFileW;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::core::{BOOL, HRESULT, PCWSTR};

use crate::com::{check, create, from_wide, get_text, method, wide_path};
use crate::open_with::{CLSID_SHELL_LINK, IID_IPERSISTFILE, IID_ISHELLLINKW};

/// Makes a shortcut in `folder` to anything that has a place in the shell: a file, folder or drive.
/// Returns its path. It never replaces a file, as Windows picks a name that is free.
pub fn make(target: &Path, folder: &Path) -> Result<PathBuf, HRESULT> {
    if !folder.is_dir() {
        return Err(E_FAIL);
    }
    let mut item: *mut ITEMIDLIST = null_mut();
    unsafe {
        let name = wide_path(target);
        check(SHParseDisplayName(
            name.as_ptr(),
            null_mut(),
            &mut item,
            0,
            null_mut(),
        ))?;
        let made = make_for(item, target, folder);
        ILFree(item);
        made
    }
}

unsafe fn make_for(
    item: *const ITEMIDLIST,
    target: &Path,
    folder: &Path,
) -> Result<PathBuf, HRESULT> {
    unsafe {
        let mut name = [0u16; MAX_PATH as usize];
        let mut is_copy: BOOL = 0;
        let place = wide_path(folder);
        // The second adds " - Shortcut", in the language of Windows.
        let how = (SHGNLI_PIDL | SHGNLI_PREFIXNAME) as u32;
        let named = SHGetNewLinkInfoW(
            item.cast(),
            place.as_ptr(),
            name.as_mut_ptr(),
            &mut is_copy,
            how,
        );
        if named == 0 {
            return Err(E_FAIL);
        }
        let path = PathBuf::from(from_wide(&name));
        if is_copy != 0 {
            // A shortcut to a shortcut leads to the same place.
            let copied = CopyFileW(wide_path(target).as_ptr(), name.as_ptr(), 1);
            return if copied != 0 { Ok(path) } else { Err(E_FAIL) };
        }
        let link = create(&CLSID_SHELL_LINK, &IID_ISHELLLINKW)?;
        // IShellLinkW::SetIDList
        let set_item: unsafe extern "system" fn(*mut c_void, *const ITEMIDLIST) -> HRESULT =
            method(link.0, 5);
        check(set_item(link.0, item))?;
        // A program starts in its own folder.
        if let Some(parent) = target.parent().filter(|_| target.is_file()) {
            // IShellLinkW::SetWorkingDirectory
            let set_folder: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT =
                method(link.0, 9);
            set_folder(link.0, wide_path(parent).as_ptr());
        }
        let file = link.query(&IID_IPERSISTFILE)?;
        // IPersistFile::Save
        let save: unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL) -> HRESULT =
            method(file.0, 6);
        check(save(file.0, name.as_ptr(), 1))?;
        Ok(path)
    }
}

/// The user's desktop folder, which can have been moved, such as to OneDrive.
pub fn desktop() -> Option<PathBuf> {
    let found =
        get_text(|text| unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, 0, null_mut(), text) });
    found.map(PathBuf::from)
}

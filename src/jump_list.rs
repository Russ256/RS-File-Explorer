//! The list that right-clicking the app's button on the taskbar shows, which Windows calls a
//! jump list. It holds the Quick access links, as Explorer's does, and each opens a window at
//! its folder.
//!
//! Windows keeps the list, and shows it while the app is closed too. It is known by the
//! program's path, so nothing has to be set up for a shortcut that is pinned.

use std::ffi::c_void;
use std::path::Path;

use windows_sys::Win32::Foundation::{E_FAIL, MAX_PATH, PROPERTYKEY};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::core::{GUID, HRESULT, PCWSTR, w};

use crate::dnd::{method, wide_path};
use crate::fs_model;
use crate::quick::QuickLink;
use crate::search::{Com, check, create, get};

const IID_ICUSTOMDESTINATIONLIST: GUID = GUID::from_u128(0x6332debf_87b5_4670_90c0_5e57b408a49e);
const IID_IOBJECTARRAY: GUID = GUID::from_u128(0x92ca9dcd_5622_4bba_a805_5e9f541bd8c9);
const IID_IOBJECTCOLLECTION: GUID = GUID::from_u128(0x5632b1a4_e38a_400a_928a_d4cd63230295);
const IID_ISHELLLINKW: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_IPROPERTYSTORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
/// System.Title, which is what the list shows for a link.
const TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};

/// A PROPVARIANT that holds text.
#[repr(C)]
struct TextVariant {
    kind: u16,
    reserved: [u16; 3],
    text: PCWSTR,
    /// The union that `text` is in has room for two pointers.
    rest: usize,
}
const VT_LPWSTR: u16 = 31;
/// The longest path Windows has, in quotes and with a 0 at the end.
const LONGEST_ARGUMENT: usize = 32770;

type SetText = unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT;
type SetList = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;

/// Makes the list show these links. Needs COM to be set up on the thread. If Windows refuses,
/// the list stays as it was, which isn't worth a message.
pub fn update(links: &[QuickLink]) {
    let _ = try_update(links);
}

fn try_update(links: &[QuickLink]) -> Result<(), HRESULT> {
    let list = create(&DestinationList, &IID_ICUSTOMDESTINATIONLIST)?;
    let mut room = 0;
    let removed = get(|out| unsafe {
        // ICustomDestinationList::BeginList
        let begin: unsafe extern "system" fn(
            *mut c_void,
            *mut u32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(list.0, 4);
        begin(list.0, &mut room, &IID_IOBJECTARRAY, out)
    })?;
    // Windows refuses links that the user has just taken off the list.
    let removed = arguments(&removed);
    let exe = std::env::current_exe().map_err(|_| E_FAIL)?;

    let items = create(&EnumerableObjectCollection, &IID_IOBJECTCOLLECTION)?;
    let mut count = 0;
    for link in links {
        let argument = wide(&fs_model::command_line_arg(&link.path));
        if !removed.contains(&argument) {
            add(&items, &shell_link(&exe, link, &argument)?)?;
            count += 1;
        }
    }
    unsafe {
        // ICustomDestinationList::AppendCategory
        let append: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT =
            method(list.0, 5);
        // A heading of our own gets only so many rows, and none at all if the user has turned
        // off recent items in Windows' Settings. Windows' "Tasks" heading has neither limit.
        let headed = count > 0 && count <= room && append(list.0, w!("Quick access"), items.0) >= 0;
        if !headed && count > 0 {
            let add_tasks: SetList = method(list.0, 7);
            check(add_tasks(list.0, items.0))?;
        }
        // Without any items, this empties the list.
        let commit: unsafe extern "system" fn(*mut c_void) -> HRESULT = method(list.0, 8);
        check(commit(list.0))
    }
}

/// IObjectCollection::AddObject
fn add(collection: &Com, item: &Com) -> Result<(), HRESULT> {
    unsafe {
        let add: SetList = method(collection.0, 5);
        check(add(collection.0, item.0))
    }
}

/// A shortcut that starts the app at the link's folder.
fn shell_link(exe: &Path, link: &QuickLink, argument: &[u16]) -> Result<Com, HRESULT> {
    let item = create(&ShellLink, &IID_ISHELLLINKW)?;
    unsafe {
        let set_path: SetText = method(item.0, 20);
        check(set_path(item.0, wide_path(exe).as_ptr()))?;
        let set_arguments: SetText = method(item.0, 11);
        check(set_arguments(item.0, argument.as_ptr()))?;
        // The tooltip. It has a limit, and the link works without it.
        let set_description: SetText = method(item.0, 7);
        set_description(item.0, wide_path(&link.path).as_ptr());
        if let Some((file, index)) = icon_place(&link.path) {
            let set_icon: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT =
                method(item.0, 17);
            set_icon(item.0, file.as_ptr(), index);
        }

        let query: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(item.0, 0);
        let properties = get(|out| query(item.0, &IID_IPROPERTYSTORE, out))?;
        let name = wide(&link.name);
        let title = TextVariant {
            kind: VT_LPWSTR,
            reserved: [0; 3],
            text: name.as_ptr(),
            rest: 0,
        };
        let set: unsafe extern "system" fn(
            *mut c_void,
            *const PROPERTYKEY,
            *const TextVariant,
        ) -> HRESULT = method(properties.0, 6);
        check(set(properties.0, &TITLE, &title))?;
        let commit: unsafe extern "system" fn(*mut c_void) -> HRESULT = method(properties.0, 7);
        check(commit(properties.0))?;
    }
    Ok(item)
}

/// The file that a folder's icon is in, and which of the file's icons it is.
fn icon_place(folder: &Path) -> Option<([u16; MAX_PATH as usize], i32)> {
    unsafe {
        // As in `quick`, a network folder isn't asked for its own.
        if !folder.to_string_lossy().starts_with("\\\\") {
            let mut info: SHFILEINFOW = std::mem::zeroed();
            let size = size_of::<SHFILEINFOW>() as u32;
            let path = wide_path(folder);
            if SHGetFileInfoW(path.as_ptr(), 0, &mut info, size, SHGFI_ICONLOCATION) != 0
                // "*" is an icon that isn't in a file.
                && ![0, u16::from(b'*')].contains(&info.szDisplayName[0])
            {
                return Some((info.szDisplayName, info.iIcon));
            }
        }
        let mut info: SHSTOCKICONINFO = std::mem::zeroed();
        info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        (SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICONLOCATION, &mut info) >= 0)
            .then_some((info.szPath, info.iIcon))
    }
}

/// The arguments of the shortcuts in an IObjectArray, each ending with a 0.
fn arguments(links: &Com) -> Vec<Vec<u16>> {
    let mut found = Vec::new();
    unsafe {
        let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
            method(links.0, 3);
        let get_at: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(links.0, 4);
        let mut count = 0;
        get_count(links.0, &mut count);
        for index in 0..count {
            let Ok(link) = get(|out| get_at(links.0, index, &IID_ISHELLLINKW, out)) else {
                continue;
            };
            let get_arguments: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> HRESULT =
                method(link.0, 10);
            let mut text = vec![0u16; LONGEST_ARGUMENT];
            if get_arguments(link.0, text.as_mut_ptr(), text.len() as i32) >= 0 {
                let len = text.iter().take_while(|&&c| c != 0).count();
                text.truncate(len + 1);
                found.push(text);
            }
        }
    }
    found
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

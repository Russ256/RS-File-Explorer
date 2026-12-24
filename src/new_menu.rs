//! Explorer's own New menu: Folder, Shortcut and the kinds of file that Windows and the
//! programs on the computer offer to make.
//!
//! It comes from a menu extension that is part of Windows, the one Explorer uses, so what is
//! on it, the names of new items and what is in new files are Explorer's too. The extension
//! makes the item, then asks for the window it is in to let the user name it.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{GUID, HRESULT};

use crate::dnd::{IID_IUNKNOWN, method, release, same_guid, wide_path};

const CLSID_NEW_MENU: GUID = GUID::from_u128(0xd969a300_e7ff_11d0_a93b_00a0c90f2719);
const IID_ISHELLEXTINIT: GUID = GUID::from_u128(0x000214e8_0000_0000_c000_000000000046);
/// It has the methods of IContextMenu and IContextMenu2 too.
const IID_ICONTEXTMENU3: GUID = GUID::from_u128(0xbcfce0a0_ec17_11d0_8d10_00a0c90f2719);
const IID_IOBJECTWITHSITE: GUID = GUID::from_u128(0xfc4801a3_2ba9_11cf_a229_00aa003d7352);
const IID_ISERVICEPROVIDER: GUID = GUID::from_u128(0x6d5140c1_7436_11ce_8034_00aa006009fa);
/// Also the name of the service that provides it.
const IID_INEWMENUCLIENT: GUID = GUID::from_u128(0xdcb07fdc_3bb5_451c_90be_966644fed7b0);

/// The commands that the menu can use. Those of a menu it is put on must be below these.
const FIRST: u32 = 2000;
const LAST: u32 = 2999;

/// Told of a new item, and whether the user should be asked to name it.
pub type NewItemHandler = fn(PathBuf, bool);

/// A COM object, released when dropped.
struct Object(*mut c_void);

impl Object {
    /// Another of the object's interfaces.
    fn query(&self, iid: &GUID) -> Option<Object> {
        let mut other = Object(null_mut());
        unsafe {
            let query: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = method(self.0, 0);
            query(self.0, iid, &mut other.0);
        }
        (!other.0.is_null()).then_some(other)
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

/// The New menu for one folder. Must be kept until the menu it is on is closed and its
/// command, if picked, has been run.
pub struct NewMenu {
    extension: Object,
    /// The menu of things to make, once `add_to` has been called.
    submenu: Cell<HMENU>,
}

impl NewMenu {
    /// None if Windows won't give it. `made` is called for each item that is made.
    pub fn new(folder: &Path, made: NewItemHandler) -> Option<NewMenu> {
        unsafe {
            let mut extension = Object(null_mut());
            CoCreateInstance(
                &CLSID_NEW_MENU,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ICONTEXTMENU3,
                &mut extension.0,
            );
            if extension.0.is_null() {
                return None;
            }
            let init = extension.query(&IID_ISHELLEXTINIT)?;
            let pidl = ILCreateFromPathW(wide_path(folder).as_ptr());
            if pidl.is_null() {
                return None;
            }
            // IShellExtInit::Initialize
            let initialize: unsafe extern "system" fn(
                *mut c_void,
                *const ITEMIDLIST,
                *mut c_void,
                *mut c_void,
            ) -> HRESULT = method(init.0, 3);
            let ready = initialize(init.0, pidl, null_mut(), null_mut()) >= 0;
            ILFree(pidl);
            if !ready {
                return None;
            }
            let with_site = extension.query(&IID_IOBJECTWITHSITE)?;
            let site = Object(Site::create(made).cast());
            // IObjectWithSite::SetSite, which takes its own reference.
            let set_site: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                method(with_site.0, 3);
            set_site(with_site.0, site.0);
            Some(NewMenu {
                extension,
                submenu: Cell::new(null_mut()),
            })
        }
    }

    /// Puts "New", with its submenu, at `position` of a menu. Returns the submenu, which is
    /// filled when it opens, or null if there is none.
    pub fn add_to(&self, menu: HMENU, position: u32) -> HMENU {
        unsafe {
            // IContextMenu::QueryContextMenu
            let add: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT =
                method(self.extension.0, 3);
            add(self.extension.0, menu, position, FIRST, LAST, CMF_NORMAL);
            self.submenu.set(GetSubMenu(menu, position as i32));
        }
        self.submenu.get()
    }

    /// Handles a message that the menu sent its window: the extension fills the submenu when
    /// it opens, and draws its icons. Returns None if the message isn't for it.
    pub fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if msg == WM_INITMENUPOPUP && wparam as HMENU != self.submenu.get() {
            return None;
        }
        unsafe {
            // IContextMenu3::HandleMenuMsg2
            let handle: unsafe extern "system" fn(
                *mut c_void,
                u32,
                WPARAM,
                LPARAM,
                *mut LRESULT,
            ) -> HRESULT = method(self.extension.0, 7);
            let mut result = 0;
            (handle(self.extension.0, msg, wparam, lparam, &mut result) == S_OK).then_some(result)
        }
    }

    /// Runs a command picked from the menu, if it is one of these. The menu must still exist.
    pub fn run(&self, owner: HWND, command: usize) {
        if (FIRST as usize..=LAST as usize).contains(&command) {
            // A command's number, in place of its name.
            self.invoke(owner, (command - FIRST as usize) as *const u8);
        }
    }

    /// Makes a folder, as Folder on the menu does.
    pub fn make_folder(&self, owner: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            // It knows its commands only once it is on a menu.
            self.add_to(menu, 0);
            self.invoke(owner, c"NewFolder".as_ptr().cast());
            DestroyMenu(menu);
        }
    }

    fn invoke(&self, owner: HWND, verb: *const u8) {
        let mut info: CMINVOKECOMMANDINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<CMINVOKECOMMANDINFO>() as u32;
        info.hwnd = owner;
        info.lpVerb = verb;
        info.nShow = SW_SHOWNORMAL;
        unsafe {
            // IContextMenu::InvokeCommand
            let invoke: unsafe extern "system" fn(
                *mut c_void,
                *const CMINVOKECOMMANDINFO,
            ) -> HRESULT = method(self.extension.0, 4);
            invoke(self.extension.0, &info);
        }
    }
}

/// What the extension takes for the window that it is in: an IServiceProvider, which gives it
/// an INewMenuClient to tell of the items it makes. Each interface is a pointer to a vtable.
#[repr(C)]
struct Site {
    provider: &'static ProviderVtable,
    client: &'static ClientVtable,
    refs: Cell<u32>,
    made: NewItemHandler,
}

type QueryInterface =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type Count = unsafe extern "system" fn(*mut c_void) -> u32;

#[repr(C)]
struct ProviderVtable {
    query_interface: QueryInterface,
    add_ref: Count,
    release: Count,
    query_service: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
}

#[repr(C)]
struct ClientVtable {
    query_interface: QueryInterface,
    add_ref: Count,
    release: Count,
    include_items: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
    select_and_edit: unsafe extern "system" fn(*mut c_void, *const ITEMIDLIST, i32) -> HRESULT,
}

static PROVIDER_VTABLE: ProviderVtable = ProviderVtable {
    query_interface: provider_query,
    add_ref: provider_add_ref,
    release: provider_release,
    query_service,
};

static CLIENT_VTABLE: ClientVtable = ClientVtable {
    query_interface: client_query,
    add_ref: client_add_ref,
    release: client_release,
    include_items,
    select_and_edit,
};

impl Site {
    /// With one reference, for the caller to release.
    fn create(made: NewItemHandler) -> *mut Site {
        Box::into_raw(Box::new(Site {
            provider: &PROVIDER_VTABLE,
            client: &CLIENT_VTABLE,
            refs: Cell::new(1),
            made,
        }))
    }

    /// The site that an INewMenuClient pointer is part of.
    unsafe fn of_client(client: *mut c_void) -> *mut Site {
        unsafe { client.byte_sub(std::mem::offset_of!(Site, client)).cast() }
    }

    unsafe fn query(this: *mut Site, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        unsafe {
            if out.is_null() {
                return E_POINTER;
            }
            let iid = &*iid;
            *out = if same_guid(iid, &IID_IUNKNOWN) || same_guid(iid, &IID_ISERVICEPROVIDER) {
                this.cast()
            } else if same_guid(iid, &IID_INEWMENUCLIENT) {
                (&raw mut (*this).client).cast()
            } else {
                null_mut()
            };
            if (*out).is_null() {
                return E_NOINTERFACE;
            }
            Site::add_ref(this);
            S_OK
        }
    }

    unsafe fn add_ref(this: *mut Site) -> u32 {
        let refs = unsafe { &(*this).refs };
        refs.set(refs.get() + 1);
        refs.get()
    }

    unsafe fn release(this: *mut Site) -> u32 {
        let left = {
            let refs = unsafe { &(*this).refs };
            refs.set(refs.get() - 1);
            refs.get()
        };
        if left == 0 {
            drop(unsafe { Box::from_raw(this) });
        }
        left
    }
}

unsafe extern "system" fn provider_query(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe { Site::query(this.cast(), iid, out) }
}

unsafe extern "system" fn provider_add_ref(this: *mut c_void) -> u32 {
    unsafe { Site::add_ref(this.cast()) }
}

unsafe extern "system" fn provider_release(this: *mut c_void) -> u32 {
    unsafe { Site::release(this.cast()) }
}

unsafe extern "system" fn query_service(
    this: *mut c_void,
    service: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        if out.is_null() {
            return E_POINTER;
        }
        if same_guid(&*service, &IID_INEWMENUCLIENT) {
            return Site::query(this.cast(), iid, out);
        }
        *out = null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn client_query(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe { Site::query(Site::of_client(this), iid, out) }
}

unsafe extern "system" fn client_add_ref(this: *mut c_void) -> u32 {
    unsafe { Site::add_ref(Site::of_client(this)) }
}

unsafe extern "system" fn client_release(this: *mut c_void) -> u32 {
    unsafe { Site::release(Site::of_client(this)) }
}

/// INewMenuClient::IncludeItems: what the menu should offer.
unsafe extern "system" fn include_items(_this: *mut c_void, flags: *mut i32) -> HRESULT {
    if flags.is_null() {
        return E_POINTER;
    }
    unsafe { *flags = NMCII_ITEMS | NMCII_FOLDERS };
    S_OK
}

/// INewMenuClient::SelectAndEditItem: something was made.
unsafe extern "system" fn select_and_edit(
    this: *mut c_void,
    item: *const ITEMIDLIST,
    flags: i32,
) -> HRESULT {
    let mut path = [0u16; MAX_PATH as usize];
    unsafe {
        if SHGetPathFromIDListW(item, path.as_mut_ptr()) == 0 {
            return E_FAIL;
        }
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        let path = PathBuf::from(String::from_utf16_lossy(&path[..len]));
        ((*Site::of_client(this)).made)(path, flags & NMCSAEI_EDIT != 0);
    }
    S_OK
}

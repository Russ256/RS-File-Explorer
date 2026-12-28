//! Share, on the right-click menu of files: Windows' own window for sending them to people and apps.
//!
//! It comes from a menu extension that is part of Windows, the one Explorer uses, so sharing what is
//! in OneDrive is as in Explorer too. It shows its window over the one that it is used in, which it
//! asks its site for, and which has to be of the same process. The files are fetched from this
//! process when an app has been picked, which can be long after.
//!
//! Explorer's "Share with", a submenu of apps, can't be had: outside Explorer the extension that
//! makes it gives a plain Share instead.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Shell::{CMF_NORMAL, CMINVOKECOMMANDINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, GUID, HRESULT};

use crate::com::{Com, IID_IUNKNOWN, create, method, same_guid};
use crate::dnd;

/// Registered as the "ModernSharing" context menu handler of all files.
const CLSID_SHARE: GUID = GUID::from_u128(0xe2bf9676_5f8f_435c_97eb_11607a5bedf7);
const IID_ICONTEXTMENU: GUID = GUID::from_u128(0x000214e4_0000_0000_c000_000000000046);
const IID_ISHELLEXTINIT: GUID = GUID::from_u128(0x000214e8_0000_0000_c000_000000000046);
const IID_IOBJECTWITHSITE: GUID = GUID::from_u128(0xfc4801a3_2ba9_11cf_a229_00aa003d7352);
const IID_ISERVICEPROVIDER: GUID = GUID::from_u128(0x6d5140c1_7436_11ce_8034_00aa006009fa);
const IID_IOLEWINDOW: GUID = GUID::from_u128(0x00000114_0000_0000_c000_000000000046);

/// Shows the window over one of this process, without waiting for it. False if Windows can't.
pub fn show(owner: HWND, files: &[PathBuf]) -> bool {
    open(owner, files).is_some()
}

fn open(owner: HWND, files: &[PathBuf]) -> Option<()> {
    let data = dnd::data_object_for(files)?;
    let extension = create(&CLSID_SHARE, &IID_ICONTEXTMENU).ok()?;
    let init = extension.query(&IID_ISHELLEXTINIT).ok()?;
    let with_site = extension.query(&IID_IOBJECTWITHSITE).ok()?;
    let site = Com(Site::create(owner).cast());
    unsafe {
        // IShellExtInit::Initialize
        let initialize: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            *mut c_void,
            *mut c_void,
        ) -> HRESULT = method(init.0, 3);
        if initialize(init.0, null(), data.0, null_mut()) < 0 {
            return None;
        }
        // IObjectWithSite::SetSite, which takes its own reference.
        let set_site: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
            method(with_site.0, 3);
        set_site(with_site.0, site.0);
        // It knows its command only once it is on a menu.
        let menu = CreatePopupMenu();
        // IContextMenu::QueryContextMenu
        let add: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT =
            method(extension.0, 3);
        add(extension.0, menu, 0, 1, 100, CMF_NORMAL);
        let mut shown = false;
        if GetMenuItemCount(menu) > 0 {
            let mut info: CMINVOKECOMMANDINFO = std::mem::zeroed();
            info.cbSize = size_of::<CMINVOKECOMMANDINFO>() as u32;
            info.hwnd = owner;
            info.nShow = SW_SHOWNORMAL;
            // IContextMenu::InvokeCommand. The command is the first, whose number is 0.
            let invoke: unsafe extern "system" fn(
                *mut c_void,
                *const CMINVOKECOMMANDINFO,
            ) -> HRESULT = method(extension.0, 4);
            shown = invoke(extension.0, &info) >= 0;
        }
        DestroyMenu(menu);
        shown.then_some(())
    }
}

/// What the extension takes for the place that it is used in: an IServiceProvider that gives an
/// IOleWindow for any service that has one. Each interface is a pointer to a vtable.
#[repr(C)]
struct Site {
    provider: &'static ProviderVtable,
    window_of: &'static WindowVtable,
    refs: Cell<u32>,
    window: HWND,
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
struct WindowVtable {
    query_interface: QueryInterface,
    add_ref: Count,
    release: Count,
    get_window: unsafe extern "system" fn(*mut c_void, *mut HWND) -> HRESULT,
    context_sensitive_help: unsafe extern "system" fn(*mut c_void, BOOL) -> HRESULT,
}

impl Site {
    /// With one reference, for the caller to release.
    fn create(window: HWND) -> *mut Site {
        Box::into_raw(Box::new(Site {
            provider: &PROVIDER_VTABLE,
            window_of: &WINDOW_VTABLE,
            refs: Cell::new(1),
            window,
        }))
    }
}

static PROVIDER_VTABLE: ProviderVtable = ProviderVtable {
    query_interface: provider_query,
    add_ref: provider_add_ref,
    release: provider_release,
    query_service,
};

static WINDOW_VTABLE: WindowVtable = WindowVtable {
    query_interface: window_query,
    add_ref: window_add_ref,
    release: window_release,
    get_window,
    context_sensitive_help,
};

/// The site that an IOleWindow pointer is part of.
unsafe fn of_window(this: *mut c_void) -> *mut c_void {
    unsafe { this.byte_sub(std::mem::offset_of!(Site, window_of)) }
}

unsafe extern "system" fn provider_query(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        if out.is_null() {
            return E_POINTER;
        }
        let iid = &*iid;
        *out = if same_guid(iid, &IID_IUNKNOWN) || same_guid(iid, &IID_ISERVICEPROVIDER) {
            this
        } else if same_guid(iid, &IID_IOLEWINDOW) {
            this.byte_add(std::mem::offset_of!(Site, window_of))
        } else {
            null_mut()
        };
        if (*out).is_null() {
            return E_NOINTERFACE;
        }
        provider_add_ref(this);
        S_OK
    }
}

unsafe extern "system" fn provider_add_ref(this: *mut c_void) -> u32 {
    let refs = unsafe { &(*this.cast::<Site>()).refs };
    refs.set(refs.get() + 1);
    refs.get()
}

unsafe extern "system" fn provider_release(this: *mut c_void) -> u32 {
    let left = {
        let refs = unsafe { &(*this.cast::<Site>()).refs };
        refs.set(refs.get() - 1);
        refs.get()
    };
    if left == 0 {
        drop(unsafe { Box::from_raw(this.cast::<Site>()) });
    }
    left
}

unsafe extern "system" fn query_service(
    this: *mut c_void,
    _service: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        if out.is_null() {
            return E_POINTER;
        }
        if same_guid(&*iid, &IID_IOLEWINDOW) {
            return provider_query(this, iid, out);
        }
        *out = null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn window_query(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe { provider_query(of_window(this), iid, out) }
}

unsafe extern "system" fn window_add_ref(this: *mut c_void) -> u32 {
    unsafe { provider_add_ref(of_window(this)) }
}

unsafe extern "system" fn window_release(this: *mut c_void) -> u32 {
    unsafe { provider_release(of_window(this)) }
}

/// IOleWindow::GetWindow
unsafe extern "system" fn get_window(this: *mut c_void, out: *mut HWND) -> HRESULT {
    unsafe {
        if out.is_null() {
            return E_POINTER;
        }
        *out = (*of_window(this).cast::<Site>()).window;
        S_OK
    }
}

/// IOleWindow::ContextSensitiveHelp
unsafe extern "system" fn context_sensitive_help(_this: *mut c_void, _enter: BOOL) -> HRESULT {
    E_NOTIMPL
}

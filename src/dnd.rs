//! OLE drag and drop: the drop target that the tree and the list register, and the few COM
//! calls needed to start a drag and to read the files being dropped.
//!
//! windows-sys has raw functions only, no COM interfaces, so the shell's objects are called
//! through their vtables by hand, and the drop target builds its own vtable.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::*;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_USER};
use windows_sys::core::{GUID, HRESULT};

pub const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_IDROPTARGET: GUID = GUID::from_u128(0x00000122_0000_0000_c000_000000000046);
pub const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
const CLSID_DRAGDROPHELPER: GUID = GUID::from_u128(0x4657278a_411b_11d2_839a_00c04fd918d0);
const IID_IDROPTARGETHELPER: GUID = GUID::from_u128(0x4657278b_411b_11d2_839a_00c04fd918d0);
const IID_IDRAGSOURCEHELPER2: GUID = GUID::from_u128(0x83e07d0d_0c5f_4163_bf1a_60b274051e40);
/// IDragSourceHelper2::SetFlags: show the drop target's "Move to ..." text on the image.
const DSH_ALLOWDROPDESCRIPTIONTEXT: u32 = 0x1;

/// Keys held during a drag, as OLE reports them.
pub const MK_SHIFT: u32 = 0x4;
pub const MK_CONTROL: u32 = 0x8;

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

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT,
        lindex: -1,
        tymed: TYMED_HGLOBAL as u32,
    }
}

/// The paths in a file list (CF_HDROP), from the clipboard or a drop.
pub unsafe fn hdrop_paths(drop: HDROP) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        for i in 0..count {
            let len = DragQueryFileW(drop, i, null_mut(), 0);
            let mut buf = vec![0u16; len as usize + 1];
            DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
            paths.push(PathBuf::from(String::from_utf16_lossy(
                &buf[..len as usize],
            )));
        }
    }
    paths
}

/// The files and folders in a dragged data object; empty if it carries none (e.g. text).
pub unsafe fn dropped_files(data: *mut c_void) -> Vec<PathBuf> {
    if data.is_null() {
        return Vec::new();
    }
    unsafe {
        // IDataObject::GetData
        let get_data: unsafe extern "system" fn(
            *mut c_void,
            *const FORMATETC,
            *mut STGMEDIUM,
        ) -> HRESULT = method(data, 3);
        let format = hdrop_format();
        let mut medium: STGMEDIUM = std::mem::zeroed();
        if get_data(data, &format, &mut medium) < 0 {
            return Vec::new();
        }
        let paths = hdrop_paths(medium.u.hGlobal);
        ReleaseStgMedium(&mut medium);
        paths
    }
}

pub fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// The shell's own data object for some items in one folder: what Explorer puts on a drag,
/// so other apps (Explorer, mail, editors) accept it. Null if a path can't be found.
/// Release it with [`release`].
pub fn data_object_for(paths: &[PathBuf]) -> *mut c_void {
    let Some(folder) = paths.first().and_then(|p| p.parent()) else {
        return null_mut();
    };
    let parse = |path: &Path| {
        let mut pidl: *mut ITEMIDLIST = null_mut();
        let name = wide_path(path);
        let ok = unsafe { SHParseDisplayName(name.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) };
        (ok >= 0 && !pidl.is_null()).then_some(pidl)
    };
    let mut pidls = Vec::new();
    let mut data: *mut c_void = null_mut();
    if let Some(folder_pidl) = parse(folder) {
        pidls.push(folder_pidl);
        for path in paths {
            match parse(path) {
                Some(pidl) => pidls.push(pidl),
                None => break,
            }
        }
        if pidls.len() == paths.len() + 1 {
            // Each item's last ID is its name relative to the folder.
            let children: Vec<*const ITEMIDLIST> = pidls[1..]
                .iter()
                .map(|&p| unsafe { ILFindLastID(p) } as *const ITEMIDLIST)
                .collect();
            unsafe {
                SHCreateDataObject(
                    folder_pidl,
                    children.len() as u32,
                    children.as_ptr(),
                    null_mut(),
                    &IID_IDATAOBJECT,
                    &mut data,
                )
            };
        }
    }
    // The data object keeps copies of the IDs.
    for pidl in pidls {
        unsafe { ILFree(pidl) };
    }
    data
}

/// Runs a drag of `data` until the mouse is released, showing the same picture as
/// Explorer: the items' large icons or thumbnails with a count, and under them the drop
/// target's "Move to ..." or "Copy to ...". Returns the effect the drop target reported.
pub fn drag(owner: HWND, data: *mut c_void) -> u32 {
    unsafe {
        let mut helper: *mut c_void = null_mut();
        CoCreateInstance(
            &CLSID_DRAGDROPHELPER,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IDRAGSOURCEHELPER2,
            &mut helper,
        );
        if !helper.is_null() {
            // IDragSourceHelper2::SetFlags, which must come before the image is made.
            let set_flags: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
                method(helper, 5);
            set_flags(helper, DSH_ALLOWDROPDESCRIPTIONTEXT);
            // IDragSourceHelper::InitializeFromWindow with no window: the shell draws its
            // own picture of the items in the data object, as Explorer's is drawn.
            let init: unsafe extern "system" fn(
                *mut c_void,
                HWND,
                *mut POINT,
                *mut c_void,
            ) -> HRESULT = method(helper, 4);
            init(helper, null_mut(), null_mut(), data);
            release(helper);
        }
        let mut effect = DROPEFFECT_NONE;
        SHDoDragDrop(
            owner,
            data,
            null_mut(),
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        );
        effect
    }
}

/// DROPDESCRIPTION's image types.
pub const DROPIMAGE_INVALID: i32 = -1;
pub const DROPIMAGE_NONE: i32 = 0;
pub const DROPIMAGE_COPY: i32 = 1;
pub const DROPIMAGE_MOVE: i32 = 2;

#[repr(C)]
struct DropDescription {
    image: i32,
    message: [u16; 260],
    insert: [u16; 260],
}

fn copy_text(dst: &mut [u16; 260], text: &str) {
    for (d, c) in dst.iter_mut().take(259).zip(text.encode_utf16()) {
        *d = c;
    }
}

/// Sets the text under the drag image, as Explorer's "Move to Documents": `message` may
/// hold "%1", which the shell replaces with `insert` in bold. DROPIMAGE_INVALID clears it.
/// Some apps' data objects don't take it; then nothing changes.
/// `redraw` asks the picture to redraw now, for a change.
pub fn set_drop_description(
    data: *mut c_void,
    image: i32,
    message: &str,
    insert: &str,
    redraw: bool,
) {
    if data.is_null() {
        return;
    }
    let mut description = DropDescription {
        image,
        message: [0; 260],
        insert: [0; 260],
    };
    copy_text(&mut description.message, message);
    copy_text(&mut description.insert, insert);
    unsafe {
        set_data(data, windows_sys::w!("DropDescription"), &description);
        if image != DROPIMAGE_INVALID {
            // Over windows outside the app, the shell switches the picture's text off by
            // putting DisableDragText (TRUE) in the data, and nothing switches it back on,
            // so text set here on coming back never showed. Clear it, and say text is shown.
            let off: i32 = 0;
            set_data(data, windows_sys::w!("DisableDragText"), &off);
            let showing: i32 = 1;
            set_data(data, windows_sys::w!("IsShowingText"), &showing);
        }
        // The picture only redraws when its window is told to (DDWM_UPDATEWINDOW).
        let window = if redraw {
            drag_window(data)
        } else {
            null_mut()
        };
        if !window.is_null() {
            PostMessageW(window, WM_USER + 3, 0, 0);
        }
    }
}

fn format(name: *const u16) -> FORMATETC {
    FORMATETC {
        cfFormat: unsafe { RegisterClipboardFormatW(name) } as u16,
        ..hdrop_format()
    }
}

/// Puts `value` in the data object, in memory of its own, under the format `name`.
unsafe fn set_data<T>(data: *mut c_void, name: *const u16, value: &T) {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of::<T>());
        if memory.is_null() {
            return;
        }
        let bytes = GlobalLock(memory) as *mut u8;
        if bytes.is_null() {
            GlobalFree(memory);
            return;
        }
        std::ptr::copy_nonoverlapping(value as *const T as *const u8, bytes, size_of::<T>());
        GlobalUnlock(memory);
        let mut medium: STGMEDIUM = std::mem::zeroed();
        medium.tymed = TYMED_HGLOBAL as u32;
        medium.u.hGlobal = memory;
        // IDataObject::SetData, handing over the memory.
        let set: unsafe extern "system" fn(
            *mut c_void,
            *const FORMATETC,
            *mut STGMEDIUM,
            i32,
        ) -> HRESULT = method(data, 7);
        if set(data, &format(name), &mut medium, 1) < 0 {
            GlobalFree(memory);
        }
    }
}

/// The window showing the drag picture, which the shell names in the data object.
unsafe fn drag_window(data: *mut c_void) -> HWND {
    unsafe {
        let get: unsafe extern "system" fn(
            *mut c_void,
            *const FORMATETC,
            *mut STGMEDIUM,
        ) -> HRESULT = method(data, 3);
        let mut medium: STGMEDIUM = std::mem::zeroed();
        if get(data, &format(windows_sys::w!("DragWindow")), &mut medium) < 0 {
            return null_mut();
        }
        let mut window: HWND = null_mut();
        let handle = GlobalLock(medium.u.hGlobal) as *const u32;
        if !handle.is_null() {
            // Stored as 32 bits, as window handles are shared between 32- and 64-bit apps.
            window = *handle as usize as HWND;
            GlobalUnlock(medium.u.hGlobal);
        }
        ReleaseStgMedium(&mut medium);
        window
    }
}

/// The shell's drag-image helper on the receiving side: keeps the dragged items' picture
/// under the cursor while it is over our window.
pub struct DropImage(*mut c_void);

impl DropImage {
    pub fn new() -> Self {
        let mut helper: *mut c_void = null_mut();
        unsafe {
            CoCreateInstance(
                &CLSID_DRAGDROPHELPER,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IDROPTARGETHELPER,
                &mut helper,
            )
        };
        DropImage(helper)
    }

    pub fn enter(&self, target: HWND, data: *mut c_void, point: POINT, effect: u32) {
        if !self.0.is_null() {
            let mut point = point;
            unsafe {
                let f: unsafe extern "system" fn(
                    *mut c_void,
                    HWND,
                    *mut c_void,
                    *mut POINT,
                    u32,
                ) -> HRESULT = method(self.0, 3);
                f(self.0, target, data, &mut point, effect);
            }
        }
    }

    pub fn leave(&self) {
        if !self.0.is_null() {
            unsafe {
                let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = method(self.0, 4);
                f(self.0);
            }
        }
    }

    pub fn over(&self, point: POINT, effect: u32) {
        if !self.0.is_null() {
            let mut point = point;
            unsafe {
                let f: unsafe extern "system" fn(*mut c_void, *mut POINT, u32) -> HRESULT =
                    method(self.0, 5);
                f(self.0, &mut point, effect);
            }
        }
    }

    pub fn drop(&self, data: *mut c_void, point: POINT, effect: u32) {
        if !self.0.is_null() {
            let mut point = point;
            unsafe {
                let f: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    *mut POINT,
                    u32,
                ) -> HRESULT = method(self.0, 6);
                f(self.0, data, &mut point, effect);
            }
        }
    }

    /// Hides the picture while a pane redraws under it (highlight, scroll, expand), so it
    /// leaves no marks.
    pub fn show(&self, show: bool) {
        if !self.0.is_null() {
            unsafe {
                let f: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT = method(self.0, 7);
                f(self.0, show as i32);
            }
        }
    }
}

/// What happens over a pane during a drag. Points are in screen coordinates.
pub enum DropEvent {
    Enter {
        data: *mut c_void,
        keys: u32,
        point: POINT,
        allowed: u32,
    },
    Over {
        keys: u32,
        point: POINT,
        allowed: u32,
    },
    Leave,
    Drop {
        data: *mut c_void,
        keys: u32,
        point: POINT,
        allowed: u32,
    },
}

/// Handles a pane's drag events and returns the effect to show (DROPEFFECT_*).
pub type DropHandler = fn(pane: HWND, event: DropEvent) -> u32;

/// A COM IDropTarget for one pane, passing each event to a [`DropHandler`].
#[repr(C)]
struct DropTarget {
    vtable: &'static DropTargetVtable,
    refs: Cell<u32>,
    pane: HWND,
    handler: DropHandler,
}

#[repr(C)]
struct DropTargetVtable {
    query_interface:
        unsafe extern "system" fn(*mut DropTarget, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut DropTarget) -> u32,
    release: unsafe extern "system" fn(*mut DropTarget) -> u32,
    drag_enter:
        unsafe extern "system" fn(*mut DropTarget, *mut c_void, u32, POINTL, *mut u32) -> HRESULT,
    drag_over: unsafe extern "system" fn(*mut DropTarget, u32, POINTL, *mut u32) -> HRESULT,
    drag_leave: unsafe extern "system" fn(*mut DropTarget) -> HRESULT,
    drop: unsafe extern "system" fn(*mut DropTarget, *mut c_void, u32, POINTL, *mut u32) -> HRESULT,
}

static DROP_TARGET_VTABLE: DropTargetVtable = DropTargetVtable {
    query_interface,
    add_ref,
    release: release_target,
    drag_enter,
    drag_over,
    drag_leave,
    drop: drop_files,
};

pub fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

unsafe extern "system" fn query_interface(
    this: *mut DropTarget,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        if out.is_null() {
            return E_POINTER;
        }
        if same_guid(&*iid, &IID_IUNKNOWN) || same_guid(&*iid, &IID_IDROPTARGET) {
            add_ref(this);
            *out = this.cast();
            S_OK
        } else {
            *out = null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref(this: *mut DropTarget) -> u32 {
    let refs = unsafe { &(*this).refs };
    refs.set(refs.get() + 1);
    refs.get()
}

unsafe extern "system" fn release_target(this: *mut DropTarget) -> u32 {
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

fn screen_point(point: POINTL) -> POINT {
    POINT {
        x: point.x,
        y: point.y,
    }
}

unsafe extern "system" fn drag_enter(
    this: *mut DropTarget,
    data: *mut c_void,
    keys: u32,
    point: POINTL,
    effect: *mut u32,
) -> HRESULT {
    unsafe {
        let target = &*this;
        let event = DropEvent::Enter {
            data,
            keys,
            point: screen_point(point),
            allowed: *effect,
        };
        *effect = (target.handler)(target.pane, event);
    }
    S_OK
}

unsafe extern "system" fn drag_over(
    this: *mut DropTarget,
    keys: u32,
    point: POINTL,
    effect: *mut u32,
) -> HRESULT {
    unsafe {
        let target = &*this;
        let event = DropEvent::Over {
            keys,
            point: screen_point(point),
            allowed: *effect,
        };
        *effect = (target.handler)(target.pane, event);
    }
    S_OK
}

unsafe extern "system" fn drag_leave(this: *mut DropTarget) -> HRESULT {
    unsafe {
        let target = &*this;
        (target.handler)(target.pane, DropEvent::Leave);
    }
    S_OK
}

unsafe extern "system" fn drop_files(
    this: *mut DropTarget,
    data: *mut c_void,
    keys: u32,
    point: POINTL,
    effect: *mut u32,
) -> HRESULT {
    unsafe {
        let target = &*this;
        let event = DropEvent::Drop {
            data,
            keys,
            point: screen_point(point),
            allowed: *effect,
        };
        *effect = (target.handler)(target.pane, event);
    }
    S_OK
}

/// Lets files be dropped on `pane`. OLE holds the target until [`RevokeDragDrop`] or exit.
pub fn register(pane: HWND, handler: DropHandler) {
    let target = Box::into_raw(Box::new(DropTarget {
        vtable: &DROP_TARGET_VTABLE,
        refs: Cell::new(1),
        pane,
        handler,
    }));
    unsafe {
        RegisterDragDrop(pane, target.cast());
        // OLE took its own reference.
        release_target(target);
    }
}

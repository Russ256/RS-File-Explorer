//! OLE drag and drop: the drop target that the tree and the list register, and the few COM
//! calls needed to start a drag and to read the files being dropped.
//!
//! The drop target builds its own vtable, as windows-sys has no COM interfaces (see `com.rs`).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::rc::Rc;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible, KillTimer,
    PostMessageW, SetTimer, USER_TIMER_MINIMUM, WM_USER,
};
use windows_sys::core::{GUID, HRESULT};

use crate::com::{Com, IID_IUNKNOWN, get, get_text, id_list_of, method, release, same_guid};
use crate::fs_model;
use crate::quick::{SFGAO_FOLDER, SFGAO_STREAM};

pub const IID_IDROPTARGET: GUID = GUID::from_u128(0x00000122_0000_0000_c000_000000000046);
pub const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
const CLSID_DRAGDROPHELPER: GUID = GUID::from_u128(0x4657278a_411b_11d2_839a_00c04fd918d0);
const IID_ISHELLITEMARRAY: GUID = GUID::from_u128(0xb63ea76d_1f85_456f_a19c_48159efa858b);
const IID_IDROPTARGETHELPER: GUID = GUID::from_u128(0x4657278b_411b_11d2_839a_00c04fd918d0);
const IID_IDRAGSOURCEHELPER2: GUID = GUID::from_u128(0x83e07d0d_0c5f_4163_bf1a_60b274051e40);
/// IDragSourceHelper2::SetFlags: show the drop target's "Move to ..." text on the image.
const DSH_ALLOWDROPDESCRIPTIONTEXT: u32 = 0x1;

/// Tells the window with the drag's picture to redraw it.
const DDWM_UPDATEWINDOW: u32 = WM_USER + 3;

/// Keys held during a drag, as OLE reports them.
pub const MK_SHIFT: u32 = 0x4;
pub const MK_CONTROL: u32 = 0x8;
pub const MK_ALT: u32 = 0x20;
/// The right mouse button. It isn't among them any more when the items are dropped.
pub const MK_RBUTTON: u32 = 0x2;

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

/// The items in a dragged data object, as an IShellItemArray.
unsafe fn dropped_array(data: *mut c_void) -> Option<Com> {
    get(|out| unsafe { SHCreateShellItemArrayFromDataObject(data, &IID_ISHELLITEMARRAY, out) }).ok()
}

/// What is in a dragged data object: the paths of files, folders and computers, and for what only
/// the shell knows its item ID list (`fs_model::ID_LIST`). Empty if it carries none (e.g. text).
pub unsafe fn dropped_items(data: *mut c_void) -> Vec<PathBuf> {
    let files = unsafe { dropped_files(data) };
    if !files.is_empty() || data.is_null() {
        return files;
    }
    let mut found = Vec::new();
    unsafe {
        let Some(items) = dropped_array(data) else {
            return found;
        };
        // IShellItemArray::GetCount and GetItemAt
        type Count = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
        type ItemAt = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        let (count_of, item_at): (Count, ItemAt) = (method(items.0, 7), method(items.0, 8));
        let mut count = 0;
        count_of(items.0, &mut count);
        for index in 0..count {
            let Ok(item) = get(|out| item_at(items.0, index, out)) else {
                return Vec::new();
            };
            let mut id_list: *mut ITEMIDLIST = null_mut();
            if SHGetIDListFromObject(item.0, &mut id_list) < 0 {
                return Vec::new();
            }
            let name =
                get_text(|text| SHGetNameFromIDList(id_list, SIGDN_DESKTOPABSOLUTEPARSING, text));
            let server = name.as_deref().and_then(fs_model::server_from_shell);
            found.push(match server {
                Some(server) => PathBuf::from(server),
                None => {
                    let size = ILGetSize(id_list) as usize;
                    let bytes = std::slice::from_raw_parts(id_list.cast(), size);
                    PathBuf::from(format!("{}{}", fs_model::ID_LIST, fs_model::hex(bytes)))
                }
            });
            ILFree(id_list);
        }
    }
    found
}

/// Whether what is in a dragged data object are all folders, or computers. An archive is a file.
pub unsafe fn has_only_folders(data: *mut c_void) -> bool {
    // IShellItemArray::GetAttributes
    type Attributes = unsafe extern "system" fn(*mut c_void, i32, u32, *mut u32) -> HRESULT;
    unsafe {
        let Some(items) = dropped_array(data) else {
            return false;
        };
        let attributes: Attributes = method(items.0, 6);
        let has = |how, wanted: u32| {
            let mut found = 0;
            attributes(items.0, how, wanted, &mut found) >= 0 && found & wanted != 0
        };
        has(SIATTRIBFLAGS_AND, SFGAO_FOLDER) && !has(SIATTRIBFLAGS_OR, SFGAO_STREAM)
    }
}

/// The files and folders in a dragged data object; empty if it carries none.
unsafe fn dropped_files(data: *mut c_void) -> Vec<PathBuf> {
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

/// The shell's own data object for some items, which can be in different folders: what Explorer
/// puts on a drag, so other apps (Explorer, mail, editors) accept it. None if a path can't be
/// found.
pub fn data_object_for(paths: &[PathBuf]) -> Option<Com> {
    bind(&shell_items(paths)?, &BHID_DataObject, &IID_IDATAOBJECT)
}

/// Has an IShellItemArray make something for its items, of the kind that both ids name.
pub fn bind(items: &Com, handler: &GUID, kind: &GUID) -> Option<Com> {
    // IShellItemArray::BindToHandler
    type Bind = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    let bind: Bind = unsafe { method(items.0, 3) };
    get(|out| unsafe { bind(items.0, null_mut(), handler, kind, out) }).ok()
}

/// The items at some paths, as an IShellItemArray. None if any of them can't be found.
pub fn shell_items(paths: &[PathBuf]) -> Option<Com> {
    let mut pidls: Vec<*const ITEMIDLIST> = Vec::new();
    for path in paths {
        let pidl = id_list_of(path);
        if pidl.is_null() {
            break;
        }
        pidls.push(pidl);
    }
    let items = (!paths.is_empty() && pidls.len() == paths.len()).then(|| {
        get(|out| unsafe {
            SHCreateShellItemArrayFromIDLists(pidls.len() as u32, pidls.as_ptr(), out)
        })
    });
    // The array keeps copies of the IDs.
    for pidl in pidls {
        unsafe { ILFree(pidl) };
    }
    items?.ok()
}

/// Runs a drag of `data`, which is for the items at `paths` and can have the effects that are
/// `allowed`, until the mouse is released, showing
/// the same picture as Explorer: the items' large icons or thumbnails with a count, and under
/// them the drop target's "Move to ..." or "Copy to ...". Returns the effect the drop target
/// reported.
pub fn drag(owner: HWND, data: *mut c_void, paths: &[PathBuf], allowed: DROPEFFECT) -> u32 {
    let mut effect = DROPEFFECT_NONE;
    let _stand_in = StandIn::start(owner, data, paths);
    unsafe {
        make_picture(data);
        SHDoDragDrop(owner, data, null_mut(), allowed, &mut effect);
    }
    effect
}

/// Puts the picture of the items in `data` with it.
unsafe fn make_picture(data: *mut c_void) {
    unsafe {
        let mut helper: *mut c_void = null_mut();
        CoCreateInstance(
            &CLSID_DRAGDROPHELPER,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IDRAGSOURCEHELPER2,
            &mut helper,
        );
        if helper.is_null() {
            return;
        }
        // IDragSourceHelper2::SetFlags, which must come before the image is made.
        let set_flags: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = method(helper, 5);
        set_flags(helper, DSH_ALLOWDROPDESCRIPTIONTEXT);
        // IDragSourceHelper::InitializeFromWindow with no window: the shell draws its own
        // picture of the items in the data object, as Explorer's is drawn.
        let init: unsafe extern "system" fn(*mut c_void, HWND, *mut POINT, *mut c_void) -> HRESULT =
            method(helper, 4);
        init(helper, null_mut(), null_mut(), data);
        release(helper);
    }
}

/// Shows the drag's picture in place of another app's window for it, when that can't draw the
/// label. Windows' desktop can't unless a File Explorer window is open: then the window it makes
/// has no room for the label, and even in a larger one the text is on a black patch. Each app
/// that is dragged over draws the picture itself, so the shell's helper in this process, which
/// can, is given the drag as well, and the other window is cut away.
struct StandIn {
    timer: usize,
}

struct Standing {
    owner: HWND,
    data: *mut c_void,
    paths: Vec<PathBuf>,
    showing: RefCell<Option<Showing>>,
}

/// The picture while it is shown for another app.
struct Showing {
    /// The other app's window.
    hidden: HWND,
    image: DropImage,
    /// The same items again. The shell keeps its notes on the picture with the data, and the
    /// other app's would be mixed up with these.
    data: Com,
    /// The label's DropDescription.
    label: Vec<u8>,
}

impl Drop for Showing {
    fn drop(&mut self) {
        self.image.leave();
        // Not in a Drop of DropImage: the window's own lasts as long as the app, and would be
        // released while the thread is ending.
        unsafe { release(self.image.0) };
        self.image.0 = null_mut();
    }
}

thread_local!(static STANDING: RefCell<Option<Rc<Standing>>> = const { RefCell::new(None) });

impl StandIn {
    fn start(owner: HWND, data: *mut c_void, paths: &[PathBuf]) -> Self {
        STANDING.set(Some(Rc::new(Standing {
            owner,
            data,
            paths: paths.to_vec(),
            showing: RefCell::new(None),
        })));
        // The drag's own loop runs this timer. It also moves the picture.
        let timer = unsafe { SetTimer(null_mut(), 0, USER_TIMER_MINIMUM, Some(stand_in)) };
        StandIn { timer }
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        unsafe { KillTimer(null_mut(), self.timer) };
        stop_standing_in();
        STANDING.set(None);
    }
}

unsafe extern "system" fn stand_in(_: HWND, _: u32, _: usize, _: u32) {
    if let Some(standing) = STANDING.with_borrow(Option::clone) {
        // Taken out meanwhile, as this can run again while the shell is called.
        let showing = standing.showing.take();
        let showing = unsafe { standing.check(showing) };
        standing.showing.replace(showing);
    }
}

/// Takes the picture away again, before the next window makes its own.
fn stop_standing_in() {
    if let Some(standing) = STANDING.with_borrow(Option::clone) {
        drop(standing.showing.take());
    }
}

impl Standing {
    unsafe fn check(&self, showing: Option<Showing>) -> Option<Showing> {
        let label = unsafe { bytes(self.data, windows_sys::w!("DropDescription")) };
        let mut point = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut point) };
        let mut showing = match showing {
            // Its app destroys the window as the drag leaves it.
            Some(showing) if unsafe { IsWindow(showing.hidden) } != 0 => showing,
            Some(_) => return None,
            None => {
                let hidden = unsafe { drag_window(self.data) };
                if !unsafe { lacks_label(hidden) } || !has_label(&label) {
                    return None;
                }
                // Cut down to nothing. The other app shows it again at once if it is hidden.
                unsafe { SetWindowRgn(hidden, CreateRectRgn(0, 0, 0, 0), 0) };
                let data = data_object_for(&self.paths)?;
                unsafe { make_picture(data.0) };
                let mut showing = Showing {
                    hidden,
                    image: DropImage::new(),
                    data,
                    label: Vec::new(),
                };
                showing.set_label(&label);
                let (image, data) = (&showing.image, showing.data.0);
                image.enter(self.owner, data, point, DROPEFFECT_COPY);
                showing
            }
        };
        showing.image.over(point, DROPEFFECT_COPY);
        showing.set_label(&label);
        Some(showing)
    }
}

impl Showing {
    fn set_label(&mut self, label: &[u8]) {
        if self.label == label || !has_label(label) {
            return;
        }
        self.label = label.to_vec();
        let (off, on) = (0i32, 1i32);
        let data = self.data.0;
        unsafe {
            let name = windows_sys::w!("DropDescription");
            set_bytes(data, name, label.as_ptr(), label.len());
            set_data(data, windows_sys::w!("DisableDragText"), &off);
            set_data(data, windows_sys::w!("IsShowingText"), &on);
            let window = drag_window(data);
            if !window.is_null() {
                PostMessageW(window, DDWM_UPDATEWINDOW, 0, 0);
            }
        }
    }
}

/// Whether a DropDescription has something to show: it starts with the image's type.
fn has_label(description: &[u8]) -> bool {
    description.len() >= size_of::<DropDescription>()
        && description[..4] != DROPIMAGE_INVALID.to_ne_bytes()
}

/// Whether `window`, another app's for the drag's picture, is too narrow to have been made for a
/// label. One that was is 390 wide at 100%, whatever the label.
unsafe fn lacks_label(window: HWND) -> bool {
    unsafe {
        if window.is_null() || IsWindowVisible(window) == 0 {
            return false;
        }
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        let mut place: RECT = std::mem::zeroed();
        GetWindowRect(window, &mut place);
        let dpi = GetDpiForWindow(window) as i32;
        process != std::process::id() && (place.right - place.left) * 96 < 300 * dpi
    }
}

/// DROPDESCRIPTION's image types.
pub const DROPIMAGE_INVALID: i32 = -1;
pub const DROPIMAGE_NONE: i32 = 0;
pub const DROPIMAGE_COPY: i32 = 1;
pub const DROPIMAGE_MOVE: i32 = 2;
pub const DROPIMAGE_LINK: i32 = 4;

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
        // The picture only redraws when its window is told to.
        let window = if redraw {
            drag_window(data)
        } else {
            null_mut()
        };
        if !window.is_null() {
            PostMessageW(window, DDWM_UPDATEWINDOW, 0, 0);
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
    unsafe { set_bytes(data, name, value as *const T as *const u8, size_of::<T>()) }
}

unsafe fn set_bytes(data: *mut c_void, name: *const u16, value: *const u8, size: usize) {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, size);
        if memory.is_null() {
            return;
        }
        let bytes = GlobalLock(memory) as *mut u8;
        if bytes.is_null() {
            GlobalFree(memory);
            return;
        }
        std::ptr::copy_nonoverlapping(value, bytes, size);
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
    // Stored as 32 bits, as window handles are shared between 32- and 64-bit apps.
    let window = unsafe { bytes(data, windows_sys::w!("DragWindow")) };
    match window.first_chunk() {
        Some(window) => u32::from_ne_bytes(*window) as usize as HWND,
        None => null_mut(),
    }
}

/// What the data object has in memory under the format `name`; empty if it has nothing.
unsafe fn bytes(data: *mut c_void, name: *const u16) -> Vec<u8> {
    unsafe {
        let get: unsafe extern "system" fn(
            *mut c_void,
            *const FORMATETC,
            *mut STGMEDIUM,
        ) -> HRESULT = method(data, 3);
        let mut medium: STGMEDIUM = std::mem::zeroed();
        if get(data, &format(name), &mut medium) < 0 {
            return Vec::new();
        }
        let memory = medium.u.hGlobal;
        let start = GlobalLock(memory) as *const u8;
        let mut bytes = Vec::new();
        if !start.is_null() {
            bytes = std::slice::from_raw_parts(start, GlobalSize(memory)).to_vec();
            GlobalUnlock(memory);
        }
        ReleaseStgMedium(&mut medium);
        bytes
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
    stop_standing_in();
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

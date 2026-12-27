//! Copies and moves files the way File Explorer does, for paste and drop.
//!
//! Windows does the work and shows its own dialogs, above all the one that asks whether to
//! replace or skip files whose names are taken. What was chosen there matters to Undo, which
//! must never take a file that was there before for one that was just copied. The older
//! `SHFileOperationW` doesn't tell, so this uses `IFileOperation`, which reports on each item to
//! a `Sink`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::core::{GUID, HRESULT, PCWSTR};

use crate::com::{Com, IID_IUNKNOWN, check, create, get, get_text, method, same_guid, wide_path};
use crate::fs_model::Transfer;
use crate::recycle::same_path;

const IID_IFILEOPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const IID_SINK: GUID = GUID::from_u128(0x04b0f1a7_9490_44bc_96e1_4296a31252e2);

/// Copies the items, or moves them if `cut`, asking the user what to do where a name is taken.
/// Sets where each one ended up (`Transfer::landed`). Those that Windows can't find are left out
/// and returned.
pub fn run(owner: HWND, items: &mut [Transfer], cut: bool) -> Vec<usize> {
    let all = || (0..items.len()).collect();
    let Ok(operation) = create(&FileOperation, &IID_IFILEOPERATION) else {
        return all();
    };
    let sink = Sink::create(items.iter().map(|item| item.from.clone()).collect());
    let reference = Com(sink.cast());
    let mut missing = Vec::new();
    unsafe {
        // IFileOperation::SetOwnerWindow and SetOperationFlags
        let set_owner: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT =
            method(operation.0, 9);
        set_owner(operation.0, owner);
        let set_flags: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
            method(operation.0, 5);
        set_flags(operation.0, FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR);
        // IFileOperation::Advise. Without its reports nothing could be undone safely.
        let advise: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> HRESULT =
            method(operation.0, 3);
        let mut cookie = 0;
        if advise(operation.0, reference.0, &mut cookie) < 0 {
            return all();
        }
        // They nearly always all go to one folder.
        let mut folder: Option<(&Path, Com)> = None;
        for (index, item) in items.iter().enumerate() {
            let parent = item.to.parent().unwrap_or(&item.to);
            if folder.as_ref().is_none_or(|(path, _)| *path != parent) {
                folder = shell_item(parent).ok().map(|found| (parent, found));
            }
            let added = match (&folder, shell_item(&item.from)) {
                (Some((_, folder)), Ok(source)) => add(&operation, &source, folder, &item.to, cut),
                _ => Err(E_FAIL),
            };
            if added.is_err() {
                missing.push(index);
            }
        }
        if missing.len() < items.len() {
            // IFileOperation::PerformOperations
            let perform: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                method(operation.0, 21);
            perform(operation.0);
        }
        // IFileOperation::Unadvise
        let unadvise: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
            method(operation.0, 4);
        unadvise(operation.0, cookie);
        let landed = (*sink).landed.take();
        for (item, name) in items.iter_mut().zip(landed) {
            item.landed = name;
        }
    }
    missing
}

/// IFileOperation::MoveItem or CopyItem, which only take note of what is to be done.
unsafe fn add(
    operation: &Com,
    source: &Com,
    folder: &Com,
    to: &Path,
    cut: bool,
) -> Result<(), HRESULT> {
    let name = wide_path(Path::new(to.file_name().unwrap_or_default()));
    unsafe {
        let add: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            PCWSTR,
            *mut c_void,
        ) -> HRESULT = method(operation.0, if cut { 14 } else { 16 });
        check(add(
            operation.0,
            source.0,
            folder.0,
            name.as_ptr(),
            null_mut(),
        ))
    }
}

fn shell_item(path: &Path) -> Result<Com, HRESULT> {
    let path = wide_path(path);
    get(|out| unsafe {
        SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &IID_ISHELLITEM, out)
    })
}

/// The path of an IShellItem.
unsafe fn path_of(item: *mut c_void) -> Option<PathBuf> {
    if item.is_null() {
        return None;
    }
    get_text(|out| unsafe {
        // IShellItem::GetDisplayName
        let name: unsafe extern "system" fn(*mut c_void, SIGDN, *mut *mut u16) -> HRESULT =
            method(item, 5);
        name(item, SIGDN_FILESYSPATH, out)
    })
    .map(PathBuf::from)
}

/// An IFileOperationProgressSink, which notes what became of each item.
#[repr(C)]
struct Sink {
    vtable: &'static SinkVtable,
    refs: Cell<u32>,
    sources: Vec<PathBuf>,
    /// The name that each of the sources has where it went, for those that did.
    landed: RefCell<Vec<Option<String>>>,
    /// Where to look for the next source, as they come in order.
    next: Cell<usize>,
}

type Done = unsafe extern "system" fn(
    *mut Sink,
    u32,
    *mut c_void,
    *mut c_void,
    PCWSTR,
    HRESULT,
    *mut c_void,
) -> HRESULT;

#[repr(C)]
struct SinkVtable {
    query_interface: unsafe extern "system" fn(*mut Sink, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Sink) -> u32,
    release: unsafe extern "system" fn(*mut Sink) -> u32,
    start_operations: unsafe extern "system" fn(*mut Sink) -> HRESULT,
    finish_operations: unsafe extern "system" fn(*mut Sink, HRESULT) -> HRESULT,
    pre_rename: unsafe extern "system" fn(*mut Sink, u32, *mut c_void, PCWSTR) -> HRESULT,
    post_rename: unsafe extern "system" fn(
        *mut Sink,
        u32,
        *mut c_void,
        PCWSTR,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    pre_move:
        unsafe extern "system" fn(*mut Sink, u32, *mut c_void, *mut c_void, PCWSTR) -> HRESULT,
    post_move: Done,
    pre_copy:
        unsafe extern "system" fn(*mut Sink, u32, *mut c_void, *mut c_void, PCWSTR) -> HRESULT,
    post_copy: Done,
    pre_delete: unsafe extern "system" fn(*mut Sink, u32, *mut c_void) -> HRESULT,
    post_delete:
        unsafe extern "system" fn(*mut Sink, u32, *mut c_void, HRESULT, *mut c_void) -> HRESULT,
    pre_new: unsafe extern "system" fn(*mut Sink, u32, *mut c_void, PCWSTR) -> HRESULT,
    post_new: unsafe extern "system" fn(
        *mut Sink,
        u32,
        *mut c_void,
        PCWSTR,
        PCWSTR,
        u32,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    update_progress: unsafe extern "system" fn(*mut Sink, u32, u32) -> HRESULT,
    reset_timer: unsafe extern "system" fn(*mut Sink) -> HRESULT,
    pause_timer: unsafe extern "system" fn(*mut Sink) -> HRESULT,
    resume_timer: unsafe extern "system" fn(*mut Sink) -> HRESULT,
}

static SINK_VTABLE: SinkVtable = SinkVtable {
    query_interface,
    add_ref,
    release,
    start_operations: nothing,
    finish_operations,
    pre_rename,
    post_rename,
    pre_move: before,
    post_move: after,
    pre_copy: before,
    post_copy: after,
    pre_delete,
    post_delete,
    pre_new: pre_rename,
    post_new,
    update_progress,
    reset_timer: nothing,
    pause_timer: nothing,
    resume_timer: nothing,
};

impl Sink {
    /// With one reference, for the caller to release.
    fn create(sources: Vec<PathBuf>) -> *mut Sink {
        Box::into_raw(Box::new(Sink {
            vtable: &SINK_VTABLE,
            refs: Cell::new(1),
            landed: RefCell::new(vec![None; sources.len()]),
            sources,
            next: Cell::new(0),
        }))
    }
}

unsafe extern "system" fn query_interface(
    this: *mut Sink,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        if out.is_null() {
            return E_POINTER;
        }
        if same_guid(&*iid, &IID_IUNKNOWN) || same_guid(&*iid, &IID_SINK) {
            add_ref(this);
            *out = this.cast();
            return S_OK;
        }
        *out = null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn add_ref(this: *mut Sink) -> u32 {
    let refs = unsafe { &(*this).refs };
    refs.set(refs.get() + 1);
    refs.get()
}

unsafe extern "system" fn release(this: *mut Sink) -> u32 {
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

/// PostMoveItem and PostCopyItem. They are also called for what is in a folder.
unsafe extern "system" fn after(
    this: *mut Sink,
    _flags: u32,
    item: *mut c_void,
    _folder: *mut c_void,
    _name: PCWSTR,
    result: HRESULT,
    made: *mut c_void,
) -> HRESULT {
    // Skipping counts as a success.
    if result < 0 || result == COPYENGINE_S_USER_IGNORED {
        return S_OK;
    }
    unsafe {
        let this = &*this;
        let (Some(from), Some(made)) = (path_of(item), path_of(made)) else {
            return S_OK;
        };
        let count = this.sources.len();
        let start = this.next.get();
        let found = (start..count)
            .chain(0..start)
            .find(|&i| same_path(&this.sources[i], &from));
        if let (Some(index), Some(name)) = (found, made.file_name()) {
            this.landed.borrow_mut()[index] = Some(name.to_string_lossy().into_owned());
            this.next.set((index + 1) % count);
        }
    }
    S_OK
}

// The rest has nothing to tell.

unsafe extern "system" fn nothing(_this: *mut Sink) -> HRESULT {
    S_OK
}

unsafe extern "system" fn finish_operations(_this: *mut Sink, _result: HRESULT) -> HRESULT {
    S_OK
}

/// Also PreNewItem, which has the same arguments.
unsafe extern "system" fn pre_rename(
    _this: *mut Sink,
    _flags: u32,
    _item: *mut c_void,
    _name: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn post_rename(
    _this: *mut Sink,
    _flags: u32,
    _item: *mut c_void,
    _name: PCWSTR,
    _result: HRESULT,
    _made: *mut c_void,
) -> HRESULT {
    S_OK
}

/// PreMoveItem and PreCopyItem.
unsafe extern "system" fn before(
    _this: *mut Sink,
    _flags: u32,
    _item: *mut c_void,
    _folder: *mut c_void,
    _name: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn pre_delete(_this: *mut Sink, _flags: u32, _item: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn post_delete(
    _this: *mut Sink,
    _flags: u32,
    _item: *mut c_void,
    _result: HRESULT,
    _made: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn post_new(
    _this: *mut Sink,
    _flags: u32,
    _folder: *mut c_void,
    _name: PCWSTR,
    _template: PCWSTR,
    _attributes: u32,
    _result: HRESULT,
    _made: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn update_progress(_this: *mut Sink, _total: u32, _done: u32) -> HRESULT {
    S_OK
}

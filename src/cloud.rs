//! OneDrive, and other clouds that keep their files in a folder in the same way: which there
//! are, whether their items are on this device, and changing that.
//!
//! A cloud's program puts it in Explorer's navigation pane through the registry, which is where
//! it is found. Its files are ordinary ones to Windows, except that some are only downloaded
//! when they are read, which their attributes tell (`fs_model::is_online_only`). Nothing here
//! reads a file.
//!
//! What the Status column shows is asked of the shell, as Explorer does, by threads of its own:
//! for a folder, the cloud's program has to look at what is in it. They are only started once a
//! folder in a cloud is shown. As the answers take a moment, what the attributes say, or what
//! was found the last time, shows until then.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, PROPERTYKEY,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileBasicInfo, GetFileAttributesW,
    GetFileInformationByHandleEx, INVALID_FILE_ATTRIBUTES, OPEN_EXISTING, SetFileAttributesW,
};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Registry::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_OneDrive, SHCreateItemFromParsingName, SHGetKnownFolderPath,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_sys::core::{GUID, HRESULT, PCSTR, PCWSTR, s, w};

use crate::com::{get, get_text, method, shell_folder, wide_path};
use crate::fs_model::{
    CloudStatus, Entry, PINNED, UNPINNED, class_number, is_online_only, is_phone_folder,
    names_under,
};
use crate::quick::IID_ISHELLITEM2;
use crate::registry::{read_number, read_text, subkeys};

/// Posted to the window when statuses it asked for are ready to be collected.
pub const WM_CLOUD_STATUS: u32 = WM_APP + 17;

/// The folders that programs have added to Explorer's navigation pane for this user.
const FOLDERS_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Desktop\\NameSpace";

/// System.StorageProviderState
const STATE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xe77e90df_6271_4f5b_834f_2dd1f245dda4),
    pid: 3,
};

/// How many items can wait for their status. The oldest requests are forgotten beyond this.
/// They are asked for again if they are drawn.
const QUEUE_LIMIT: usize = 300;

/// How many threads look statuses up. Most of the time goes on waiting for the disk and the
/// cloud's program, so several are faster than one.
const THREADS: usize = 4;

/// How many statuses are remembered from folder to folder.
const KNOWN_LIMIT: usize = 5000;

/// The folder that a cloud keeps its files in.
#[derive(Clone, PartialEq)]
pub struct Cloud {
    /// As Explorer shows it, such as "OneDrive - Personal".
    pub name: String,
    pub path: PathBuf,
    /// The number of its class in the registry, which stays the same if its folder is moved.
    pub class: u128,
    /// In the system image list.
    pub icon: i32,
    /// Whether it is in the navigation pane. The user can take it out.
    pub pinned: bool,
    /// Whether Windows knows it as a cloud, whose files can be online only. Older programs
    /// just keep a copy of everything.
    pub on_demand: bool,
}

/// The clouds that are set up, in the order Explorer has them.
pub fn clouds() -> Vec<Cloud> {
    let mut found: Vec<(u32, Cloud)> = subkeys(HKEY_CURRENT_USER, FOLDERS_KEY)
        .into_iter()
        .filter_map(|class| {
            let key = format!("CLSID\\{class}");
            let path = folder_of(&key)?;
            // Left behind by a program that is gone, or not signed in to.
            if !path.is_dir() {
                return None;
            }
            let number = |name| read_number(HKEY_CLASSES_ROOT, &key, name);
            let (name, icon) = shell_folder(&format!("::{class}"))?;
            let cloud = Cloud {
                name,
                class: class_number(&class)?,
                icon,
                pinned: number(w!("System.IsPinnedToNameSpaceTree")) == Some(1),
                on_demand: is_on_demand(&path),
                path,
            };
            Some((number(w!("SortOrderIndex")).unwrap_or(u32::MAX), cloud))
        })
        .collect();
    found.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.name.cmp(&y.name)));
    found.into_iter().map(|(_, cloud)| cloud).collect()
}

/// Where the folder that a class in the registry stands for is on the disk. None if it is
/// something else, such as the Recycle Bin.
fn folder_of(key: &str) -> Option<PathBuf> {
    let key = format!("{key}\\Instance\\InitPropertyBag");
    let text = |name| read_text(HKEY_CLASSES_ROOT, &key, name);
    let path = text(w!("TargetFolderPath")).or_else(|| {
        // Windows' own entry for OneDrive.
        let known = text(w!("TargetKnownFolder"))?;
        known
            .eq_ignore_ascii_case("{a52bba46-e9e1-435f-b3d9-28daa648c0f6}")
            .then(|| {
                get_text(|text| unsafe {
                    SHGetKnownFolderPath(&FOLDERID_OneDrive, 0, null_mut(), text)
                })
            })
            .flatten()
    })?;
    // A network folder may be out of reach, which takes long to find out.
    let usable = !path.is_empty() && !path.starts_with("\\\\") && !is_phone_folder(&path);
    usable.then(|| PathBuf::from(path))
}

/// The cloud, of those whose files can be online only, that a path is in.
pub fn holding<'c>(clouds: &'c [Cloud], path: &Path) -> Option<&'c Cloud> {
    let mut on_demand = clouds.iter().filter(|cloud| cloud.on_demand);
    on_demand.find(|cloud| names_under(path, &cloud.path).is_some())
}

/// A function of Windows' cloud files library. It isn't linked, because the app would then load
/// it for everyone, and Windows versions without it couldn't start the app.
unsafe fn library_function<F: Copy>(name: PCSTR) -> Option<F> {
    unsafe {
        let library = LoadLibraryExW(w!("cldapi.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return None;
        }
        let function = GetProcAddress(library, name)?;
        Some(std::mem::transmute_copy(&function))
    }
}

fn is_on_demand(path: &Path) -> bool {
    type GetInfo = unsafe extern "system" fn(PCWSTR, i32, *mut c_void, u32, *mut u32) -> HRESULT;
    /// CF_SYNC_ROOT_INFO_BASIC, which fills in one number.
    const BASIC: i32 = 0;
    let mut id = 0i64;
    unsafe {
        let Some(get_info) = library_function::<GetInfo>(s!("CfGetSyncRootInfoByPath")) else {
            return false;
        };
        let (to, size) = ((&raw mut id).cast(), size_of::<i64>() as u32);
        get_info(wide_path(path).as_ptr(), BASIC, to, size, null_mut()) >= 0
    }
}

/// What to do with items in the cloud. The numbers are those of CF_PIN_STATE.
#[derive(Clone, Copy, PartialEq)]
pub enum Keep {
    /// Leave them as they are, but let Windows or the user free up their space.
    AsNeeded = 0,
    Always = 1,
    /// Remove the copies on this device. The cloud's program does it, once it has uploaded them.
    Online = 2,
}

/// Changes how an item, and everything in it if it is a folder, is kept. The cloud's program
/// notices, and does the downloading or freeing up. Can take a while for a big folder.
pub fn keep(path: &Path, how: Keep) -> bool {
    type SetPinState = unsafe extern "system" fn(HANDLE, i32, i32, *mut c_void) -> HRESULT;
    const RECURSE: i32 = 1;
    let path = wide_path(path);
    unsafe {
        let file = CreateFileW(
            path.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS, // to open folders too
            null_mut(),
        );
        if file != INVALID_HANDLE_VALUE {
            let set = library_function::<SetPinState>(s!("CfSetPinState"));
            let done = set.is_some_and(|set| set(file, how as i32, RECURSE, null_mut()) >= 0);
            CloseHandle(file);
            if done {
                return true;
            }
        }
        // One that the cloud's program hasn't taken in yet. It goes by the attributes then.
        let old = GetFileAttributesW(path.as_ptr());
        let new = old & !(PINNED | UNPINNED)
            | match how {
                Keep::AsNeeded => 0,
                Keep::Always => PINNED,
                Keep::Online => UNPINNED,
            };
        old != INVALID_FILE_ATTRIBUTES && SetFileAttributesW(path.as_ptr(), new) != 0
    }
}

/// An item's file attributes, or 0 if it is gone.
pub fn attributes(path: &Path) -> u32 {
    match unsafe { GetFileAttributesW(wide_path(path).as_ptr()) } {
        INVALID_FILE_ATTRIBUTES => 0,
        attributes => attributes,
    }
}

/// When a folder last changed, which adding, deleting or renaming an item in it does. None if it
/// is gone. The number only means something next to another one.
pub fn last_change(folder: &Path) -> Option<i64> {
    unsafe {
        let handle = CreateFileW(
            wide_path(folder).as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS, // to open folders
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut info: FILE_BASIC_INFO = std::mem::zeroed();
        let size = size_of::<FILE_BASIC_INFO>() as u32;
        let done =
            GetFileInformationByHandleEx(handle, FileBasicInfo, (&raw mut info).cast(), size);
        CloseHandle(handle);
        // Unlike the time it was last written to, a program can't easily set this one back.
        (done != 0).then_some(info.ChangeTime)
    }
}

// ---- Statuses ----

struct Request {
    path: PathBuf,
    /// What it is if the shell can't tell.
    likely: Option<CloudStatus>,
    /// `Statuses::round` when it was made.
    round: u32,
}

struct Answer {
    path: PathBuf,
    status: Option<CloudStatus>,
    /// That of the request.
    round: u32,
}

/// What the window and the threads share.
#[derive(Default)]
struct Work {
    /// The last one is looked up first, as it was drawn most recently.
    queue: Vec<Request>,
    done: Vec<Answer>,
}

#[derive(Default)]
struct Shared {
    work: Mutex<Work>,
    wake: Condvar,
}

impl Shared {
    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone, Copy)]
struct Known {
    status: Option<CloudStatus>,
    /// When it was asked for. It is out of date if that is before `Statuses::round`.
    round: u32,
}

/// The statuses of the items in the folders that were shown, by their paths.
pub struct Statuses {
    window: HWND,
    known: RefCell<HashMap<PathBuf, Known>>,
    round: Cell<u32>,
    /// None until the first status is asked for, when the threads are started.
    shared: RefCell<Option<Arc<Shared>>>,
}

impl Statuses {
    pub fn new(window: HWND) -> Statuses {
        Statuses {
            window,
            known: RefCell::default(),
            round: Cell::new(0),
            shared: RefCell::default(),
        }
    }

    /// An item's status as far as it is known. If that isn't up to date, asks for it, and
    /// `WM_CLOUD_STATUS` follows.
    pub fn get(&self, entry: &Entry, folder: &Path) -> Option<CloudStatus> {
        // A folder of many online files needs no asking.
        if is_online_only(entry.attributes) {
            return Some(CloudStatus::OnlineOnly);
        }
        let likely = CloudStatus::likely(entry.is_dir, entry.attributes);
        self.look(folder.join(&entry.name), likely)
    }

    /// The same for a folder in the navigation pane, of which nothing else is known.
    pub fn of_folder(&self, folder: PathBuf) -> Option<CloudStatus> {
        self.look(folder, None)
    }

    fn look(&self, path: PathBuf, likely: Option<CloudStatus>) -> Option<CloudStatus> {
        let round = self.round.get();
        let mut known = self.known.borrow_mut();
        let old = known.get(&path).copied();
        if let Some(old) = old
            && old.round == round
        {
            return old.status;
        }
        let status = old.map_or(likely, |old| old.status);
        known.insert(path.clone(), Known { status, round });
        let mut shared = self.shared.borrow_mut();
        let shared = shared.get_or_insert_with(|| {
            let shared = Arc::new(Shared::default());
            for _ in 0..THREADS {
                let (for_thread, window) = (shared.clone(), self.window as usize);
                std::thread::spawn(move || look_up(&for_thread, window));
            }
            shared
        });
        let mut work = shared.work();
        work.queue.push(Request {
            path,
            likely,
            round,
        });
        if work.queue.len() > QUEUE_LIMIT {
            let forgotten = work.queue.remove(0);
            if let Some(known) = known.get_mut(&forgotten.path) {
                known.round = round.wrapping_sub(1);
            }
        }
        drop(work);
        shared.wake.notify_one();
        status
    }

    /// Takes over the statuses that are ready. Returns whether any is new, and whether any
    /// will change by itself, as the item is being uploaded or downloaded.
    pub fn collect(&self) -> (bool, bool) {
        let done = match &*self.shared.borrow() {
            Some(shared) => std::mem::take(&mut shared.work().done),
            None => Vec::new(),
        };
        let mut known = self.known.borrow_mut();
        let (mut changed, mut syncing) = (false, false);
        for Answer {
            path,
            status,
            round,
        } in done
        {
            // Not if it has been asked for again since, as the threads can finish in any order.
            if let Some(known) = known.get_mut(&path)
                && known.round == round
            {
                changed |= known.status != status;
                syncing |= status == Some(CloudStatus::Syncing);
                known.status = status;
            }
        }
        (changed, syncing)
    }

    /// Has every status looked up again when it is next drawn. The old ones show until then.
    pub fn expire(&self) {
        self.round.set(self.round.get().wrapping_add(1));
    }

    /// Stops looking up statuses, for another folder. Those found are remembered, to show at
    /// once if the user comes back, but are then looked up again.
    pub fn leave(&self) {
        self.expire();
        let mut known = self.known.borrow_mut();
        if known.len() > KNOWN_LIMIT {
            *known = HashMap::new();
        }
        if let Some(shared) = &*self.shared.borrow() {
            shared.work().queue = Vec::new();
        }
    }
}

/// A thread's work: looks up the statuses that are asked for, for as long as the app runs.
fn look_up(shared: &Shared, window: usize) {
    unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    let mut work = shared.work();
    loop {
        let Some(request) = work.queue.pop() else {
            work = shared
                .wake
                .wait(work)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        drop(work);
        let state = state(&request.path).and_then(CloudStatus::from_state);
        let status = state
            .or(request.likely)
            // Those of a folder in the navigation pane weren't known.
            .or_else(|| CloudStatus::from_attributes(attributes(&request.path)));
        work = shared.work();
        work.done.push(Answer {
            path: request.path,
            status,
            round: request.round,
        });
        // One message covers every status found before it is handled.
        if work.done.len() == 1 {
            unsafe { PostMessageW(window as HWND, WM_CLOUD_STATUS, 0, 0) };
        }
    }
}

/// What the shell has as the state of an item in a cloud.
fn state(path: &Path) -> Option<u32> {
    let path = wide_path(path);
    let mut state = 0;
    unsafe {
        let item = get(|out| {
            SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &IID_ISHELLITEM2, out)
        })
        .ok()?;
        // IShellItem2::GetUInt32
        let get: unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut u32) -> HRESULT =
            method(item.0, 18);
        (get(item.0, &STATE, &mut state) >= 0).then_some(state)
    }
}

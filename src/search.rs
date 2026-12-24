//! Searching a folder, usually with everything in it, with the search that Explorer uses: what
//! is typed is read by Windows' own query parser, and the results are the items of a search
//! folder. Where Windows has an index it uses that, and elsewhere it goes through the files.
//!
//! Windows has no way to stop a search that is going through files, so each runs in a process of
//! its own: the app itself, started with `ARG`. It writes the paths it finds to its output, and
//! ends when its input is closed, which also happens if the app is. The parts of Windows that
//! search never take up memory in the app this way.
//!
//! They are called by vtable index (see `com.rs`).

use std::ffi::c_void;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, PoisonError};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, GetProcessId, INFINITE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW};
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR, PWSTR, w};

use crate::com::{Com, check, create, get, get_text, method, wide, wide_path};
use crate::fs_model::{self, Entry, HiddenItems};
use crate::options;
use crate::quick::{IID_ISHELLITEM2, SFGAO_FOLDER, SFGAO_STREAM};

/// The argument that makes the app search instead of opening a window. What to search for and
/// the folder come after it.
pub const ARG: &str = "--search";
/// The same, leaving out the folder's subfolders.
pub const ARG_FOLDER_ONLY: &str = "--search-folder-only";

/// The most results that are shown, as each takes some memory.
const LIMIT: usize = 50_000;

/// How a search ended.
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    Done,
    /// There were more than `LIMIT` results.
    CutShort,
    Failed(HRESULT),
}

/// What a search has come up with since it was last asked.
#[derive(Default)]
pub struct News {
    /// Each is named by its full path.
    pub found: Vec<Entry>,
    /// None while it is still going.
    pub end: Option<End>,
}

/// A search that has been started. Dropping it stops it.
pub struct Running {
    news: Arc<Mutex<News>>,
    /// Closed when dropped, which ends the process.
    _input: Option<File>,
}

impl Running {
    /// Starts searching a folder, or every drive if its path is empty.
    pub fn start(
        text: &str,
        folder: &Path,
        subfolders: bool,
        hidden_items: HiddenItems,
    ) -> Running {
        let news = Arc::new(Mutex::new(News::default()));
        let Some((process, input, output)) = start_process(text, folder, subfolders) else {
            lock(&news).end = Some(End::Failed(E_FAIL));
            return Running { news, _input: None };
        };
        let for_thread = news.clone();
        let folder = folder.to_path_buf();
        std::thread::spawn(move || {
            let mut count = 0;
            let mut end = None;
            for line in BufReader::new(output).lines() {
                // Nobody is waiting for it any more.
                if Arc::strong_count(&for_thread) == 1 {
                    break;
                }
                let Ok(line) = line else {
                    break;
                };
                // The index can have items that are gone, and ones that aren't to be shown.
                // Drives and the folder itself aren't in the folder.
                let Some(entry) = fs_model::read_found_line(&line, hidden_items) else {
                    continue;
                };
                if Path::new(&entry.name) == folder || fs_model::is_drive_root(&entry.name) {
                    continue;
                }
                if count == LIMIT {
                    end = Some(End::CutShort);
                    break;
                }
                count += 1;
                lock(&for_thread).found.push(entry);
            }
            let handle = process.as_raw_handle();
            let mut result = E_FAIL as u32;
            let id = unsafe {
                if end.is_some() {
                    TerminateProcess(handle, 0);
                }
                WaitForSingleObject(handle, INFINITE);
                GetExitCodeProcess(handle, &mut result);
                GetProcessId(handle)
            };
            // It does this itself, unless it was killed.
            let _ = std::fs::remove_file(scope_file(id));
            lock(&for_thread).end = end.or(Some(match result as i32 {
                0 => End::Done,
                error => End::Failed(error),
            }));
        });
        Running {
            news,
            _input: Some(input),
        }
    }

    pub fn take(&self) -> News {
        std::mem::take(&mut lock(&self.news))
    }
}

/// Starts the app to do a search. Returns its process, its input and its output.
///
/// `std::process::Command` would do the same, but makes the program 35 KB larger.
fn start_process(text: &str, folder: &Path, subfolders: bool) -> Option<(OwnedHandle, File, File)> {
    let exe = std::env::current_exe().ok()?;
    let arg = if subfolders { ARG } else { ARG_FOLDER_ONLY };
    let mut command = wide(&format!(
        "{} {arg} {} {}",
        fs_model::command_line_arg(&exe.to_string_lossy()),
        fs_model::command_line_arg(text),
        fs_model::command_line_arg(&folder.to_string_lossy()),
    ));
    let (its_input, input) = pipe()?;
    let (output, its_output) = pipe()?;
    unsafe {
        // Only its own ends are for the process: it ends when ours is the last to be closed.
        for handle in [&its_input, &its_output] {
            let inherit = HANDLE_FLAG_INHERIT;
            if SetHandleInformation(handle.as_raw_handle(), inherit, inherit) == 0 {
                return None;
            }
        }
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = size_of::<STARTUPINFOW>() as u32;
        startup.dwFlags = STARTF_USESTDHANDLES;
        startup.hStdInput = its_input.as_raw_handle();
        startup.hStdOutput = its_output.as_raw_handle();
        let mut started: PROCESS_INFORMATION = std::mem::zeroed();
        let done = CreateProcessW(
            wide_path(&exe).as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            TRUE,
            0,
            null(),
            null(),
            &startup,
            &mut started,
        );
        if done == 0 {
            return None;
        }
        CloseHandle(started.hThread);
        let process = OwnedHandle::from_raw_handle(started.hProcess);
        Some((process, input.into(), output.into()))
    }
}

/// A pipe, as the end to read from and the end to write to.
fn pipe() -> Option<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    unsafe {
        (CreatePipe(&mut read, &mut write, null(), 0) != 0).then(|| {
            let own = |handle| OwnedHandle::from_raw_handle(handle);
            (own(read), own(write))
        })
    }
}

fn lock(news: &Mutex<News>) -> std::sync::MutexGuard<'_, News> {
    news.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The work of the process that is started for a search. Its exit code is 0, or the error.
pub fn run(text: &str, folder: &Path, subfolders: bool) -> ! {
    fn end(result: i32) -> ! {
        let _ = std::fs::remove_file(scope_file(std::process::id()));
        std::process::exit(result)
    }
    // Wait for the input to be closed.
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        end(0);
    });
    unsafe {
        // Windows shows that a program is starting until it asks for a message.
        let mut message: MSG = std::mem::zeroed();
        PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
    }
    let mut output = std::io::stdout();
    let each = |line| writeln!(output, "{line}").is_ok();
    let result = if subfolders {
        find(text, folder, each)
    } else {
        // Only a saved search can leave out the subfolders. This one finds everything in the
        // folder, and is what is then searched.
        let file = scope_file(std::process::id());
        match std::fs::write(&file, fs_model::folder_only_search(folder)) {
            Ok(()) => find(text, &file, each),
            Err(_) => Err(E_FAIL),
        }
    };
    end(result.err().unwrap_or(0))
}

/// Where the process with this id keeps the saved search it needs to leave out subfolders.
fn scope_file(process: u32) -> PathBuf {
    std::env::temp_dir().join(format!("rs-file-explorer-{process}.search-ms"))
}

// ---- Windows' search ----

const CLSID_SEARCH_FOLDER_ITEM_FACTORY: GUID =
    GUID::from_u128(0x14010e02_bbbd_41f0_88e3_eda371216584);
const IID_ISEARCHFOLDERITEMFACTORY: GUID = GUID::from_u128(0xa0ffbc28_5482_4366_be27_3e81e78e06c2);
const CLSID_QUERY_PARSER_MANAGER: GUID = GUID::from_u128(0x5088b39a_29b4_4d9d_8245_4ee289222f66);
const IID_IQUERYPARSERMANAGER: GUID = GUID::from_u128(0xa879e3c4_af77_44fb_8f37_ebd1487cf920);
const IID_IQUERYPARSER: GUID = GUID::from_u128(0x2ebdee67_3505_43f8_9946_ea44abc8e5b0);
const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const IID_ISHELLITEMARRAY: GUID = GUID::from_u128(0xb63ea76d_1f85_456f_a19c_48159efa858b);
const IID_IENUMSHELLITEMS: GUID = GUID::from_u128(0x70629033_e363_4a28_a567_0db78006e6d7);
/// System.Size and System.DateModified.
const SIZE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac),
    pid: 12,
};
const DATE_MODIFIED: PROPERTYKEY = PROPERTYKEY { pid: 14, ..SIZE };
/// "This PC", whose path is empty in the app.
const THIS_PC: PCWSTR = w!("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");

/// What was typed, as an ICondition: "report", "*.txt", "kind:picture date:last week".
fn condition(text: &str) -> Result<Com, HRESULT> {
    type CreateParser = unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        u16,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    type SetUp = unsafe extern "system" fn(*mut c_void, BOOL, BOOL, *mut c_void) -> HRESULT;
    type Parse =
        unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT;
    type GetQuery =
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> HRESULT;
    type Resolve = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        *const SYSTEMTIME,
        *mut *mut c_void,
    ) -> HRESULT;
    let text = wide(text);
    unsafe {
        let manager = create(&CLSID_QUERY_PARSER_MANAGER, &IID_IQUERYPARSERMANAGER)?;
        let language = GetUserDefaultUILanguage();
        // IQueryParserManager::CreateLoadedParser and InitializeOptions
        let new: CreateParser = method(manager.0, 3);
        let parser = get(|out| {
            new(
                manager.0,
                w!("SystemIndex"),
                language,
                &IID_IQUERYPARSER,
                out,
            )
        })?;
        let set_up: SetUp = method(manager.0, 4);
        // Not natural language, but with a wildcard after each word.
        check(set_up(manager.0, FALSE, TRUE, parser.0))?;
        // IQueryParser::Parse
        let parse: Parse = method(parser.0, 3);
        let solution = get(|out| parse(parser.0, text.as_ptr(), null_mut(), out))?;
        // IQuerySolution::GetQuery, and Resolve to turn "yesterday" into a date
        let query: GetQuery = method(solution.0, 7);
        let parsed = get(|out| query(solution.0, out, null_mut()))?;
        let mut now = std::mem::zeroed();
        GetLocalTime(&mut now);
        let resolve: Resolve = method(solution.0, 6);
        get(|out| resolve(solution.0, parsed.0, 0, &now, out))
    }
}

/// Finds the items in a folder and its subfolders, or in a saved search, and gives a line for
/// each (see `fs_model::read_found_line`) to `each` until it returns false. An indexed folder takes a moment. Windows goes through
/// others file by file, which can take minutes, and can't be told to stop.
fn find(text: &str, folder: &Path, mut each: impl FnMut(String) -> bool) -> Result<(), HRESULT> {
    type Set = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
    type GetItem = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    type Bind = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    let archives = options::ARCHIVES.is_on();
    let path = wide_path(folder);
    let path = if path.len() > 1 {
        path.as_ptr()
    } else {
        THIS_PC
    };
    unsafe {
        let condition = condition(text)?;
        let folder =
            get(|out| SHCreateItemFromParsingName(path, null_mut(), &IID_ISHELLITEM, out))?;
        let scope =
            get(|out| SHCreateShellItemArrayFromShellItem(folder.0, &IID_ISHELLITEMARRAY, out))?;
        let factory = create(
            &CLSID_SEARCH_FOLDER_ITEM_FACTORY,
            &IID_ISEARCHFOLDERITEMFACTORY,
        )?;
        let set_scope: Set = method(factory.0, 11);
        check(set_scope(factory.0, scope.0))?;
        let set_condition: Set = method(factory.0, 12);
        check(set_condition(factory.0, condition.0))?;
        let item: GetItem = method(factory.0, 13);
        let results = get(|out| item(factory.0, &IID_ISHELLITEM, out))?;
        // IShellItem::BindToHandler
        let bind: Bind = method(results.0, 3);
        let items = get(|out| {
            bind(
                results.0,
                null_mut(),
                &BHID_EnumItems,
                &IID_IENUMSHELLITEMS,
                out,
            )
        })?;
        let next: Next = method(items.0, 3);
        loop {
            let mut found = null_mut();
            let result = next(items.0, 1, &mut found, null_mut());
            check(result)?;
            if result != S_OK || found.is_null() {
                return Ok(());
            }
            let found = Com(found);
            let line = match name(&found, SIGDN_FILESYSPATH) {
                Some(path) if !archives || Path::new(&path).exists() => Some(path),
                _ if archives => archived(&found),
                _ => None,
            };
            if line.is_some_and(|line| !each(line)) {
                return Ok(());
            }
        }
    }
}

/// One of an item's names. It has no path if it isn't a file, but a mail, say.
fn name(item: &Com, kind: SIGDN) -> Option<String> {
    type GetName = unsafe extern "system" fn(*mut c_void, SIGDN, *mut PWSTR) -> HRESULT;
    // IShellItem::GetDisplayName
    get_text(|text| unsafe { method::<GetName>(item.0, 5)(item.0, kind, text) })
}

/// The line for an item that is inside a ZIP file or the like. None if it is something else.
fn archived(item: &Com) -> Option<String> {
    type GetAttributes = unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> HRESULT;
    type GetNumber =
        unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut u64) -> HRESULT;
    let path = name(item, SIGDN_DESKTOPABSOLUTEPARSING)?;
    fs_model::archive_of(Path::new(&path))?;
    let item = item.query(&IID_ISHELLITEM2).ok()?;
    let (mut attributes, mut size) = (0, 0);
    unsafe {
        // IShellItem::GetAttributes and IShellItem2::GetUInt64. What an item doesn't have
        // stays 0.
        let get_attributes: GetAttributes = method(item.0, 6);
        get_attributes(item.0, SFGAO_FOLDER | SFGAO_STREAM, &mut attributes);
        let get_number: GetNumber = method(item.0, 18);
        get_number(item.0, &SIZE, &mut size);
    }
    // An archive in the archive is both.
    let is_dir = attributes & (SFGAO_FOLDER | SFGAO_STREAM) == SFGAO_FOLDER;
    Some(fs_model::archived_line(
        &path,
        is_dir,
        size,
        modified(&item),
    ))
}

/// When an item in an archive, as an IShellItem2, was changed, or 0 if that isn't known.
fn modified(item: &Com) -> u64 {
    /// A PROPVARIANT.
    #[repr(C)]
    #[derive(Default)]
    struct Value {
        kind: u16,
        reserved: [u16; 3],
        value: u64,
        rest: u64,
    }
    const VT_DATE: u16 = 7;
    const VT_FILETIME: u16 = 64;
    type GetProperty =
        unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut Value) -> HRESULT;
    let mut value = Value::default();
    unsafe {
        // IShellItem2::GetProperty, as GetFileTime takes no VT_DATE.
        let get: GetProperty = method(item.0, 12);
        if get(item.0, &DATE_MODIFIED, &mut value) < 0 {
            return 0;
        }
    }
    match value.kind {
        VT_FILETIME => value.value,
        VT_DATE => to_utc(fs_model::filetime_from_days(f64::from_bits(value.value))),
        _ => 0,
    }
}

/// Turns a FILETIME that is in local time, as ZIP files have it, into a usual one.
fn to_utc(local: u64) -> u64 {
    let time = FILETIME {
        dwLowDateTime: local as u32,
        dwHighDateTime: (local >> 32) as u32,
    };
    unsafe {
        let (mut from, mut to) = (std::mem::zeroed(), std::mem::zeroed());
        let mut time_utc = FILETIME::default();
        let done = FileTimeToSystemTime(&time, &mut from) != 0
            && TzSpecificLocalTimeToSystemTime(null(), &from, &mut to) != 0
            && SystemTimeToFileTime(&to, &mut time_utc) != 0;
        if !done {
            return 0;
        }
        u64::from(time_utc.dwHighDateTime) << 32 | u64::from(time_utc.dwLowDateTime)
    }
}

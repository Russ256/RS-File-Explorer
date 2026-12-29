//! Network: the computers and devices that Explorer shows under it, the folders that a computer
//! shares, and whether Windows is set up to see any of them.
//!
//! The shell finds computers and devices with parts that take megabytes and stay loaded, and
//! goes on looking for half a minute, so that is done by a process of its own, as a search is: the
//! app started with `ARG`. It first writes how Windows is set up (`Sharing::line`) and then a line
//! for each that it finds (`Neighbour::line`), and ends when its input is closed.
//!
//! Turning network discovery on takes an administrator, so the app is started once more for it,
//! with `ARG_TURN_ON`, for which Windows asks permission.
//!
//! COM objects are called by vtable index (see `com.rs`).

use std::ffi::c_void;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, PoisonError};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::NetworkManagement::WNet::*;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::Common::{ITEMIDLIST, SHELLDETAILS, STRRET};
use windows_sys::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_HIDE, WM_APP};
use windows_sys::core::{BSTR, GUID, HRESULT, PCWSTR, PWSTR, w};

use crate::com::{
    Com, check, create, from_wide, from_wide_ptr, get, get_text, method, shell_folder, wide,
    wide_path,
};
use crate::fs_model::{self, Neighbour, Sharing};
use crate::quick::IID_ISHELLITEM2;
use crate::registry::read_number;
use crate::search;

/// The argument that makes the app look for computers instead of opening a window.
pub const ARG: &str = "--network";
/// The one that makes it turn on network discovery and file sharing. One of `Reach` comes after it.
pub const ARG_TURN_ON: &str = "--turn-on-sharing";

/// Posted to the window when there is something to `Looking::take`.
pub const WM_NETWORK_READ: u32 = WM_APP + 24;
/// Posted to the window when network discovery was turned on, or, if `wparam` isn't 0, wasn't.
pub const WM_SHARING_CHANGED: u32 = WM_APP + 25;

/// Explorer's "Network".
pub const SHELL_FOLDER: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
/// Where the user's choice to leave it out of the navigation pane is.
const SHELL_FOLDER_KEY: &str = "Software\\Classes\\CLSID\\{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";

/// Whether the user has taken Network out of Explorer's navigation pane, which is done with this
/// value in the registry.
pub fn is_unpinned() -> bool {
    let name = w!("System.IsPinnedToNameSpaceTree");
    read_number(HKEY_CURRENT_USER, SHELL_FOLDER_KEY, name) == Some(0)
}

/// Explorer's icon for Network, in the system image list.
pub fn icon() -> Option<i32> {
    shell_folder(SHELL_FOLDER).map(|(_, icon)| icon)
}

// ---- Looking for computers and devices ----

/// What was found since it was last asked for.
#[derive(Default)]
pub struct News {
    pub sharing: Option<Sharing>,
    pub found: Vec<Neighbour>,
    /// Whether that is all.
    pub done: bool,
    /// Whether the process also got to its end, so that what it didn't find isn't there.
    pub complete: bool,
}

/// A process that is looking. Dropping it stops it.
pub struct Looking {
    news: Arc<Mutex<News>>,
    /// Closed when dropped, which ends the process.
    _input: Option<File>,
}

impl Looking {
    /// Starts looking. `WM_NETWORK_READ` is posted each time that there is news.
    pub fn start(window: HWND) -> Looking {
        let news = Arc::new(Mutex::new(News::default()));
        let window = window as usize;
        let tell = move || unsafe {
            PostMessageW(window as HWND, WM_NETWORK_READ, 0, 0);
        };
        let Some((process, input, output)) = search::start_process(&[ARG]) else {
            lock(&news).done = true;
            tell();
            return Looking { news, _input: None };
        };
        let for_thread = news.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                // Nobody is waiting for it any more.
                if Arc::strong_count(&for_thread) == 1 {
                    return;
                }
                let mut news = lock(&for_thread);
                if let Some(sharing) = Sharing::from_line(&line) {
                    news.sharing = Some(sharing);
                } else {
                    news.found.extend(Neighbour::from_line(&line));
                }
                drop(news);
                tell();
            }
            let mut result = 1;
            unsafe {
                WaitForSingleObject(process.as_raw_handle(), INFINITE);
                GetExitCodeProcess(process.as_raw_handle(), &mut result);
            }
            let mut news = lock(&for_thread);
            news.done = true;
            news.complete = result == 0;
            drop(news);
            tell();
        });
        Looking {
            news,
            _input: Some(input),
        }
    }

    pub fn take(&self) -> News {
        std::mem::take(&mut lock(&self.news))
    }
}

fn lock(news: &Mutex<News>) -> std::sync::MutexGuard<'_, News> {
    news.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The work of the process that looks.
pub fn run() -> ! {
    // Wait for the input to be closed.
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(0);
    });
    unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    let mut output = std::io::stdout();
    let mut say = |line: String| writeln!(output, "{line}").is_ok();
    say(sharing().line());
    let _ = look(&mut say);
    std::process::exit(0)
}

const IID_ISHELLFOLDER2: GUID = GUID::from_u128(0x93f2f68c_1d1b_11d3_a30e_00c04f79abd1);
const IID_IEXTRACTICONW: GUID = GUID::from_u128(0x000214fa_0000_0000_c000_000000000046);

/// Goes through what is in the shell's Network, which has the computers and devices as it finds
/// them, until `say` returns false.
fn look(say: &mut dyn FnMut(String) -> bool) -> Result<(), HRESULT> {
    type EnumObjects =
        unsafe extern "system" fn(*mut c_void, HWND, u32, *mut *mut c_void) -> HRESULT;
    type Next =
        unsafe extern "system" fn(*mut c_void, u32, *mut *mut ITEMIDLIST, *mut u32) -> HRESULT;
    unsafe {
        let mut network = null_mut();
        let name = wide(SHELL_FOLDER);
        let parsed = SHParseDisplayName(name.as_ptr(), null_mut(), &mut network, 0, null_mut());
        check(parsed)?;
        let folder =
            get(|out| SHBindToObject(null_mut(), network, null_mut(), &IID_ISHELLFOLDER2, out));
        // `network` isn't freed, as the process ends after this.
        let folder = folder?;
        // IShellFolder::EnumObjects
        let items: EnumObjects = method(folder.0, 4);
        let kinds = (SHCONTF_FOLDERS | SHCONTF_NONFOLDERS) as u32;
        let items = get(|out| items(folder.0, null_mut(), kinds, out))?;
        // IEnumIDList::Next
        let next: Next = method(items.0, 3);
        loop {
            let mut item = null_mut();
            if next(items.0, 1, &mut item, null_mut()) != S_OK || item.is_null() {
                return Ok(());
            }
            let line = describe(&folder, network, item);
            ILFree(item);
            if line.is_some_and(|line| !say(line)) {
                return Ok(());
            }
        }
    }
}

/// The line for something in Network.
unsafe fn describe(
    folder: &Com,
    network: *const ITEMIDLIST,
    item: *const ITEMIDLIST,
) -> Option<String> {
    type GetName =
        unsafe extern "system" fn(*mut c_void, *const ITEMIDLIST, u32, *mut STRRET) -> HRESULT;
    type GetDetails = unsafe extern "system" fn(
        *mut c_void,
        *const ITEMIDLIST,
        u32,
        *mut SHELLDETAILS,
    ) -> HRESULT;
    let text = |result: HRESULT, text: &mut STRRET| {
        (result >= 0).then(|| get_text(|out| unsafe { StrRetToStrW(text, item, out) }))?
    };
    // IShellFolder::GetDisplayNameOf
    let name = |kind: SHGDNF| unsafe {
        let get_name: GetName = method(folder.0, 11);
        let mut found = STRRET::default();
        text(get_name(folder.0, item, kind, &mut found), &mut found)
    };
    // IShellFolder2::GetDetailsOf
    let detail = |column: u32| unsafe {
        let get_details: GetDetails = method(folder.0, 18);
        let mut found = SHELLDETAILS::default();
        let result = get_details(folder.0, item, column, &mut found);
        let mut found = found.str;
        text(result, &mut found).unwrap_or_default()
    };
    let mut neighbour = Neighbour {
        path: name(SHGDN_FORPARSING)?,
        category: detail(1),
        workgroup: detail(2),
        location: detail(3),
        icon: unsafe { icon_place(folder, item) }.unwrap_or_default(),
        ..Neighbour::default()
    };
    if !neighbour.is_computer() {
        unsafe {
            let whole = ILCombine(network, item);
            let bytes = std::slice::from_raw_parts(whole.cast(), ILGetSize(whole) as usize);
            neighbour.id_list = fs_model::hex(bytes);
            neighbour.page = page_of(whole).unwrap_or_default();
            ILFree(whole);
        }
    }
    Some(neighbour.line(&name(SHGDN_NORMAL)?))
}

/// The address of a device's own web page.
unsafe fn page_of(device: *const ITEMIDLIST) -> Option<String> {
    type GetString =
        unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut PWSTR) -> HRESULT;
    unsafe {
        let mut key = PROPERTYKEY::default();
        let name = w!("System.Devices.PresentationUrl");
        check(PSGetPropertyKeyFromName(name, &mut key)).ok()?;
        let item = get(|out| SHCreateItemFromIDList(device, &IID_ISHELLITEM2, out)).ok()?;
        // IShellItem2::GetString
        let text: GetString = method(item.0, 17);
        get_text(|out| text(item.0, &key, out))
    }
}

/// The file that has an item's icon, and the icon's number there.
unsafe fn icon_place(folder: &Com, item: *const ITEMIDLIST) -> Option<(String, i32)> {
    type GetObject = unsafe extern "system" fn(
        *mut c_void,
        HWND,
        u32,
        *const *const ITEMIDLIST,
        *const GUID,
        *mut u32,
        *mut *mut c_void,
    ) -> HRESULT;
    type GetPlace =
        unsafe extern "system" fn(*mut c_void, u32, *mut u16, u32, *mut i32, *mut u32) -> HRESULT;
    unsafe {
        // IShellFolder::GetUIObjectOf
        let object: GetObject = method(folder.0, 10);
        let icon = get(|out| {
            object(
                folder.0,
                null_mut(),
                1,
                &item,
                &IID_IEXTRACTICONW,
                null_mut(),
                out,
            )
        });
        let icon = icon.ok()?;
        // IExtractIconW::GetIconLocation
        let place: GetPlace = method(icon.0, 3);
        let mut file = [0u16; MAX_PATH as usize];
        let (mut index, mut flags) = (0, 0);
        let size = file.len() as u32;
        let result = place(
            icon.0,
            GIL_FORSHELL,
            file.as_mut_ptr(),
            size,
            &mut index,
            &mut flags,
        );
        (result == S_OK && flags & GIL_NOTFILENAME == 0).then(|| (from_wide(&file), index))
    }
}

// ---- What a computer shares ----

/// A folder or printer that a computer shares.
pub struct Share {
    pub name: String,
    pub comment: String,
    pub is_printer: bool,
}

/// What a computer shares, or Windows' error. One that is out of reach can take half a minute to
/// say so. As in Explorer, shares that are meant to be hidden, whose names end in "$", aren't there.
pub fn shares(server: &str) -> Result<Vec<Share>, u32> {
    let mut found = Vec::new();
    let mut name = wide(&format!("\\\\{server}"));
    let place = NETRESOURCEW {
        dwScope: RESOURCE_GLOBALNET,
        dwUsage: RESOURCEUSAGE_CONTAINER,
        lpRemoteName: name.as_mut_ptr(),
        ..Default::default()
    };
    unsafe {
        let mut list = null_mut();
        let opened = WNetOpenEnumW(RESOURCE_GLOBALNET, RESOURCETYPE_ANY, 0, &place, &mut list);
        if opened != NO_ERROR {
            return Err(opened);
        }
        // As Windows advises, and aligned for what it writes there.
        let mut buffer = [0u64; 2048];
        let result = loop {
            let mut count = u32::MAX; // as many as fit
            let mut size = size_of_val(&buffer) as u32;
            let result = WNetEnumResourceW(list, &mut count, buffer.as_mut_ptr().cast(), &mut size);
            if result != NO_ERROR {
                break result;
            }
            let items = buffer.as_ptr().cast::<NETRESOURCEW>();
            for item in std::slice::from_raw_parts(items, count as usize) {
                let text = |text: *const u16| match text.is_null() {
                    true => String::new(),
                    false => from_wide_ptr(text),
                };
                let path = text(item.lpRemoteName);
                let name = path.rsplit('\\').next().unwrap_or_default();
                if !name.is_empty() && !name.ends_with('$') {
                    found.push(Share {
                        name: name.to_owned(),
                        comment: text(item.lpComment),
                        is_printer: item.dwType == RESOURCETYPE_PRINT,
                    });
                }
            }
        };
        WNetCloseEnum(list);
        match result {
            ERROR_NO_MORE_ITEMS => Ok(found),
            error => Err(error),
        }
    }
}

/// Has Windows ask for a name and password for a computer, or one of the folders that it shares, and
/// sign in with them until one is right or the user gives up. Returns Windows' error.
pub fn sign_in(owner: HWND, names: &[String]) -> Result<(), u32> {
    let (path, kind) = match names {
        [] => return Err(ERROR_BAD_NETPATH),
        // What a computer has for connections that aren't to a folder.
        [server] => (format!("\\\\{server}\\IPC$"), RESOURCETYPE_ANY),
        [server, share, ..] => (format!("\\\\{server}\\{share}"), RESOURCETYPE_DISK),
    };
    let mut path = wide(&path);
    let place = NETRESOURCEW {
        dwType: kind,
        lpRemoteName: path.as_mut_ptr(),
        ..Default::default()
    };
    // The user's own name and password have just been refused.
    let how = CONNECT_INTERACTIVE | CONNECT_PROMPT | CONNECT_TEMPORARY;
    match unsafe { WNetAddConnection3W(owner, &place, null(), null(), how) } {
        NO_ERROR => Ok(()),
        error => Err(error),
    }
}

/// Has Windows connect a network drive again, given by its root, if it isn't. If that can't be done,
/// Windows says so as in Explorer, and this fails with `ERROR_CANCELLED` once the user has seen it.
pub fn reconnect(owner: HWND, root: &str) -> Result<(), u32> {
    let root = wide(root);
    let result =
        unsafe { SHPathPrepareForWriteW(owner, null_mut(), root.as_ptr(), SHPPFW_NOWRITECHECK) };
    match result {
        0.. => Ok(()),
        // A Windows error in an HRESULT is its lower half.
        error => Err(error as u32 & 0xFFFF),
    }
}

/// Windows' dialog that gives a shared folder a drive letter. `folder` is what it starts with.
pub fn map_drive(owner: HWND, folder: Option<&str>) {
    let mut folder = folder.map(wide);
    let mut place = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpRemoteName: (folder.as_mut()).map_or(null_mut(), |folder| folder.as_mut_ptr()),
        ..Default::default()
    };
    let mut dialog = CONNECTDLGSTRUCTW {
        cbStructure: size_of::<CONNECTDLGSTRUCTW>() as u32,
        hwndOwner: owner,
        lpConnRes: &mut place,
        dwFlags: CONNDLG_USE_MRU,
        dwDevNum: 0,
    };
    // `SHStartNetConnectionDialogW` has the same dialog, but leaves another program in front after it.
    unsafe { WNetConnectionDialog1W(&mut dialog) };
}

/// And the one that takes such a letter away again.
pub fn disconnect_drive(owner: HWND) {
    unsafe { WNetDisconnectDialog(owner, RESOURCETYPE_DISK) };
}

// ---- Network discovery and file sharing ----

const CLSID_FIREWALL_POLICY: GUID = GUID::from_u128(0xe2b3c97f_6ae1_41ac_817a_f6f92166d7dd);
const IID_INETFWPOLICY2: GUID = GUID::from_u128(0x98325047_c671_4174_8d81_defcd3f03186);
const CLSID_NETWORK_LIST_MANAGER: GUID = GUID::from_u128(0xdcb00c01_570f_4a9b_8d69_199fdba5723b);
const IID_INETWORKLISTMANAGER: GUID = GUID::from_u128(0xdcb00000_570f_4a9b_8d69_199fdba5723b);

/// Windows has these on while the firewall lets them through. The names are in every language.
const DISCOVERY_RULES: PCWSTR = w!("@FirewallAPI.dll,-32752");
const SHARING_RULES: PCWSTR = w!("@FirewallAPI.dll,-28502");

/// NLM_NETWORK_CATEGORY, and the firewall's profiles for those kinds of network.
const CATEGORY_PUBLIC: i32 = 0;
const CATEGORY_PRIVATE: i32 = 1;
const PROFILE_PRIVATE: i32 = 2;
const PROFILE_PUBLIC: i32 = 4;

/// Text as these interfaces take it.
struct Text(BSTR);

impl Text {
    fn new(text: PCWSTR) -> Text {
        Text(unsafe { SysAllocString(text) })
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) };
    }
}

/// How Windows is set up now. What can't be found out is taken to be in order, as the bar
/// couldn't do anything about it.
fn sharing() -> Sharing {
    type IsOn = unsafe extern "system" fn(*mut c_void, BSTR, *mut VARIANT_BOOL) -> HRESULT;
    type IsConnected = unsafe extern "system" fn(*mut c_void, *mut VARIANT_BOOL) -> HRESULT;
    let firewall = create(&CLSID_FIREWALL_POLICY, &IID_INETFWPOLICY2).ok();
    let is_on = |rules: PCWSTR| {
        firewall.as_ref().is_none_or(|firewall| unsafe {
            // INetFwPolicy2::get_IsRuleGroupCurrentlyEnabled
            let ask: IsOn = method(firewall.0, 27);
            let mut on = VARIANT_FALSE;
            ask(firewall.0, Text::new(rules).0, &mut on) < 0 || on != VARIANT_FALSE
        })
    };
    let manager = create(&CLSID_NETWORK_LIST_MANAGER, &IID_INETWORKLISTMANAGER).ok();
    let connected = manager.as_ref().is_none_or(|manager| unsafe {
        // INetworkListManager::get_IsConnected
        let ask: IsConnected = method(manager.0, 12);
        let mut on = VARIANT_FALSE;
        ask(manager.0, &mut on) < 0 || on != VARIANT_FALSE
    });
    Sharing {
        connected,
        discovery: is_on(DISCOVERY_RULES),
        files: is_on(SHARING_RULES),
        public: !public_networks(manager.as_ref()).is_empty(),
    }
}

/// The public networks that this computer is connected to.
fn public_networks(manager: Option<&Com>) -> Vec<Com> {
    type GetNetworks = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT;
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    type GetCategory = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;
    const CONNECTED: i32 = 1;
    let mut found = Vec::new();
    let Some(manager) = manager else {
        return found;
    };
    unsafe {
        // INetworkListManager::GetNetworks
        let networks: GetNetworks = method(manager.0, 7);
        let Ok(networks) = get(|out| networks(manager.0, CONNECTED, out)) else {
            return found;
        };
        // IEnumNetworks::Next
        let next: Next = method(networks.0, 8);
        loop {
            let (mut network, mut count) = (null_mut(), 0);
            if next(networks.0, 1, &mut network, &mut count) != S_OK || network.is_null() {
                return found;
            }
            let network = Com(network);
            // INetwork::GetCategory
            let category: GetCategory = method(network.0, 18);
            let mut kind = CATEGORY_PRIVATE;
            if category(network.0, &mut kind) >= 0 && kind == CATEGORY_PUBLIC {
                found.push(network);
            }
        }
    }
}

/// For which networks to turn network discovery and file sharing on.
#[derive(Clone, Copy, PartialEq)]
pub enum Reach {
    /// The kind of network that this computer is on.
    Current,
    /// Private ones, after making the one that this computer is on private.
    Private,
    /// Every public network.
    Public,
}

impl Reach {
    const ALL: [(Reach, &str); 3] = [
        (Reach::Current, "current"),
        (Reach::Private, "private"),
        (Reach::Public, "public"),
    ];
}

/// Turns on network discovery and file sharing, for which Windows asks permission first.
/// `WM_SHARING_CHANGED` is posted once that is done, unless the user says no.
pub fn turn_on(window: HWND, reach: Reach) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = wide_path(&exe);
    let name = Reach::ALL.iter().find(|(each, _)| *each == reach);
    let args = wide(&format!(
        "{ARG_TURN_ON} {}",
        name.map_or("", |(_, name)| name)
    ));
    let process = unsafe {
        let mut run: SHELLEXECUTEINFOW = std::mem::zeroed();
        run.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        run.fMask = SEE_MASK_NOCLOSEPROCESS;
        run.hwnd = window;
        run.lpVerb = w!("runas");
        run.lpFile = exe.as_ptr();
        run.lpParameters = args.as_ptr();
        run.nShow = SW_HIDE;
        if ShellExecuteExW(&mut run) == 0 || run.hProcess.is_null() {
            // Windows has said why, unless it was the user who said no.
            return;
        }
        OwnedHandle::from_raw_handle(run.hProcess)
    };
    let window = window as usize;
    std::thread::spawn(move || unsafe {
        let mut result = E_FAIL as u32;
        WaitForSingleObject(process.as_raw_handle(), INFINITE);
        GetExitCodeProcess(process.as_raw_handle(), &mut result);
        PostMessageW(window as HWND, WM_SHARING_CHANGED, result as usize, 0);
    });
}

/// The work of the process that is started for that. Its exit code is 0, or the error.
pub fn run_turn_on(reach: &str) -> ! {
    unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    let reach = Reach::ALL.into_iter().find(|(_, name)| *name == reach);
    let result = reach.map_or(Err(E_INVALIDARG), |(reach, _)| change(reach));
    std::process::exit(result.err().unwrap_or(0))
}

fn change(reach: Reach) -> Result<(), HRESULT> {
    type SetCategory = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;
    type GetProfiles = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;
    type Enable = unsafe extern "system" fn(*mut c_void, i32, BSTR, VARIANT_BOOL) -> HRESULT;
    unsafe {
        if reach == Reach::Private {
            let manager = create(&CLSID_NETWORK_LIST_MANAGER, &IID_INETWORKLISTMANAGER)?;
            for network in public_networks(Some(&manager)) {
                // INetwork::SetCategory
                let set: SetCategory = method(network.0, 19);
                check(set(network.0, CATEGORY_PRIVATE))?;
            }
        }
        let firewall = create(&CLSID_FIREWALL_POLICY, &IID_INETFWPOLICY2)?;
        let mut profiles = match reach {
            Reach::Private => PROFILE_PRIVATE,
            Reach::Public => PROFILE_PUBLIC,
            Reach::Current => 0,
        };
        if reach == Reach::Current {
            // INetFwPolicy2::get_CurrentProfileTypes
            let current: GetProfiles = method(firewall.0, 7);
            check(current(firewall.0, &mut profiles))?;
        }
        // INetFwPolicy2::EnableRuleGroup
        let enable: Enable = method(firewall.0, 20);
        for rules in [DISCOVERY_RULES, SHARING_RULES] {
            check(enable(
                firewall.0,
                profiles,
                Text::new(rules).0,
                VARIANT_TRUE,
            ))?;
        }
    }
    Ok(())
}

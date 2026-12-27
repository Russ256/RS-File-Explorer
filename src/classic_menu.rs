//! "Show more options": Windows' whole right-click menu, in its older style, with what every
//! program on the computer has added to it (shell extensions), as in Explorer.
//!
//! The menu loads the extensions of all those programs, which stay loaded, take up megabytes, and
//! can crash or hang. So it is shown by a process of its own: the app itself, started with `ARG`.
//! It is told what the menu is for on its input. On its output it writes when the menu opens and,
//! as soon as that closes, what was picked. What the app has too, such as Rename, is left to the
//! app, and the process runs the rest, for as long as that takes.
//!
//! Making the menu can take over a second. So the app starts the process as soon as its own menu
//! opens (`prepare`), and ends it if Show more options isn't picked there.
//!
//! Compress to is on the app's own menu, but loads as much. Such a process does that as well
//! (`Errand`), without a menu.

use std::cell::RefCell;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::GetClipboardOwner;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Ole::{DROPEFFECT_COPY, OleFlushClipboard, OleInitialize};
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessId, INFINITE,
    TerminateProcess,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR, w};

use crate::com::{Com, create, from_wide, get, method, wide_path};
use crate::dnd;
use crate::extensions::IID_IEXPLORERCOMMAND;
use crate::fs_model::{self, ShellCommand, ShellCommands};
use crate::new_menu;
use crate::registry;
use crate::search;

/// The argument that makes the app show this menu instead of opening a window.
pub const ARG: &str = "--more-options";

const IID_ICONTEXTMENU: GUID = GUID::from_u128(0x000214e4_0000_0000_c000_000000000046);
const IID_ICONTEXTMENU2: GUID = GUID::from_u128(0x000214f4_0000_0000_c000_000000000046);
/// It has the methods of the other two too.
const IID_ICONTEXTMENU3: GUID = GUID::from_u128(0xbcfce0a0_ec17_11d0_8d10_00a0c90f2719);
const IID_ISHELLFOLDER: GUID = GUID::from_u128(0x000214e6_0000_0000_c000_000000000046);

/// The commands that the menu can use.
const FIRST: u32 = 1;
const LAST: u32 = 0x7FFF;
/// The app's own command, which Windows only has in Explorer: Open in new window.
const NEW_WINDOW: u32 = LAST + 1;
const NEW_WINDOW_TEXT: PCWSTR = w!("@windows.storage.dll,-8517");

/// How long to wait for the commands of app packages. Windows gets them ready on threads of its
/// own, which start with the first menu in a process, and until then leaves them off the menus.
/// It takes them up to a second, and nothing says when they are done.
const LONGEST_WAIT: Duration = Duration::from_millis(1000);

/// What the process writes. The second is followed by the verb of what the app is to do, or
/// nothing, and the third by the path of something that was made and is to be named.
const OPENED: &str = "opened";
const PICKED: &str = "picked ";
const MADE: &str = "made ";

/// What the menu is for, and how it is to be.
pub struct Request {
    /// The items or, if `background` is set, the folder whose empty space was clicked.
    pub paths: Vec<PathBuf>,
    pub background: bool,
    /// Whether to have the commands that are only there with Shift held.
    pub extended: bool,
    /// Whether app packages have commands for them, which can turn out to be hidden.
    pub packaged: bool,
    /// What the app does itself.
    pub app_can: ShellCommands,
}

/// Compress to, which this process does without showing a menu.
#[derive(Clone, Copy, PartialEq)]
pub enum Errand {
    CompressToZip,
    CompressTo7z,
    CompressToTar,
    /// Windows' window for making an archive, with more choices.
    CompressMore,
}

/// Each with what the process is told to do it.
const ERRANDS: [(Errand, &str); 4] = [
    (Errand::CompressToZip, "zip"),
    (Errand::CompressTo7z, "7z"),
    (Errand::CompressToTar, "tar"),
    (Errand::CompressMore, "more"),
];

/// Windows' own names for its commands, and their classes. Older versions only have ZIP.
const COMMAND_STORE: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\CommandStore\\shell";
const CLSID_COMPRESS_7Z: GUID = GUID::from_u128(0x21def7e5_832f_44d1_9109_e1161753b062);
const CLSID_COMPRESS_TAR: GUID = GUID::from_u128(0x3da1a190_b430_49f5_86bf_765d29f7b9f0);
const CLSID_COMPRESS_MORE: GUID = GUID::from_u128(0x812ee37b_5065_4c14_b0d1_a2266454b0c1);
/// Makes a ZIP file of what is dropped on it, as Send to does.
const CLSID_ZIP_TARGET: GUID = GUID::from_u128(0x888dca60_fc0a_11cf_8f0f_00c04fd7d062);

/// An archive that is made this soon is named next. Later, the user may be doing something else.
const SOON: Duration = Duration::from_secs(3);

/// Whether this Windows can make archives other than ZIP files.
pub fn has_other_archives() -> bool {
    let key = format!("{COMMAND_STORE}\\Windows.CompressTo.7Z");
    registry::read_text(HKEY_LOCAL_MACHINE, &key, w!("ExplorerCommandHandler")).is_some()
}

/// Has a process do something with some items, without waiting for it. `made` is as for `track`,
/// for the archive.
pub fn send_on(owner: HWND, made: u32, errand: Errand, paths: &[PathBuf]) {
    let Some((process, mut input, output)) = search::start_process(&[ARG]) else {
        return;
    };
    let Some((_, word)) = ERRANDS.iter().find(|(known, _)| *known == errand) else {
        return;
    };
    // It can show a window.
    unsafe { AllowSetForegroundWindow(GetProcessId(process.as_raw_handle())) };
    let _ = input.write_all(format!("{word}\n{}", lines_of(paths)).as_bytes());
    let window = owner as usize;
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            if let Some(path) = line.strip_prefix(MADE) {
                post_made(window, made, path);
            }
        }
    });
}

fn lines_of(paths: &[PathBuf]) -> String {
    let mut text = String::new();
    for path in paths {
        text.push_str(&path.to_string_lossy());
        text.push('\n');
    }
    text
}

/// Tells a window the path of something that was made.
fn post_made(window: usize, message: u32, path: &str) {
    let path = Box::into_raw(Box::new(PathBuf::from(path)));
    unsafe {
        if PostMessageW(window as HWND, message, 0, path as isize) == 0 {
            drop(Box::from_raw(path));
        }
    }
}

/// What the thread that reads the output posts, as the wParam of the window's message. Higher
/// ones are for the commands of `ShellCommand::ALL`.
const ENDED: usize = 0;
const HAS_OPENED: usize = 1;
const FIRST_COMMAND: usize = 2;

/// A process that is getting a menu ready. It ends if this is dropped instead of shown.
pub struct Prepared {
    process: OwnedHandle,
    input: File,
    output: File,
}

/// Starts getting a menu ready, which can take over a second, for `track` to show. `owner` is the
/// app's window.
pub fn prepare(owner: HWND, request: &Request) -> Option<Prepared> {
    let (process, mut input, output) = search::start_process(&[ARG])?;
    let flags = [
        request.background,
        request.extended,
        request.packaged,
        request.app_can.open,
        request.app_can.change,
        request.app_can.paste,
    ];
    let flags = flags.map(|flag| if flag { "1" } else { "0" }).join(" ");
    let count = request.paths.len();
    let paths = lines_of(&request.paths);
    let text = format!("{} {count} {flags}\n{paths}", owner as usize);
    // It can have ended already, which the thread that reads its output will see.
    let _ = input.write_all(text.as_bytes());
    Some(Prepared {
        process,
        input,
        output,
    })
}

/// Shows the menu, at a place on the screen, and waits until something is picked or it closes.
/// Returns what the app is to do.
///
/// `message` is posted to `owner` for this, and `made` with a pointer from `Box::into_raw` to the
/// `PathBuf` of a new item, which can be after this has returned.
pub fn track(
    owner: HWND,
    message: u32,
    made: u32,
    prepared: Prepared,
    place: POINT,
) -> Option<ShellCommand> {
    let Prepared {
        process,
        mut input,
        output,
    } = prepared;
    let id = unsafe { GetProcessId(process.as_raw_handle()) };
    unsafe {
        // Its menu only works if its window can be the one in front.
        AllowSetForegroundWindow(id);
        SetCursor(LoadCursorW(null_mut(), IDC_APPSTARTING));
    }
    let _ = input.write_all(format!("{} {}\n", place.x, place.y).as_bytes());
    drop(input);

    let window = owner as usize;
    std::thread::spawn(move || {
        let post = |message, what: usize, more: isize| unsafe {
            PostMessageW(window as HWND, message, what, more) != 0
        };
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            if line == OPENED {
                post(message, HAS_OPENED, id as isize);
            } else if let Some(number) = line.strip_prefix(PICKED) {
                let number = number.parse().unwrap_or(ENDED);
                post(message, number, id as isize);
            } else if let Some(path) = line.strip_prefix(MADE) {
                post_made(window, made, path);
            }
        }
        post(message, ENDED, id as isize);
    });

    let mut has_opened = false;
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        unsafe {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                // The app is closing: leave that to the main loop.
                PostQuitMessage(msg.wParam as i32);
                return None;
            }
        }
        if msg.hwnd == owner && msg.message == message {
            // One from an earlier menu can still come.
            if msg.lParam != id as isize {
                continue;
            }
            match msg.wParam {
                HAS_OPENED => has_opened = true,
                what => {
                    let command = what.checked_sub(FIRST_COMMAND);
                    return command.and_then(|index| ShellCommand::ALL.get(index).copied());
                }
            }
            continue;
        }
        // As with any menu, a click elsewhere only closes it, and the keys aren't for the app.
        let is_input = matches!(
            msg.message,
            WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYFIRST..=WM_KEYLAST | WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK
        );
        if is_input {
            let gives_up = match msg.message {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => true,
                WM_KEYDOWN => msg.wParam == VK_ESCAPE as usize,
                _ => false,
            };
            if gives_up && !has_opened {
                // An extension may never let it open.
                unsafe { TerminateProcess(process.as_raw_handle(), 0) };
                return None;
            }
            continue;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ---- The process that shows the menu ----

/// Whether what was picked has been started, and returned.
static HAS_RETURNED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The menu that is open, as an IContextMenu3 or, if it isn't one, an IContextMenu2.
    static MENU: RefCell<(Option<Com>, Option<Com>)> = const { RefCell::new((None, None)) };
}

/// Writes a line for the app, which may have been closed.
fn tell(what: &str, more: &str) {
    let mut output = std::io::stdout();
    let _ = writeln!(output, "{what}{more}");
    let _ = output.flush();
}

/// The work of the process that is started for a menu.
pub fn run() -> ! {
    show();
    unsafe {
        // Whatever was copied has to outlive the process.
        OleFlushClipboard();
        // Not an ordinary exit, in which extensions would still run, and could hang.
        TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

/// Waits on a thread of its own until the app says where the menu is to open, as this one has to
/// handle messages meanwhile. If the app closes the input instead, the menu isn't wanted, and the
/// process ends, whatever it is doing.
fn wait_for_place() -> &'static OnceLock<(i32, i32)> {
    static PLACE: OnceLock<(i32, i32)> = OnceLock::new();
    let waiting = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        let place = (line.trim_end().split_once(' '))
            .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
        unsafe {
            let Some(place) = place else {
                TerminateProcess(GetCurrentProcess(), 0);
                return;
            };
            let _ = PLACE.set(place);
            PostThreadMessageW(waiting, WM_NULL, 0, 0);
        }
    });
    &PLACE
}

fn show() -> Option<()> {
    let mut lines = std::io::stdin().lines().map_while(Result::ok);
    let first = lines.next()?;
    if let Some(&(errand, _)) = ERRANDS.iter().find(|(_, word)| *word == first) {
        return run_errand(errand, &lines.map(PathBuf::from).collect::<Vec<_>>());
    }
    let mut numbers = first.split(' ').map(|n| n.parse::<isize>());
    let mut number = || numbers.next()?.ok();
    let app = number()? as HWND;
    let count = number()? as usize;
    let mut flag = || Some(number()? != 0);
    let (background, extended, packaged) = (flag()?, flag()?, flag()?);
    let app_can = ShellCommands {
        open: flag()?,
        change: flag()?,
        paste: flag()?,
    };
    let paths: Vec<PathBuf> = lines.by_ref().take(count).map(PathBuf::from).collect();
    // The thread that waits for the place reads the rest.
    drop(lines);
    let place = wait_for_place();

    unsafe {
        let references = set_up();
        // Not the app's until the menu is ready: the app can't be used while a window that it owns
        // doesn't answer.
        let window = owner_window(app)?;
        let mut flags = CMF_NORMAL;
        if !background {
            flags |= CMF_ITEMMENU;
        }
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        if app_can.change {
            flags |= CMF_CANRENAME;
        }
        let (mut shell_menu, mut menu) = make_menu(window, &paths, background, flags)?;
        let start = Instant::now();
        while packaged && start.elapsed() < LONGEST_WAIT && !has_packaged(&shell_menu, menu) {
            wait_handling_messages(50);
            // One that has been made doesn't get them any more.
            let Some(next) = make_menu(window, &paths, background, flags) else {
                break;
            };
            DestroyMenu(menu);
            (shell_menu, menu) = next;
        }
        if app_can.open && paths[0].is_dir() {
            add_new_window(&shell_menu, menu);
        }
        if background {
            // For New on it, whose items are named in the app.
            new_menu::set_site(&shell_menu, |path, edit| {
                if edit {
                    tell(MADE, &path.to_string_lossy());
                }
            });
        }
        MENU.set((
            shell_menu.query(&IID_ICONTEXTMENU3).ok(),
            shell_menu.query(&IID_ICONTEXTMENU2).ok(),
        ));

        let place = loop {
            if let Some(&(x, y)) = place.get() {
                break POINT { x, y };
            }
            wait_handling_messages(250);
        };
        SetWindowLongPtrW(window, GWLP_HWNDPARENT, app as isize);
        SetForegroundWindow(window);
        tell(OPENED, "");
        let how = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, how, place.x, place.y, 0, window, null()) as u32;
        // Before what was picked can open a window.
        SetForegroundWindow(app);
        let command = picked.checked_sub(FIRST);
        let for_app = if picked == NEW_WINDOW {
            Some(ShellCommand::NewWindow)
        } else {
            command
                .and_then(|command| ShellCommand::from_verb(&verb(&shell_menu, command), app_can))
        };
        let for_app = for_app
            .and_then(|command| ShellCommand::ALL.iter().position(|&known| known == command));
        let what = for_app.map_or(ENDED, |index| FIRST_COMMAND + index);
        tell(PICKED, &what.to_string());
        let command = command.filter(|_| for_app.is_none())?;

        let folder = if background {
            paths.first().cloned()
        } else {
            paths.first()?.parent().map(PathBuf::from)
        };
        let folder = folder.filter(|folder| !folder.as_os_str().is_empty());
        let folder = folder.map(|folder| wide_path(&folder));
        let mut info: CMINVOKECOMMANDINFOEX = std::mem::zeroed();
        info.cbSize = size_of::<CMINVOKECOMMANDINFOEX>() as u32;
        info.fMask = SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE;
        info.hwnd = window;
        // A command's number, in place of its name.
        info.lpVerb = command as usize as *const u8;
        info.lpVerbW = command as usize as *const u16;
        info.lpDirectoryW = folder.as_ref().map_or(null(), |folder| folder.as_ptr());
        info.nShow = SW_SHOWNORMAL;
        info.ptInvoke = place;
        end_when_done(references, references.read_volatile(), app);
        invoke(&shell_menu, &info);
        handle_messages()
    }
}

/// Prepares for extensions. They hold on to what this returns the count of while they are working,
/// for the process not to end.
unsafe fn set_up() -> *mut i32 {
    unsafe {
        OleInitialize(null());
        let references = Box::into_raw(Box::new(0));
        let mut alive = null_mut();
        if SHCreateThreadRef(references, &mut alive) >= 0 {
            SHSetInstanceExplorer(alive);
            SHSetThreadRef(alive);
        }
        references
    }
}

fn run_errand(errand: Errand, paths: &[PathBuf]) -> Option<()> {
    let archives = |extension: &str| -> Vec<PathBuf> {
        let folder = paths.first().and_then(|path| path.parent());
        let entries = folder.and_then(|folder| std::fs::read_dir(folder).ok());
        let paths = entries.into_iter().flatten().flatten().map(|e| e.path());
        let is_one = |path: &PathBuf| {
            let found = path.extension();
            found.is_some_and(|found| found.eq_ignore_ascii_case(extension))
        };
        paths.filter(is_one).collect()
    };
    unsafe {
        let references = set_up();
        let (class, extension) = match errand {
            Errand::CompressToZip => (CLSID_ZIP_TARGET, "zip"),
            Errand::CompressTo7z => (CLSID_COMPRESS_7Z, "7z"),
            Errand::CompressToTar => (CLSID_COMPRESS_TAR, "tar"),
            Errand::CompressMore => (CLSID_COMPRESS_MORE, ""),
        };
        let old = archives(extension);
        end_when_done(references, references.read_volatile(), null_mut());
        if errand == Errand::CompressToZip {
            drop_on(&class, &dnd::data_object_for(paths)?)?;
        } else {
            let items = dnd::shell_items(paths)?;
            let command = create(&class, &IID_IEXPLORERCOMMAND).ok()?;
            // IExplorerCommand::Invoke
            let invoke: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut c_void,
            ) -> HRESULT = method(command.0, 8);
            invoke(command.0, items.0, null_mut());
        }
        let start = Instant::now();
        let mut last = None;
        while !extension.is_empty() && start.elapsed() < SOON {
            wait_handling_messages(100);
            let made = archives(extension).into_iter().find(|p| !old.contains(p));
            // It can only be renamed once it is done: it stays as large, and nothing has it open.
            let size = made.as_ref().and_then(|path| {
                let file = OpenOptions::new().write(true).share_mode(0).open(path);
                file.ok()?.metadata().ok().map(|meta| meta.len())
            });
            if let Some(made) = made
                && size.is_some_and(|size| size > 0)
                && size == last
            {
                tell(MADE, &made.to_string_lossy());
                break;
            }
            last = size;
        }
        handle_messages()
    }
}

/// Drops some items on an object of a class.
unsafe fn drop_on(class: &GUID, items: &Com) -> Option<()> {
    type Drag =
        unsafe extern "system" fn(*mut c_void, *mut c_void, u32, POINT, *mut u32) -> HRESULT;
    const BUTTON: u32 = 1; // MK_LBUTTON
    let target = create(class, &dnd::IID_IDROPTARGET).ok()?;
    let nowhere = POINT { x: 0, y: 0 };
    unsafe {
        // IDropTarget::DragEnter and Drop
        for index in [3, 6] {
            let mut effect = DROPEFFECT_COPY;
            let call: Drag = method(target.0, index);
            if call(target.0, items.0, BUTTON, nowhere, &mut effect) < 0 {
                return None;
            }
        }
    }
    Some(())
}

unsafe fn invoke(menu: &Com, info: &CMINVOKECOMMANDINFOEX) {
    // IContextMenu::InvokeCommand
    let invoke: unsafe extern "system" fn(*mut c_void, *const CMINVOKECOMMANDINFOEX) -> HRESULT =
        unsafe { method(menu.0, 4) };
    unsafe { invoke(menu.0, info) };
}

/// Makes the menu, as Windows has it and as one that can be shown.
unsafe fn make_menu(
    window: HWND,
    paths: &[PathBuf],
    background: bool,
    flags: u32,
) -> Option<(Com, HMENU)> {
    unsafe {
        let shell_menu = if background {
            background_menu(paths.first()?)?
        } else {
            items_menu(window, paths)?
        };
        let menu = CreatePopupMenu();
        // IContextMenu::QueryContextMenu
        let fill: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT =
            method(shell_menu.0, 3);
        if fill(shell_menu.0, menu, 0, FIRST, LAST, flags) < 0 {
            DestroyMenu(menu);
            return None;
        }
        Some((shell_menu, menu))
    }
}

/// The verbs on a menu, with their places. Not those on its submenus.
unsafe fn verbs(shell_menu: &Com, menu: HMENU) -> impl Iterator<Item = (u32, String)> {
    let count = unsafe { GetMenuItemCount(menu) }.max(0);
    (0..count).filter_map(move |place| unsafe {
        let id = GetMenuItemID(menu, place);
        let command = (FIRST..=LAST).contains(&id).then(|| id - FIRST)?;
        Some((place as u32, verb(shell_menu, command)))
    })
}

/// Whether the commands of app packages are on a menu. Their verbs are their classes.
unsafe fn has_packaged(shell_menu: &Com, menu: HMENU) -> bool {
    unsafe { verbs(shell_menu, menu) }.any(|(_, verb)| verb.starts_with('{'))
}

/// Puts Open in new window after Open, as in Explorer. Windows leaves it out elsewhere.
unsafe fn add_new_window(shell_menu: &Com, menu: HMENU) {
    unsafe {
        let mut open = None;
        for (place, verb) in verbs(shell_menu, menu) {
            match verb.as_str() {
                "open" => open = Some(place),
                "opennewwindow" => return,
                _ => {}
            }
        }
        let mut text = [0u16; 256];
        let length = text.len() as u32;
        let found = SHLoadIndirectString(NEW_WINDOW_TEXT, text.as_mut_ptr(), length, null());
        if let Some(open) = open
            && found >= 0
        {
            let flags = MF_BYPOSITION | MF_STRING;
            InsertMenuW(menu, open + 1, flags, NEW_WINDOW as usize, text.as_ptr());
        }
    }
}

/// The menu of some items.
fn items_menu(window: HWND, paths: &[PathBuf]) -> Option<Com> {
    let parent = paths.first()?.parent();
    if paths.iter().any(|path| path.parent() != parent) {
        let items = dnd::shell_items(paths)?;
        return dnd::bind(&items, &BHID_SFUIObject, &IID_ICONTEXTMENU);
    }
    // The menu of items in one folder can be told its window. Without one, Scan with Microsoft
    // Defender isn't on it.
    let mut pidls = Vec::new();
    for path in paths {
        let mut pidl: *mut ITEMIDLIST = null_mut();
        let name = wide_path(path);
        unsafe { SHParseDisplayName(name.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) };
        if pidl.is_null() {
            break;
        }
        pidls.push(pidl);
    }
    let menu = (pidls.len() == paths.len()).then(|| unsafe {
        let folder = get(|out| SHBindToParent(pidls[0], &IID_ISHELLFOLDER, out, null_mut()));
        let folder = folder.ok()?;
        let children: Vec<_> = pidls.iter().map(|&pidl| ILFindLastID(pidl)).collect();
        // IShellFolder::GetUIObjectOf
        let get_object: unsafe extern "system" fn(
            *mut c_void,
            HWND,
            u32,
            *const *mut ITEMIDLIST,
            *const GUID,
            *mut u32,
            *mut *mut c_void,
        ) -> HRESULT = method(folder.0, 10);
        let count = children.len() as u32;
        let children = children.as_ptr();
        get(|out| {
            let kind = &IID_ICONTEXTMENU;
            get_object(folder.0, window, count, children, kind, null_mut(), out)
        })
        .ok()
    });
    for pidl in pidls {
        unsafe { ILFree(pidl) };
    }
    menu.flatten()
}

/// The menu of the empty space in a folder.
fn background_menu(folder: &Path) -> Option<Com> {
    unsafe {
        let pidl = ILCreateFromPathW(wide_path(folder).as_ptr());
        if pidl.is_null() {
            return None;
        }
        let folder =
            get(|out| SHBindToObject(null_mut(), pidl, null_mut(), &IID_ISHELLFOLDER, out));
        ILFree(pidl);
        let folder = folder.ok()?;
        // IShellFolder::CreateViewObject
        let create: unsafe extern "system" fn(
            *mut c_void,
            HWND,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(folder.0, 8);
        get(|out| create(folder.0, null_mut(), &IID_ICONTEXTMENU, out)).ok()
    }
}

/// Windows' own name for a command, or "" if it has none.
unsafe fn verb(menu: &Com, command: u32) -> String {
    let mut name = [0u16; 256];
    // IContextMenu::GetCommandString
    let get: unsafe extern "system" fn(
        *mut c_void,
        usize,
        u32,
        *mut u32,
        *mut u16,
        u32,
    ) -> HRESULT = unsafe { method(menu.0, 5) };
    let length = name.len() as u32 - 1;
    let result = unsafe {
        get(
            menu.0,
            command as usize,
            GCS_VERBW,
            null_mut(),
            name.as_mut_ptr(),
            length,
        )
    };
    if result < 0 {
        String::new()
    } else {
        from_wide(&name)
    }
}

/// Ends the process once what was picked is done (`fs_model::menu_process_is_done`), from a thread
/// of its own, as an extension may never return. What it copied can be such that only it can give
/// it, as with files in a ZIP file, so the process also stays until something else is copied.
///
/// `references` counts what holds on to the process, and `before` is how many did already. `app`
/// is the app's window, if it is known. While an extension is at work, the process isn't ended
/// before the app is.
unsafe fn end_when_done(references: *const i32, before: i32, app: HWND) {
    let (references, app) = (references as usize, app as usize);
    std::thread::spawn(move || {
        let mut last_used = Instant::now();
        let mut last_held = last_used;
        while !fs_model::menu_process_is_done(last_used.elapsed(), last_held.elapsed()) {
            std::thread::sleep(Duration::from_millis(250));
            unsafe {
                let mut has_window = false;
                EnumWindows(Some(find_own), &raw mut has_window as LPARAM);
                let mut copied_by = 0;
                let clipboard = GetClipboardOwner();
                if !clipboard.is_null() {
                    GetWindowThreadProcessId(clipboard, &mut copied_by);
                }
                let app = app as HWND;
                let is_at_work =
                    !HAS_RETURNED.load(Ordering::Relaxed) && (app.is_null() || IsWindow(app) != 0);
                if has_window || copied_by == GetCurrentProcessId() || is_at_work {
                    last_used = Instant::now();
                }
                if (references as *const i32).read_volatile() > before {
                    last_held = Instant::now();
                }
            }
        }
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    });
}

/// Handles messages once an extension has returned, until `end_when_done` ends the process.
unsafe fn handle_messages() -> ! {
    HAS_RETURNED.store(true, Ordering::Relaxed);
    loop {
        unsafe { wait_handling_messages(INFINITE) };
    }
}

/// Waits for messages, for at most so many milliseconds, and handles those there are.
unsafe fn wait_handling_messages(longest: u32) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        MsgWaitForMultipleObjects(0, null(), FALSE, longest, QS_ALLINPUT);
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn find_own(window: HWND, found: LPARAM) -> BOOL {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        if process != GetCurrentProcessId() || IsWindowVisible(window) == 0 {
            return TRUE;
        }
        *(found as *mut bool) = true;
        FALSE
    }
}

/// Makes the window that gets the menu's messages. It is never shown, but is the size of the
/// app's and is to belong to that, so that the windows of extensions open in front of it.
unsafe fn owner_window(app: HWND) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(window_proc);
        class.hInstance = instance;
        class.lpszClassName = w!("RsFileExplorerMoreOptions");
        RegisterClassW(&class);
        let mut place: RECT = std::mem::zeroed();
        GetWindowRect(app, &mut place);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!(""),
            WS_POPUP,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        (!window.is_null()).then_some(window)
    }
}

/// Passes on what the menu sends its window: extensions fill their submenus and draw their items.
unsafe extern "system" fn window_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        // Not borrowed during the call, which can lead back here.
        let (third, second) = MENU.with_borrow(|(third, second)| {
            let pointer = |menu: &Option<Com>| menu.as_ref().map(|menu| menu.0);
            (pointer(third), pointer(second))
        });
        if let Some(menu) = third {
            // IContextMenu3::HandleMenuMsg2
            let handle: unsafe extern "system" fn(
                *mut c_void,
                u32,
                WPARAM,
                LPARAM,
                *mut LRESULT,
            ) -> HRESULT = unsafe { method(menu, 7) };
            let mut result = 0;
            if unsafe { handle(menu, msg, wparam, lparam, &mut result) } == S_OK {
                return result;
            }
        } else if let Some(menu) = second {
            // IContextMenu2::HandleMenuMsg
            let handle: unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM) -> HRESULT =
                unsafe { method(menu, 6) };
            if unsafe { handle(menu, msg, wparam, lparam) } == S_OK {
                return if msg == WM_INITMENUPOPUP { 0 } else { 1 };
            }
        }
    }
    unsafe { DefWindowProcW(window, msg, wparam, lparam) }
}

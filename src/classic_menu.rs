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
//! The app's own menu for a drive has a few of Windows' commands too, such as Format. Which ones
//! there are is only known from this menu, so the process writes them first, and can run one of
//! them in place of showing the menu.
//!
//! The first menu of a device in Network takes a process many seconds, and the next ones no time. So
//! while there are devices to click, the app keeps a process that has made one (`make_ready`), and
//! uses it again after each menu from which nothing was picked.
//!
//! Compress to is on the app's own menu, but loads as much. Such a process does that as well
//! (`Errand`), without a menu.

use std::cell::Cell;
use std::cell::RefCell;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{PtInRect, ScreenToClient};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::DataExchange::{GetClipboardOwner, IsClipboardFormatAvailable};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT_COPY, OleFlushClipboard, OleInitialize,
};
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessId, INFINITE,
    TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR, w};

use crate::com::{Com, create, from_wide, from_wide_ptr, get, id_list_of, method, wide, wide_path};
use crate::dnd;
use crate::extensions::IID_IEXPLORERCOMMAND;
use crate::fs_model::{self, ClassicItem, ShellCommand, ShellCommands};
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
const LAST: u32 = 0x3FFF;
/// Those of the menu of a drive's own empty space, which is added in the navigation pane.
const FOLDER_FIRST: u32 = LAST + 1;
const FOLDER_LAST: u32 = 0x7FFF;
/// The app's own command, which Windows only has in Explorer: Open in new window.
const NEW_WINDOW: u32 = FOLDER_LAST + 1;
/// Two more of the app's own, for empty space.
const PASTE: u32 = NEW_WINDOW + 1;
const PASTE_SHORTCUT: u32 = NEW_WINDOW + 2;
const NEW_WINDOW_TEXT: PCWSTR = w!("@windows.storage.dll,-8517");

/// How long to wait for the commands of app packages. Windows gets them ready on threads of its
/// own, which start with the first menu in a process, and until then leaves them off the menus.
/// It takes them up to a second, and nothing says when they are done.
const LONGEST_WAIT: Duration = Duration::from_millis(1000);

/// What the process writes. The second is followed by the verb of what the app is to do, or
/// nothing, and the third by the path of something that was made and is to be named.
const OPENED: &str = "opened";
const PICKED: &str = "picked ";
/// The menu closed with nothing picked, and the process waits for the next request.
const CLOSED: &str = "closed";
const MADE: &str = "made ";
/// One of a drive's commands for the app's own menu: Windows' name for it, a tab and its text.
const COMMAND: &str = "command ";
/// Those have all been written, if there are any.
const LISTED: &str = "listed";
/// What the app writes in place of where the menu is to open, to have one of them run.
const RUN: &str = "run ";
/// What the app writes first, and then how many paths and those, to have the process get ready for
/// their menus.
const GET_READY: &str = "ready";
/// The lines that come before the paths in what the app writes for a menu.
const LINES_BEFORE_PATHS: usize = 4;

/// One of Windows' commands for a drive that the app's own menu has too.
#[derive(Clone)]
pub struct DriveCommand {
    /// Windows' name for it.
    pub verb: String,
    pub text: String,
}

/// What the menu is for, and how it is to be.
pub struct Request {
    /// The items or, if `background` is set, the folder whose empty space was clicked.
    pub paths: Vec<PathBuf>,
    pub background: bool,
    /// Whether to have the commands that are only there with Shift held.
    pub extended: bool,
    /// The classes of the commands that app packages have for them, which can turn out to be hidden.
    pub packaged: Vec<String>,
    /// Whether it is a folder or drive in the navigation pane, and those classes for its empty space.
    /// As in Explorer, its menu there also has what is on that of the empty space.
    pub in_pane: Option<Vec<String>>,
    /// The text to have in place of Open: Expand or Collapse, in the navigation pane.
    pub instead_of_open: Option<&'static str>,
    /// Whether it is pinned to Quick access. For a computer in Network, Windows' own menu says that
    /// it can be pinned even if it is, although the command then unpins it.
    pub unpins: bool,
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
const HAS_CLOSED: usize = 2;
/// Windows does what was picked.
const IS_RUNNING: usize = 3;
const FIRST_COMMAND: usize = 4;

/// A process that is getting a menu ready. It ends if this is dropped instead of shown.
pub struct Prepared {
    process: OwnedHandle,
    input: File,
    listing: Listing,
}

/// The thread that reads which commands there are for a drive, or what it found and the rest of
/// the output.
enum Listing {
    Reading(JoinHandle<(BufReader<File>, Vec<DriveCommand>)>),
    Read(BufReader<File>, Vec<DriveCommand>),
}

impl Listing {
    fn wait(self) -> (BufReader<File>, Vec<DriveCommand>) {
        match self {
            Listing::Reading(thread) => match thread.join() {
                Ok(found) => found,
                Err(_) => std::process::abort(),
            },
            Listing::Read(output, commands) => (output, commands),
        }
    }
}

impl Prepared {
    /// The commands for a drive, waiting for them for at most so long. None if they aren't there
    /// yet.
    pub fn drive_commands(mut self, longest: Duration) -> (Prepared, Option<Vec<DriveCommand>>) {
        let start = Instant::now();
        while let Listing::Reading(thread) = &self.listing
            && !thread.is_finished()
        {
            if start.elapsed() >= longest {
                return (self, None);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let (output, commands) = self.listing.wait();
        self.listing = Listing::Read(output, commands.clone());
        (self, Some(commands))
    }

    /// Runs one of the menu's commands, in place of showing it. If `verb` is empty, that is the one
    /// that a double-click does.
    pub fn run(mut self, verb: &str) {
        // It can show a window.
        unsafe { AllowSetForegroundWindow(GetProcessId(self.process.as_raw_handle())) };
        let _ = self.input.write_all(format!("{RUN}{verb}\n").as_bytes());
    }
}

/// A process that waits to be told what a menu is for. It ends if this is dropped.
pub struct Ready {
    process: OwnedHandle,
    input: File,
    output: BufReader<File>,
}

/// Starts a process that makes the menus of some items, for them to take less time when they are
/// wanted.
pub fn make_ready(paths: &[PathBuf]) -> Option<Ready> {
    let (process, mut input, output) = search::start_process(&[ARG])?;
    let text = format!("{GET_READY}\n{}\n{}", paths.len(), lines_of(paths));
    input.write_all(text.as_bytes()).ok()?;
    Some(Ready {
        process,
        input,
        output: BufReader::new(output),
    })
}

impl Ready {
    /// Whether it hasn't crashed.
    pub fn is_running(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
}

/// Reads up to the end of the list of commands.
fn read_commands(mut output: BufReader<File>) -> (BufReader<File>, Vec<DriveCommand>) {
    let mut commands = Vec::new();
    loop {
        let mut line = String::new();
        if !matches!(output.read_line(&mut line), Ok(1..)) {
            break;
        }
        let line = line.trim_end();
        if line == LISTED {
            break;
        }
        if let Some((verb, text)) = line
            .strip_prefix(COMMAND)
            .and_then(|command| command.split_once('\t'))
        {
            commands.push(DriveCommand {
                verb: verb.to_owned(),
                text: text.to_owned(),
            });
        }
    }
    (output, commands)
}

/// Starts getting a menu ready, which can take over a second, for `track` to show. `owner` is the
/// app's window, and `ready` the process to use, if there is one.
pub fn prepare(owner: HWND, request: &Request, ready: Option<Ready>) -> Option<Prepared> {
    let (process, mut input, output) = match ready.filter(Ready::is_running) {
        Some(ready) => (ready.process, ready.input, ready.output),
        None => {
            let (process, input, output) = search::start_process(&[ARG])?;
            (process, input, BufReader::new(output))
        }
    };
    let flags = [
        request.background,
        request.extended,
        request.in_pane.is_some(),
        request.unpins,
        request.app_can.open,
        request.app_can.change,
        request.app_can.rename,
        request.app_can.copy,
        request.app_can.paste,
        request.app_can.paste_shortcut,
        request.app_can.link,
        request.app_can.share,
    ];
    let flags = flags.map(|flag| if flag { "1" } else { "0" }).join(" ");
    let count = request.paths.len();
    let paths = lines_of(&request.paths);
    let instead_of_open = request.instead_of_open.unwrap_or_default();
    let classes = request.packaged.join(" ");
    let folder_classes = (request.in_pane.as_ref()).map_or(String::new(), |found| found.join(" "));
    let text = format!(
        "{} {count} {flags}\n{instead_of_open}\n{classes}\n{folder_classes}\n{paths}",
        owner as usize
    );
    // It can have ended already, which the thread that reads its output will see.
    let _ = input.write_all(text.as_bytes());
    Some(Prepared {
        process,
        input,
        listing: Listing::Reading(std::thread::spawn(|| read_commands(output))),
    })
}

/// How a menu ended.
#[derive(Default)]
pub struct Tracked {
    /// What the app is to do.
    pub command: Option<ShellCommand>,
    /// Whether Windows is doing something that was picked.
    pub is_running: bool,
    /// The process, if it can be used again.
    pub ready: Option<Ready>,
}

/// Shows the menu, at a place on the screen, and waits until something is picked or it closes.
///
/// A right-click elsewhere closes the menu and then does what it does without one, as with a menu of
/// this process.
///
/// `message` is posted to `owner` for this, and `made` with a pointer from `Box::into_raw` to the
/// `PathBuf` of a new item, which can be after this has returned.
pub fn track(owner: HWND, message: u32, made: u32, prepared: Prepared, place: POINT) -> Tracked {
    let Prepared {
        process,
        mut input,
        listing,
    } = prepared;
    let id = unsafe { GetProcessId(process.as_raw_handle()) };
    unsafe {
        // Its menu only works if its window can be the one in front.
        AllowSetForegroundWindow(id);
        SetCursor(LoadCursorW(null_mut(), IDC_APPSTARTING));
    }
    let _ = input.write_all(format!("{} {}\n", place.x, place.y).as_bytes());

    let window = owner as usize;
    let reading = std::thread::spawn(move || {
        let post = |message, what: usize, more: isize| unsafe {
            PostMessageW(window as HWND, message, what, more) != 0
        };
        let (mut output, _) = listing.wait();
        for line in output.by_ref().lines() {
            let Ok(line) = line else { break };
            if line == CLOSED {
                post(message, HAS_CLOSED, id as isize);
                return Some(output);
            } else if line == OPENED {
                post(message, HAS_OPENED, id as isize);
            } else if let Some(number) = line.strip_prefix(PICKED) {
                let number = number.parse().unwrap_or(ENDED);
                post(message, number, id as isize);
            } else if let Some(path) = line.strip_prefix(MADE) {
                post_made(window, made, path);
            }
        }
        post(message, ENDED, id as isize);
        None
    });

    let mut has_opened = false;
    // The messages of a right-click elsewhere, which are for the app once the menu is gone. While it
    // is open they come from `pass_right_click`.
    let mut elsewhere: Vec<MSG> = Vec::new();
    let pass_on = |elsewhere: Vec<MSG>| {
        for msg in elsewhere {
            unsafe { PostMessageW(msg.hwnd, msg.message, msg.wParam, msg.lParam) };
        }
    };
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        unsafe {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                // The app is closing: leave that to the main loop.
                PostQuitMessage(msg.wParam as i32);
                return Tracked::default();
            }
        }
        if msg.hwnd == owner && msg.message == message {
            // One from an earlier menu can still come.
            if msg.lParam != id as isize {
                continue;
            }
            match msg.wParam {
                HAS_OPENED => has_opened = true,
                HAS_CLOSED => {
                    pass_on(elsewhere);
                    let output = reading.join().ok().flatten();
                    let ready = output.map(|output| Ready {
                        process,
                        input,
                        output,
                    });
                    return Tracked {
                        ready,
                        ..Default::default()
                    };
                }
                what => {
                    pass_on(elsewhere);
                    let command = what.checked_sub(FIRST_COMMAND);
                    let command = command.and_then(|index| ShellCommand::ALL.get(index).copied());
                    return Tracked {
                        command,
                        is_running: what == IS_RUNNING,
                        ready: None,
                    };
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
            // Without the first, the second would open the menu of what was selected before.
            match msg.message {
                WM_RBUTTONDOWN => elsewhere = vec![msg],
                WM_RBUTTONUP if !elsewhere.is_empty() => elsewhere.push(msg),
                _ => {}
            }
            let gives_up = match msg.message {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => true,
                WM_KEYDOWN => msg.wParam == VK_ESCAPE as usize,
                _ => false,
            };
            if has_opened && msg.message == WM_KEYDOWN && gives_up {
                // The menu gets the keys itself, unless Windows didn't let its window be in front.
                send_escape(id);
            }
            if gives_up && !has_opened {
                // An extension may never let it open.
                unsafe { TerminateProcess(process.as_raw_handle(), 0) };
                pass_on(elsewhere);
                return Tracked::default();
            }
            continue;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Has a process' menu, or its submenu, close as Escape does.
fn send_escape(process: u32) {
    let mut window = null_mut();
    loop {
        window = unsafe { FindWindowExW(null_mut(), window, CLASS, null()) };
        if window.is_null() {
            return;
        }
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        if owner == process {
            // An open menu takes the keys that come to any window of its thread.
            unsafe { PostMessageW(window, WM_KEYDOWN, VK_ESCAPE as usize, 1) };
        }
    }
}

// ---- The process that shows the menu ----

/// The class of its window.
const CLASS: PCWSTR = w!("RsFileExplorerMoreOptions");

/// Whether what was picked has been started, and returned.
static HAS_RETURNED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The menu that is open, and then the one that was added to it, if any. Each is an
    /// IContextMenu3 or, if it isn't one, an IContextMenu2.
    static MENUS: RefCell<Vec<(Option<Com>, Option<Com>)>> = const { RefCell::new(Vec::new()) };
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

/// What the app wants of the process, once that is known.
enum Wanted {
    /// Show the menu here, on the screen.
    Show(i32, i32),
    /// Run the command that Windows has this name for, or the usual one if it is empty.
    Run(String),
}

/// Waits on a thread of its own until the app says what is wanted, as this one has to
/// handle messages meanwhile. If the app closes the input instead, the menu isn't wanted, and the
/// process ends, whatever it is doing.
fn wait_for_wanted() -> Arc<OnceLock<Wanted>> {
    let found = Arc::new(OnceLock::new());
    let for_thread = found.clone();
    let waiting = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        let line = line.trim_end();
        let wanted = match line.strip_prefix(RUN) {
            Some(verb) => Some(Wanted::Run(verb.to_owned())),
            None => (line.split_once(' '))
                .and_then(|(x, y)| Some(Wanted::Show(x.parse().ok()?, y.parse().ok()?))),
        };
        unsafe {
            let Some(wanted) = wanted else {
                TerminateProcess(GetCurrentProcess(), 0);
                return;
            };
            let _ = for_thread.set(wanted);
            PostThreadMessageW(waiting, WM_NULL, 0, 0);
        }
    });
    found
}

fn show() -> Option<()> {
    let mut lines = input_lines();
    let first = lines.next()?;
    if first == GET_READY {
        let count = lines.next()?.parse().ok()?;
        let paths: Vec<PathBuf> = lines.by_ref().take(count).map(PathBuf::from).collect();
        drop(lines);
        unsafe {
            let references = set_up();
            let mut request = wait_for_request(&paths);
            // Until something is picked, which ends the process once it is done.
            loop {
                show_menu(&mut request.into_iter(), Some(references))?;
                tell(CLOSED, "");
                request = wait_for_request(&[]);
            }
        }
    }
    if let Some(&(errand, _)) = ERRANDS.iter().find(|(_, word)| *word == first) {
        return run_errand(errand, &lines.map(PathBuf::from).collect::<Vec<_>>());
    }
    let request = request_after(first, &mut lines)?;
    // Another thread can't read the input while this has it.
    drop(lines);
    show_menu(&mut request.into_iter(), None)
}

/// Shows the menu that a request is for. This only returns something if nothing is picked and
/// `references`, from `set_up`, were given, by a process that shows more than one.
fn show_menu(lines: &mut dyn Iterator<Item = String>, references: Option<*mut i32>) -> Option<()> {
    let is_used_again = references.is_some();
    let first = lines.next()?;
    let mut numbers = first.split(' ').map(|n| n.parse::<isize>());
    let mut number = || numbers.next()?.ok();
    let app = number()? as HWND;
    let count = number()? as usize;
    let mut flag = || Some(number()? != 0);
    let (background, extended, in_pane, unpins) = (flag()?, flag()?, flag()?, flag()?);
    let app_can = ShellCommands {
        open: flag()?,
        change: flag()?,
        rename: flag()?,
        copy: flag()?,
        paste: flag()?,
        paste_shortcut: flag()?,
        link: flag()?,
        share: flag()?,
    };
    let instead_of_open = lines.next()?;
    let mut classes = || {
        let line = lines.next()?;
        Some(line.split_whitespace().map(str::to_owned).collect())
    };
    let (packaged, folder_packaged): (Vec<String>, Vec<String>) = (classes()?, classes()?);
    // The thread that waits for the place reads the rest.
    let paths: Vec<PathBuf> = lines.take(count).map(PathBuf::from).collect();
    let wanted = wait_for_wanted();

    unsafe {
        let references = references.unwrap_or_else(|| set_up());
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
        if app_can.rename {
            flags |= CMF_CANRENAME;
        }
        let make = |of_folder| make_menu(window, &paths, of_folder, flags);
        let (mut shell_menu, mut menu) = make(background)?;
        if let [path] = paths.as_slice()
            && !background
            && fs_model::is_drive_root(&path.to_string_lossy())
        {
            for (place, verb) in verbs(&shell_menu, menu) {
                if fs_model::is_drive_command(&verb) {
                    tell(COMMAND, &format!("{verb}\t{}", item_text(menu, place)));
                }
            }
        }
        tell(LISTED, "");
        let mut of_folder = in_pane.then(|| make(true)).flatten();
        let start = Instant::now();
        while start.elapsed() < LONGEST_WAIT && !matches!(wanted.get(), Some(Wanted::Run(_))) {
            let is_ready = has_packaged(&shell_menu, menu, &packaged);
            let is_folder_ready = (of_folder.as_ref())
                .is_none_or(|(menu, items)| has_packaged(menu, *items, &folder_packaged));
            if is_ready && is_folder_ready {
                break;
            }
            wait_handling_messages(50);
            // One that has been made doesn't get them any more.
            if !is_ready {
                let Some(next) = make(background) else {
                    break;
                };
                DestroyMenu(menu);
                (shell_menu, menu) = next;
            }
            if !is_folder_ready && let Some((_, old)) = of_folder.take() {
                DestroyMenu(old);
                of_folder = make(true);
            }
        }
        let after_open = (in_pane.then(|| order_in_cloud(&shell_menu, menu))).flatten();
        if app_can.open && (paths[0].is_dir() || fs_model::is_server(&paths[0])) {
            add_new_window(&shell_menu, menu, !instead_of_open.is_empty(), after_open);
        }
        if unpins && let Some((place, _)) = verbs(&shell_menu, menu).find(|(_, v)| v == "pintohome")
        {
            let mut info: MENUITEMINFOW = std::mem::zeroed();
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_STRING;
            info.dwTypeData = w!("Unpin from &Quick access").cast_mut();
            SetMenuItemInfoW(menu, place, 1, &info);
        }
        if background && app_can.paste {
            add_paste(menu, app_can.paste_shortcut);
        }
        if !instead_of_open.is_empty() {
            replace_open(&shell_menu, menu, &instead_of_open);
        }
        if let Some((folder_menu, items)) = &of_folder {
            add_folder_items(&shell_menu, menu, folder_menu, *items);
        }
        remove_spare_lines(menu);
        let with_new = match &of_folder {
            Some((folder_menu, _)) => Some(folder_menu),
            None => background.then_some(&shell_menu),
        };
        if let Some(with_new) = with_new {
            // For New on it, whose items are named in the app.
            new_menu::set_site(with_new, |path, edit| {
                if edit {
                    tell(MADE, &path.to_string_lossy());
                }
            });
        }
        let handlers = |menu: &Com| {
            (
                menu.query(&IID_ICONTEXTMENU3).ok(),
                menu.query(&IID_ICONTEXTMENU2).ok(),
            )
        };
        let added = of_folder.as_ref().map(|(menu, _)| handlers(menu));
        MENUS.set([handlers(&shell_menu)].into_iter().chain(added).collect());

        let place = loop {
            match wanted.get() {
                Some(&Wanted::Show(x, y)) => break POINT { x, y },
                Some(Wanted::Run(wanted)) => {
                    let own =
                        |&(place, _): &(u32, String)| GetMenuItemID(menu, place as i32) <= LAST;
                    let usual = GetMenuDefaultItem(menu, 1, 0);
                    let mut commands = verbs(&shell_menu, menu).filter(own);
                    let (place, _) = commands.find(|(place, verb)| match wanted.is_empty() {
                        true => *place == usual,
                        false => verb == wanted,
                    })?;
                    let command = GetMenuItemID(menu, place as i32) - FIRST;
                    SetWindowLongPtrW(window, GWLP_HWNDPARENT, app as isize);
                    end_when_done(references, references.read_volatile(), app);
                    let mut mouse = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut mouse);
                    invoke(&shell_menu, command, window, None, mouse);
                    handle_messages()
                }
                None => wait_handling_messages(250),
            }
        };
        SetWindowLongPtrW(window, GWLP_HWNDPARENT, app as isize);
        SetForegroundWindow(window);
        tell(OPENED, "");
        let how = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        RIGHT_CLICK.set(None);
        let hook = SetWindowsHookExW(
            WH_MSGFILTER,
            Some(note_right_click),
            null_mut(),
            GetCurrentThreadId(),
        );
        let picked = TrackPopupMenu(menu, how, place.x, place.y, 0, window, null()) as u32;
        UnhookWindowsHookEx(hook);
        if picked == 0
            && let Some(mouse) = RIGHT_CLICK.get()
        {
            pass_right_click(app, mouse);
        }
        // Before what was picked can open a window.
        SetForegroundWindow(app);
        if picked == 0 && is_used_again {
            MENUS.take();
            DestroyMenu(menu);
            DestroyWindow(window);
            return Some(());
        }
        let (picked_from, command) = match &of_folder {
            Some((folder_menu, _)) if (FOLDER_FIRST..=FOLDER_LAST).contains(&picked) => {
                (folder_menu, Some(picked - FOLDER_FIRST))
            }
            _ => (&shell_menu, picked.checked_sub(FIRST)),
        };
        let is_folders = !std::ptr::eq(picked_from, &shell_menu);
        let for_app = match picked {
            NEW_WINDOW => Some(ShellCommand::NewWindow),
            PASTE => Some(ShellCommand::Paste),
            PASTE_SHORTCUT => Some(ShellCommand::PasteShortcut),
            _ => command
                .and_then(|command| ShellCommand::from_verb(&verb(picked_from, command), app_can)),
        };
        let for_app = for_app
            .and_then(|command| ShellCommand::ALL.iter().position(|&known| known == command));
        let what = match for_app {
            Some(index) => FIRST_COMMAND + index,
            None if command.is_some() => IS_RUNNING,
            None => ENDED,
        };
        tell(PICKED, &what.to_string());
        let command = command.filter(|_| for_app.is_none())?;

        let folder = if background || is_folders {
            paths.first().cloned()
        } else {
            paths.first()?.parent().map(PathBuf::from)
        };
        // Nor is there one that holds the devices in Network.
        let folder = folder.filter(|folder| {
            !folder.as_os_str().is_empty() && !folder.to_string_lossy().starts_with("::")
        });
        end_when_done(references, references.read_volatile(), app);
        invoke(picked_from, command, window, folder.as_deref(), place);
        handle_messages()
    }
}

/// All that the app writes for a menu, which starts with a line that has been read.
fn request_after(first: String, lines: &mut dyn Iterator<Item = String>) -> Option<Vec<String>> {
    let count: usize = first.split(' ').nth(1)?.parse().ok()?;
    let rest = lines.take(LINES_BEFORE_PATHS - 1 + count);
    Some([first].into_iter().chain(rest).collect())
}

fn input_lines() -> impl Iterator<Item = String> {
    std::io::stdin().lines().map_while(Result::ok)
}

/// Waits until the app says what the next menu is for, and returns what it wrote. The menus
/// of `first` are made meanwhile, but not shown. As in `wait_for_wanted`, the process ends if the app closes the
/// input instead.
unsafe fn wait_for_request(first: &[PathBuf]) -> Vec<String> {
    static REQUEST: Mutex<Vec<String>> = Mutex::new(Vec::new());
    unsafe {
        let waiting = GetCurrentThreadId();
        std::thread::spawn(move || {
            let mut lines = input_lines();
            let request = lines
                .next()
                .and_then(|first| request_after(first, &mut lines));
            let Some(request) = request else {
                TerminateProcess(GetCurrentProcess(), 0);
                return;
            };
            *REQUEST.lock().unwrap_or_else(PoisonError::into_inner) = request;
            PostThreadMessageW(waiting, WM_NULL, 0, 0);
        });
        let mut first = first.iter();
        loop {
            let request =
                std::mem::take(&mut *REQUEST.lock().unwrap_or_else(PoisonError::into_inner));
            if !request.is_empty() {
                return request;
            }
            match first.next() {
                // What it loaded has to stay loaded.
                Some(path) => std::mem::forget(make_menu(
                    null_mut(),
                    std::slice::from_ref(path),
                    false,
                    CMF_ITEMMENU,
                )),
                None => wait_handling_messages(250),
            }
        }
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

/// Runs a command of a menu, given by its number, in a folder.
unsafe fn invoke(menu: &Com, command: u32, window: HWND, folder: Option<&Path>, place: POINT) {
    let folder = folder.map(wide_path);
    let mut info: CMINVOKECOMMANDINFOEX = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<CMINVOKECOMMANDINFOEX>() as u32;
    info.fMask = SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE;
    info.hwnd = window;
    // A command's number, in place of its name.
    info.lpVerb = command as usize as *const u8;
    info.lpVerbW = command as usize as *const u16;
    info.lpDirectoryW = folder.as_ref().map_or(null(), |folder| folder.as_ptr());
    info.nShow = SW_SHOWNORMAL;
    info.ptInvoke = place;
    // IContextMenu::InvokeCommand
    let invoke: unsafe extern "system" fn(*mut c_void, *const CMINVOKECOMMANDINFOEX) -> HRESULT =
        unsafe { method(menu.0, 4) };
    unsafe { invoke(menu.0, &info) };
}

/// Gives a drive a new name, as Explorer does. If that takes an administrator, Windows asks, and it
/// shows its own message if it can't be done.
pub fn rename_drive(owner: HWND, root: &str, name: &str) -> bool {
    unsafe {
        let pidl = ILCreateFromPathW(wide(root).as_ptr());
        if pidl.is_null() {
            return false;
        }
        let folder = get(|out| SHBindToParent(pidl, &IID_ISHELLFOLDER, out, null_mut()));
        let done = folder.is_ok_and(|folder| {
            // IShellFolder::SetNameOf
            let set_name: unsafe extern "system" fn(
                *mut c_void,
                HWND,
                *const ITEMIDLIST,
                PCWSTR,
                u32,
                *mut *mut ITEMIDLIST,
            ) -> HRESULT = method(folder.0, 12);
            let (item, name) = (ILFindLastID(pidl), wide(name));
            let how = SHGDN_INFOLDER | SHGDN_FOREDITING;
            set_name(folder.0, owner, item, name.as_ptr(), how, null_mut()) >= 0
        });
        ILFree(pidl);
        done
    }
}

/// The part of a drive's name that can be changed: without its letter.
pub fn drive_name(root: &str) -> String {
    unsafe {
        let pidl = ILCreateFromPathW(wide(root).as_ptr());
        let mut name = null_mut();
        if pidl.is_null() || SHGetNameFromIDList(pidl, SIGDN_PARENTRELATIVEEDITING, &mut name) < 0 {
            ILFree(pidl);
            return String::new();
        }
        ILFree(pidl);
        let text = from_wide_ptr(name);
        CoTaskMemFree(name.cast());
        text
    }
}

/// Makes the menu, as Windows has it and as one that can be shown. `background` is for that of the
/// empty space in a folder.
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
        let is_added = background && flags & CMF_ITEMMENU != 0;
        let (first, last, flags) = match is_added {
            true => (
                FOLDER_FIRST,
                FOLDER_LAST,
                flags & !(CMF_ITEMMENU | CMF_CANRENAME),
            ),
            false => (FIRST, LAST, flags),
        };
        if fill(shell_menu.0, menu, 0, first, last, flags) < 0 {
            DestroyMenu(menu);
            return None;
        }
        Some((shell_menu, menu))
    }
}

/// The number that a menu itself has for one of its commands, from the one it was given.
fn command_of(id: u32) -> Option<u32> {
    match id {
        FIRST..=LAST => Some(id - FIRST),
        FOLDER_FIRST..=FOLDER_LAST => Some(id - FOLDER_FIRST),
        _ => None,
    }
}

unsafe fn item_text(menu: HMENU, place: u32) -> String {
    let mut text = [0u16; 256];
    let length = text.len() as i32;
    unsafe { GetMenuStringW(menu, place, text.as_mut_ptr(), length, MF_BYPOSITION) };
    from_wide(&text)
}

/// The verbs on a menu, with their places. Not those on its submenus.
unsafe fn verbs(shell_menu: &Com, menu: HMENU) -> impl Iterator<Item = (u32, String)> {
    let count = unsafe { GetMenuItemCount(menu) }.max(0);
    (0..count).filter_map(move |place| unsafe {
        let command = command_of(GetMenuItemID(menu, place))?;
        Some((place as u32, verb(shell_menu, command)))
    })
}

/// Whether the commands of app packages are on a menu, of which those with these classes can be.
unsafe fn has_packaged(shell_menu: &Com, menu: HMENU, expected: &[String]) -> bool {
    let verbs: Vec<String> = unsafe { verbs(shell_menu, menu) }
        .map(|(_, verb)| verb)
        .collect();
    fs_model::has_packaged(&verbs, expected)
}

thread_local! {
    /// Where the right mouse button was last pressed while the menu was open.
    static RIGHT_CLICK: Cell<Option<POINT>> = const { Cell::new(None) };
}

/// Sees the messages that the open menu gets.
unsafe extern "system" fn note_right_click(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == MSGF_MENU as i32 {
            let msg = &*(lparam as *const MSG);
            if matches!(msg.message, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK) {
                RIGHT_CLICK.set(Some(msg.pt));
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

/// Gives the app a right-click in its window that closed the menu, as Windows only does that with a
/// menu of the same process. `track` keeps it until the menu is gone.
unsafe fn pass_right_click(app: HWND, mouse: POINT) {
    unsafe {
        let window = WindowFromPoint(mouse);
        if window.is_null() || GetAncestor(window, GA_ROOT) != app {
            return;
        }
        let mut place = mouse;
        let mut inside: RECT = std::mem::zeroed();
        ScreenToClient(window, &mut place);
        GetClientRect(window, &mut inside);
        if PtInRect(&inside, place) == 0 {
            return;
        }
        let place = (place.x & 0xFFFF | place.y << 16) as LPARAM;
        PostMessageW(window, WM_RBUTTONDOWN, 2 /* MK_RBUTTON */, place);
        // If it is still down, the app gets that itself.
        let button = match GetSystemMetrics(SM_SWAPBUTTON) {
            0 => VK_RBUTTON,
            _ => VK_LBUTTON,
        };
        if GetAsyncKeyState(button as i32) >= 0 {
            PostMessageW(window, WM_RBUTTONUP, 0, place);
        }
    }
}

/// Has Expand or Collapse in place of Open, with a line under it, as Explorer's navigation pane
/// does. The app does it when Open is picked.
unsafe fn replace_open(shell_menu: &Com, menu: HMENU, text: &str) {
    unsafe {
        let Some((place, _)) = verbs(shell_menu, menu).find(|(_, verb)| verb == "open") else {
            return;
        };
        let mut text = wide(text);
        let mut info: MENUITEMINFOW = std::mem::zeroed();
        info.cbSize = size_of::<MENUITEMINFOW>() as u32;
        info.fMask = MIIM_STRING;
        info.dwTypeData = text.as_mut_ptr();
        SetMenuItemInfoW(menu, place, 1, &info);
        InsertMenuW(menu, place + 1, MF_BYPOSITION | MF_SEPARATOR, 0, null());
    }
}

/// All there is to know about an item, to put it elsewhere. Its text is in `text`.
unsafe fn item_info(menu: HMENU, place: u32, text: &mut [u16; 256]) -> Option<MENUITEMINFOW> {
    unsafe {
        let mut info: MENUITEMINFOW = std::mem::zeroed();
        info.cbSize = size_of::<MENUITEMINFOW>() as u32;
        info.fMask = MIIM_FTYPE
            | MIIM_STATE
            | MIIM_ID
            | MIIM_SUBMENU
            | MIIM_STRING
            | MIIM_BITMAP
            | MIIM_DATA;
        info.dwTypeData = text.as_mut_ptr();
        info.cch = text.len() as u32;
        (GetMenuItemInfoW(menu, place, 1, &mut info) != 0).then_some(info)
    }
}

/// Takes out the lines that have nothing between them any more, after items were moved or removed.
unsafe fn remove_spare_lines(menu: HMENU) {
    unsafe {
        let is_line = |place: i32| {
            let state = GetMenuState(menu, place as u32, MF_BYPOSITION);
            state != u32::MAX && state & (MF_SEPARATOR | MF_POPUP) == MF_SEPARATOR
        };
        for place in (1..GetMenuItemCount(menu)).rev() {
            if is_line(place) && is_line(place - 1) {
                DeleteMenu(menu, place as u32, MF_BYPOSITION);
            }
        }
    }
}

/// Puts the items of a cloud's menu in the order that Explorer's navigation pane has
/// (`fs_model::order_in_cloud`). Returns how many come after Open now, if it is one.
unsafe fn order_in_cloud(shell_menu: &Com, menu: HMENU) -> Option<u32> {
    unsafe {
        let mut text = [0u16; 256];
        let items: Vec<ClassicItem> = (0..GetMenuItemCount(menu).max(0) as u32)
            .map(|place| {
                let Some(info) = item_info(menu, place, &mut text) else {
                    return ClassicItem::default();
                };
                let command = command_of(info.wID);
                ClassicItem {
                    verb: command.map_or(String::new(), |command| verb(shell_menu, command)),
                    is_line: info.fType & MFT_SEPARATOR != 0,
                    has_submenu: !info.hSubMenu.is_null(),
                }
            })
            .collect();
        let moved = fs_model::order_in_cloud(&items)?;
        for (count, &place) in moved.iter().enumerate() {
            if let Some(info) = item_info(menu, place as u32, &mut text) {
                // Its submenu goes with it.
                RemoveMenu(menu, place as u32, MF_BYPOSITION);
                InsertMenuItemW(menu, 1 + count as u32, 1, &info);
            }
        }
        Some(moved.len() as u32)
    }
}

/// Adds what is on the menu of the empty space in a folder or drive to that of its item, where
/// Explorer's navigation pane has it: New above Properties and the rest above Copy. Create shortcut
/// isn't there. The added items keep their numbers, which are of `folder_menu`.
unsafe fn add_folder_items(shell_menu: &Com, menu: HMENU, folder_menu: &Com, items: HMENU) {
    unsafe {
        let place_of = |wanted: &str| {
            let found = verbs(shell_menu, menu).find(|(_, verb)| verb == wanted);
            found.map(|(place, _)| place)
        };
        if let Some(link) = place_of("link") {
            DeleteMenu(menu, link, MF_BYPOSITION);
        }
        let end = GetMenuItemCount(menu).max(0) as u32;
        let known: Vec<String> = (0..end)
            .map(|place| item_text(menu, place).replace('&', ""))
            .collect();
        let properties = place_of("properties").unwrap_or(end);
        let copy = place_of("copy").unwrap_or(properties);
        // From the last, so that the places stay right: first New, then the others.
        for (is_new, at) in [(true, properties), (false, copy)] {
            let mut added = false;
            for place in (0..GetMenuItemCount(items).max(0) as u32).rev() {
                let mut text = [0u16; 256];
                let Some(info) = item_info(items, place, &mut text)
                    .filter(|info| info.fType & MFT_SEPARATOR == 0)
                else {
                    continue;
                };
                // One with a submenu has a verb too.
                let verb = command_of(info.wID).map(|command| verb(folder_menu, command));
                let verb = verb.unwrap_or_default();
                if verb.eq_ignore_ascii_case("new") != is_new
                    || !fs_model::is_added_in_pane(&from_wide(&text), &verb, &known)
                {
                    continue;
                }
                if !added {
                    InsertMenuW(menu, at, MF_BYPOSITION | MF_SEPARATOR, 0, null());
                    added = true;
                }
                // Its submenu goes with it.
                RemoveMenu(items, place, MF_BYPOSITION);
                InsertMenuItemW(menu, at, 1, &info);
            }
        }
    }
}

/// Puts Open in new window after Open, as in Explorer, or at the end of that group. On the menu of a
/// cloud in the navigation pane it is after the items that `order_in_cloud` put there. Windows leaves
/// it out elsewhere.
unsafe fn add_new_window(shell_menu: &Com, menu: HMENU, at_end: bool, after_open: Option<u32>) {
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
            let mut place = open + 1 + after_open.unwrap_or(0);
            while at_end
                && after_open.is_none()
                && place < GetMenuItemCount(menu) as u32
                && GetMenuState(menu, place, MF_BYPOSITION) & (MF_SEPARATOR | MF_POPUP)
                    != MF_SEPARATOR
            {
                place += 1;
            }
            InsertMenuW(menu, place, flags, NEW_WINDOW as usize, text.as_ptr());
        }
    }
}

/// Puts Paste and Paste shortcut first on the menu of empty space, greyed if they can't be used.
/// In Explorer they come from its window, not from the folder, so Windows leaves them out here.
unsafe fn add_paste(menu: HMENU, can_link: bool) {
    unsafe {
        let can_paste = IsClipboardFormatAvailable(CF_HDROP as u32) != 0;
        let items = [
            (PASTE, w!("&Paste"), can_paste),
            (PASTE_SHORTCUT, w!("Paste &shortcut"), can_link),
        ];
        InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, null());
        for (place, (command, text, enabled)) in items.into_iter().enumerate() {
            let state = if enabled { MF_ENABLED } else { MF_GRAYED };
            let flags = MF_BYPOSITION | MF_STRING | state;
            InsertMenuW(menu, place as u32, flags, command as usize, text);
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
        let pidl = id_list_of(path);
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
///
/// It also brings the window that opens to the front, if the app is still there: Format's would
/// stay behind it.
unsafe fn end_when_done(references: *const i32, before: i32, app: HWND) {
    let (references, app) = (references as usize, app as usize);
    std::thread::spawn(move || {
        let mut last_used = Instant::now();
        let mut last_held = last_used;
        let mut had_window = false;
        while !fs_model::menu_process_is_done(last_used.elapsed(), last_held.elapsed()) {
            std::thread::sleep(Duration::from_millis(250));
            unsafe {
                let mut own: HWND = null_mut();
                EnumWindows(Some(find_own), &raw mut own as LPARAM);
                let has_window = !own.is_null();
                let mut copied_by = 0;
                let clipboard = GetClipboardOwner();
                if !clipboard.is_null() {
                    GetWindowThreadProcessId(clipboard, &mut copied_by);
                }
                let app = app as HWND;
                if has_window && !had_window && GetForegroundWindow() == app {
                    SetForegroundWindow(own);
                }
                had_window = has_window;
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
        *(found as *mut HWND) = window;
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
        class.lpszClassName = CLASS;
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
        // Not borrowed during the calls, which can lead back here.
        let menus: Vec<_> = MENUS.with_borrow(|menus| {
            let pointer = |menu: &Option<Com>| menu.as_ref().map(|menu| menu.0);
            (menus.iter())
                .map(|(third, second)| (pointer(third), pointer(second)))
                .collect()
        });
        // Which of them an item to be drawn is on follows from its number, but not which one a
        // submenu is on, so they are all told of those.
        let item = unsafe {
            match msg {
                WM_DRAWITEM => (*(lparam as *const DRAWITEMSTRUCT)).itemID,
                WM_MEASUREITEM => (*(lparam as *const MEASUREITEMSTRUCT)).itemID,
                _ => 0,
            }
        };
        let first = (item >= FOLDER_FIRST && menus.len() > 1) as usize;
        for &(third, second) in &menus[first.min(menus.len())..] {
            if msg == WM_INITMENUPOPUP {
                unsafe { tell_menu(third, second, msg, wparam, lparam) };
            } else if let Some(result) = unsafe { tell_menu(third, second, msg, wparam, lparam) } {
                return result;
            }
        }
        if msg == WM_INITMENUPOPUP {
            return 0;
        }
    }
    unsafe { DefWindowProcW(window, msg, wparam, lparam) }
}

/// Passes a message on to a menu, as an IContextMenu3 or IContextMenu2. None if it isn't for it.
unsafe fn tell_menu(
    third: Option<*mut c_void>,
    second: Option<*mut c_void>,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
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
            return Some(result);
        }
    } else if let Some(menu) = second {
        // IContextMenu2::HandleMenuMsg
        let handle: unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM) -> HRESULT =
            unsafe { method(menu, 6) };
        if unsafe { handle(menu, msg, wparam, lparam) } == S_OK {
            return Some(if msg == WM_INITMENUPOPUP { 0 } else { 1 });
        }
    }
    None
}

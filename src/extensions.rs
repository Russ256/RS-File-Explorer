//! The items that other programs put on the right-click menu, as on Windows 11's own: the
//! commands (IExplorerCommand) that the manifests of installed app packages declare. What
//! programs add in the older ways is only under "Show more options" (`classic_menu.rs`).
//!
//! Windows runs these commands in processes of their own, so none are loaded into this one. They
//! can still be slow, so each is asked about the items on a thread of its own, which then waits
//! to be told whether the command was picked. The menu does without those that take too long.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GdiFlush, HBITMAP, SelectObject,
};
use windows_sys::Win32::Storage::Packaging::Appx::GetPackagePathByFullName;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::Registry::{
    HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{GUID, HRESULT, PWSTR, w};

use crate::com::{Com, from_wide, get, get_text, method, wide};
use crate::dnd;
use crate::fs_model::{self, MenuExtension, MenuItemKind};
use crate::open_with;
use crate::registry;

pub const IID_IEXPLORERCOMMAND: GUID = GUID::from_u128(0xa08ce4d0_fa25_44ab_b57c_c7b1c323e0b9);

/// The commands that these items can use. The menu's own must be below these.
const FIRST: u32 = 3000;
const LAST: u32 = 3999;
/// How long the menu waits for them, from when they were asked. Usually the first menu takes a
/// few tenths of a second, as the programs have to start, and later ones next to nothing.
const LONGEST_WAIT: Duration = Duration::from_millis(1500);
/// How deep submenus go.
const DEEPEST: usize = 3;

/// The packages that have COM classes, and what is known of the packages of this user.
const COM_PACKAGES: &str = "PackagedCom\\Package";
const PACKAGES: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";
/// The extensions that the user or an administrator has turned off.
const BLOCKED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Shell Extensions\\Blocked";
/// Windows Terminal's "Open in Terminal", and that of its preview. The app has its own.
const TERMINALS: [&str; 2] = [
    "9F156763-7844-4DC4-B2B1-901F640F5155",
    "02DB545A-3E20-46DE-83A5-1329B1E88B6B",
];

/// A package with commands for the menu.
struct Package {
    full_name: String,
    folder: PathBuf,
    /// The name that is shown, or where Windows finds it.
    title: String,
    extensions: Vec<MenuExtension>,
}

/// The packages found when a menu was last opened. A new version of one has another name, so
/// their manifests are read only once.
static PACKAGES_FOUND: Mutex<Vec<Arc<Package>>> = Mutex::new(Vec::new());

/// A picture, deleted when dropped.
struct Picture(HBITMAP);

// Pictures belong to the process, not to a thread.
unsafe impl Send for Picture {}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

/// An item, as its program describes it.
struct Item {
    title: String,
    icon: Option<Picture>,
    state: i32,
    flags: i32,
    /// What is on its submenu, if it has one.
    items: Vec<Item>,
}

/// An app's items, once their threads have answered.
struct App {
    title: String,
    icon: Option<Picture>,
    /// Whether they are on a submenu.
    together: bool,
    /// One for each of its commands that suits the items. None until it is known, and for one
    /// that isn't to be shown.
    items: Vec<Option<Item>>,
}

/// Which item was picked: the app and its command, by their places, and the place on each
/// submenu from there.
#[derive(Clone, PartialEq)]
struct Place {
    app: usize,
    command: usize,
    path: Vec<usize>,
}

#[derive(Default)]
struct State {
    /// In the order they are on the menu.
    apps: Vec<App>,
    /// How many threads have still to answer; None until they have been started.
    waiting: Option<usize>,
    /// Whether the menu is closed, and what was picked from it.
    closed: bool,
    picked: Option<Place>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that a thread has answered.
    fn answered(&self, place: &Place, item: Option<Item>) {
        let mut state = self.lock();
        state.apps[place.app].items[place.command] = item;
        state.waiting = state.waiting.map(|waiting| waiting - 1);
        self.changed.notify_all();
    }

    /// Waits until the menu is closed, and returns what was picked.
    fn wait_for_pick(&self) -> Option<Place> {
        let open = |state: &mut State| !state.closed;
        let state = (self.changed).wait_while(self.lock(), open);
        let state = state.unwrap_or_else(PoisonError::into_inner);
        state.picked.clone()
    }
}

/// The items of other programs for one menu. Must be kept until that is closed and its command,
/// if picked, has been run.
pub struct Extensions {
    shared: Arc<Shared>,
    asked: Instant,
    /// What each command on the menu stands for, counted from `FIRST`.
    commands: RefCell<Vec<Place>>,
    /// The pictures on the menu.
    icons: RefCell<Vec<Picture>>,
}

impl Drop for Extensions {
    fn drop(&mut self) {
        self.close(None);
    }
}

impl Extensions {
    /// Starts asking for what there is for some items, which are files and folders, or for the
    /// empty space in one folder.
    pub fn ask(paths: Vec<PathBuf>, kinds: Vec<MenuItemKind>, icon_size: i32) -> Extensions {
        let shared = Arc::new(Shared::default());
        let for_thread = shared.clone();
        std::thread::spawn(move || start(&for_thread, &Arc::new(paths), &kinds, icon_size));
        Extensions {
            shared,
            asked: Instant::now(),
            commands: RefCell::new(Vec::new()),
            icons: RefCell::new(Vec::new()),
        }
    }

    /// The classes of the commands that app packages have for items of these kinds, Windows
    /// Terminal's included.
    pub fn classes(kinds: &[MenuItemKind]) -> Vec<String> {
        let packages = packages();
        (packages.iter())
            .flat_map(|package| &package.extensions)
            .filter(|extension| extension.suits(kinds) && !is_blocked(&extension.class))
            .map(|extension| extension.class.clone())
            .collect()
    }

    /// Adds the items to the end of a menu, in the order of their apps' names, as in Explorer. The
    /// menu's own item for an app is among them: `add_own` adds it, once.
    pub fn add_to(&self, menu: HMENU, own_app: &str, add_own: &mut dyn FnMut()) {
        let left = LONGEST_WAIT.saturating_sub(self.asked.elapsed());
        let waiting = |state: &mut State| state.waiting != Some(0);
        let (mut state, _) = (self.shared.changed)
            .wait_timeout_while(self.shared.lock(), left, waiting)
            .unwrap_or_else(PoisonError::into_inner);
        let mut own_is_next = true;
        for (app, about) in state.apps.iter_mut().enumerate() {
            let items = about.items.iter_mut().enumerate();
            let items: Vec<(usize, Item)> = items
                .filter_map(|(command, item)| Some((command, item.take()?)))
                .collect();
            if items.is_empty() {
                continue;
            }
            if own_is_next && fs_model::cmp_ignore_case(own_app, &about.title).is_lt() {
                own_is_next = false;
                add_own();
            }
            let place = |command| Place {
                app,
                command,
                path: Vec::new(),
            };
            let together = about.together.then(|| unsafe { CreatePopupMenu() });
            for (command, item) in items {
                self.add(together.unwrap_or(menu), item, place(command));
            }
            if let Some(submenu) = together {
                let picture = about.icon.take();
                let title = about.title.replace('&', "&&");
                self.append(menu, &title, submenu as usize, MF_POPUP, picture);
            }
        }
        if own_is_next {
            add_own();
        }
    }

    fn add(&self, menu: HMENU, item: Item, place: Place) {
        let separator = || unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, null()) };
        if item.flags & ECF_ISSEPARATOR != 0 {
            separator();
            return;
        }
        if item.flags & ECF_SEPARATORBEFORE != 0 {
            separator();
        }
        let mut flags = MF_STRING;
        if item.state & ECS_DISABLED != 0 {
            flags |= MF_GRAYED;
        }
        if item.state & ECS_CHECKED != 0 {
            flags |= MF_CHECKED;
        }
        if item.items.is_empty() {
            let command = FIRST + self.commands.borrow().len() as u32;
            if command > LAST {
                return;
            }
            self.commands.borrow_mut().push(place);
            self.append(menu, &item.title, command as usize, flags, item.icon);
        } else {
            let submenu = unsafe { CreatePopupMenu() };
            for (index, child) in item.items.into_iter().enumerate() {
                let mut place = place.clone();
                place.path.push(index);
                self.add(submenu, child, place);
            }
            let flags = flags | MF_POPUP;
            self.append(menu, &item.title, submenu as usize, flags, item.icon);
        }
        if item.flags & ECF_SEPARATORAFTER != 0 {
            separator();
        }
    }

    fn append(
        &self,
        menu: HMENU,
        title: &str,
        id: usize,
        flags: MENU_ITEM_FLAGS,
        icon: Option<Picture>,
    ) {
        unsafe {
            AppendMenuW(menu, flags, id, wide(title).as_ptr());
            let Some(icon) = icon else { return };
            let mut info: MENUITEMINFOW = std::mem::zeroed();
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_BITMAP;
            info.hbmpItem = icon.0;
            SetMenuItemInfoW(menu, GetMenuItemCount(menu) as u32 - 1, 1, &info);
            self.icons.borrow_mut().push(icon);
        }
    }

    /// Runs a command picked from the menu, if it is one of these. Doesn't wait for it.
    pub fn run(&self, command: i32) {
        let index = (command as u32).wrapping_sub(FIRST) as usize;
        let place = self.commands.borrow().get(index).cloned();
        if place.is_some() {
            // Its process may show a window, which Windows only lets the one in front do.
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        }
        self.close(place);
    }

    /// Tells the threads that the menu is closed. Only the first call counts.
    fn close(&self, picked: Option<Place>) {
        let mut state = self.shared.lock();
        if !state.closed {
            state.closed = true;
            state.picked = picked;
            self.shared.changed.notify_all();
        }
    }
}

// ---- The threads that ask ----

/// Sets up COM on a thread without a message loop, for as long as this is kept.
struct Apartment;

impl Apartment {
    fn new() -> Apartment {
        unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
        Apartment
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Starts a thread for each command that suits the items.
fn start(shared: &Arc<Shared>, paths: &Arc<Vec<PathBuf>>, kinds: &[MenuItemKind], icon_size: i32) {
    let _apartment = Apartment::new();
    let mut threads = Vec::new();
    let mut apps = Vec::new();
    let mut packages: Vec<(String, Arc<Package>)> = (packages().into_iter())
        .map(|package| (resource_text(&package.title), package))
        .collect();
    packages.sort_by(|(a, _), (b, _)| fs_model::cmp_ignore_case(a, b));
    for (title, package) in packages {
        // Each app of the package has items of its own.
        let mut ids: Vec<&str> = Vec::new();
        for extension in &package.extensions {
            if !ids.contains(&extension.app.as_str()) {
                ids.push(&extension.app);
            }
        }
        for id in ids {
            let classes: Vec<&str> = (package.extensions.iter())
                .filter(|extension| extension.app == id && extension.suits(kinds))
                .map(|extension| extension.class.as_str())
                .filter(|class| !TERMINALS.contains(class) && !is_blocked(class))
                .collect();
            if classes.is_empty() {
                continue;
            }
            for (command, class) in classes.iter().enumerate() {
                let place = Place {
                    app: apps.len(),
                    command,
                    path: Vec::new(),
                };
                threads.push((place, format!("{{{class}}}"), package.folder.clone()));
            }
            // As in Explorer, an app with several has them on a submenu under its name, also if all
            // but one turn out to be hidden, as OneDrive's can be.
            let together = classes.len() > 1;
            let icon = together.then(|| app_icon(&package, id, icon_size));
            apps.push(App {
                title: title.clone(),
                icon: icon.flatten(),
                together,
                items: classes.iter().map(|_| None).collect(),
            });
        }
    }
    let mut state = shared.lock();
    state.apps = apps;
    state.waiting = Some(threads.len());
    shared.changed.notify_all();
    drop(state);
    for (place, class, folder) in threads {
        let (shared, paths) = (shared.clone(), paths.clone());
        std::thread::spawn(move || serve(&shared, &paths, place, &class, &folder, icon_size));
    }
}

/// Asks one command about the items and, if it is then picked, runs it.
fn serve(
    shared: &Shared,
    paths: &[PathBuf],
    place: Place,
    class: &str,
    folder: &Path,
    icon_size: i32,
) {
    let _apartment = Apartment::new();
    let found = create_command(class).and_then(|command| {
        let items = dnd::shell_items(paths)?;
        let (item, command) = describe(command, &items, folder, icon_size, DEEPEST)?;
        Some((items, item, command))
    });
    let Some((items, item, command)) = found else {
        shared.answered(&place, None);
        return;
    };
    shared.answered(&place, Some(item));
    let Some(picked) = shared.wait_for_pick() else {
        return;
    };
    if (picked.app, picked.command) != (place.app, place.command) {
        return;
    }
    let mut command = &command;
    for &index in &picked.path {
        let Some(next) = command.commands.get(index) else {
            return;
        };
        command = next;
    }
    unsafe {
        // IExplorerCommand::Invoke
        let invoke: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT =
            method(command.command.0, 8);
        invoke(command.command.0, items.0, null_mut());
    }
}

/// An IExplorerCommand, and those on its submenu, at the same places as their items.
struct Command {
    command: Com,
    commands: Vec<Command>,
}

fn create_command(class: &str) -> Option<Com> {
    let mut id = GUID::from_u128(0);
    if unsafe { CLSIDFromString(wide(class).as_ptr(), &mut id) } < 0 {
        return None;
    }
    // Only in another process.
    let context = CLSCTX_LOCAL_SERVER;
    get(|out| unsafe { CoCreateInstance(&id, null_mut(), context, &IID_IEXPLORERCOMMAND, out) })
        .ok()
}

/// What a command shows for the items. None if it is hidden for them.
fn describe(
    command: Com,
    items: &Com,
    folder: &Path,
    icon_size: i32,
    depth: usize,
) -> Option<(Item, Command)> {
    type GetText = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut PWSTR) -> HRESULT;
    type GetState = unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut u32) -> HRESULT;
    type GetFlags = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
    type GetList = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    let this = command.0;
    let text =
        |index| get_text(|out| unsafe { method::<GetText>(this, index)(this, items.0, out) });
    let (mut state, mut flags) = (0, 0);
    unsafe {
        // IExplorerCommand::GetFlags and GetState, which is allowed to take its time.
        let get_flags: GetFlags = method(this, 9);
        if get_flags(this, &mut flags) < 0 {
            flags = 0;
        }
        let get_state: GetState = method(this, 7);
        if get_state(this, items.0, TRUE, &mut state) < 0 {
            return None;
        }
    }
    let (state, flags) = (state as i32, flags as i32);
    if state & ECS_HIDDEN != 0 {
        return None;
    }
    let is_separator = flags & ECF_ISSEPARATOR != 0;
    let mut item = Item {
        // IExplorerCommand::GetTitle. An & in it is as on any menu.
        title: text(3).unwrap_or_default(),
        icon: None,
        state,
        flags,
        items: Vec::new(),
    };
    if item.title.is_empty() && !is_separator {
        return None;
    }
    // IExplorerCommand::GetIcon
    if let Some(icon) = text(4).filter(|icon| !is_separator && !icon.is_empty()) {
        item.icon = picture(&icon, folder, icon_size);
    }
    let mut commands = Vec::new();
    if flags & (ECF_HASSUBCOMMANDS | ECF_ISDROPDOWN) != 0 && depth > 1 {
        // IExplorerCommand::EnumSubCommands and IEnumExplorerCommand::Next
        let list = get(|out| unsafe { method::<GetList>(this, 10)(this, out) }).ok()?;
        loop {
            let mut count = 0;
            let next = get(|out| unsafe {
                match method::<Next>(list.0, 3)(list.0, 1, out, &mut count) {
                    S_OK => S_OK,
                    _ => E_FAIL,
                }
            });
            let Ok(next) = next else { break };
            if let Some((child, command)) = describe(next, items, folder, icon_size, depth - 1) {
                item.items.push(child);
                commands.push(command);
            }
        }
        // Nothing would happen if it were picked.
        if item.items.is_empty() {
            return None;
        }
    }
    Some((item, Command { command, commands }))
}

// ---- The packages ----

/// The packages with commands for the menu, by name.
fn packages() -> Vec<Arc<Package>> {
    let mut found = (PACKAGES_FOUND.lock()).unwrap_or_else(PoisonError::into_inner);
    let known = std::mem::take(&mut *found);
    let mut names = registry::subkeys(HKEY_CLASSES_ROOT, COM_PACKAGES);
    names.sort_unstable();
    for name in names {
        let package = match known.iter().find(|package| package.full_name == name) {
            Some(package) => package.clone(),
            None => match read_package(name) {
                Some(package) => Arc::new(package),
                // Installed for another user only.
                None => continue,
            },
        };
        found.push(package);
    }
    (found.iter())
        .filter(|package| !package.extensions.is_empty())
        .cloned()
        .collect()
}

fn read_package(full_name: String) -> Option<Package> {
    let key = format!("{PACKAGES}\\{full_name}");
    let folder = registry::read_text(HKEY_CURRENT_USER, &key, w!("PackageRootFolder"))?;
    let folder = PathBuf::from(folder);
    let title = registry::read_text(HKEY_CURRENT_USER, &key, w!("DisplayName"));
    // Programs that are installed in the ordinary way, such as OneDrive, can have a package too. Its
    // files, which its commands and icons are in, are then in the program's folder, but the
    // manifest isn't.
    let manifest = (manifest_folder(&full_name)
        .into_iter()
        .chain([folder.clone()]))
    .find_map(|folder| std::fs::read(folder.join("AppxManifest.xml")).ok())
    .unwrap_or_default();
    Some(Package {
        title: title.unwrap_or_default(),
        extensions: fs_model::menu_extensions(&String::from_utf8_lossy(&manifest)),
        folder,
        full_name,
    })
}

/// The folder that Windows keeps a package in.
fn manifest_folder(full_name: &str) -> Option<PathBuf> {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let name = wide(full_name);
    let result = unsafe { GetPackagePathByFullName(name.as_ptr(), &mut length, path.as_mut_ptr()) };
    (result == ERROR_SUCCESS).then(|| PathBuf::from(from_wide(&path)))
}

fn is_blocked(class: &str) -> bool {
    let name = wide(&format!("{{{class}}}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .any(|root| registry::read_text(root, BLOCKED, name.as_ptr()).is_some())
}

/// Text that may be kept in a program or package, as "@{package?ms-resource:...}" or
/// "@file,-1".
fn resource_text(text: &str) -> String {
    if !text.starts_with('@') {
        return text.to_owned();
    }
    let mut found = [0u16; 1024];
    let length = found.len() as u32;
    let result =
        unsafe { SHLoadIndirectString(wide(text).as_ptr(), found.as_mut_ptr(), length, null()) };
    if result < 0 {
        String::new()
    } else {
        from_wide(&found)
    }
}

fn app_icon(package: &Package, app: &str, size: i32) -> Option<Picture> {
    let family = fs_model::package_family(&package.full_name)?;
    let name = format!("shell:AppsFolder\\{family}!{app}");
    let icon = open_with::icon_of(&name, size, SIIGBF_ICONONLY).map(Picture);
    // One that isn't on the Start menu isn't there, but its manifest names a picture.
    icon.or_else(|| {
        let logo = package
            .extensions
            .iter()
            .find(|e| e.app == app)?
            .logo
            .as_str();
        let (identity, _) = package.full_name.split_once('_')?;
        // The picture is often there in several sizes only, with those in their names.
        let resource = format!("ms-resource://{identity}/Files/{}", logo.replace('\\', "/"));
        let found = resource_text(&format!("@{{{}?{resource}}}", package.full_name));
        [found.as_str(), logo].into_iter().find_map(|file| {
            let path = package.folder.join(file);
            (!file.is_empty() && path.is_file())
                .then(|| picture(&path.to_string_lossy(), &package.folder, size))?
        })
    })
}

/// The icon that a command names: a picture or, with a comma and a number, one in a program. Its
/// path can be from the package's folder.
fn picture(name: &str, folder: &Path, size: i32) -> Option<Picture> {
    let mut path = wide(&resource_text(name));
    let index = unsafe { PathParseIconLocationW(path.as_mut_ptr()) };
    let path = folder.join(from_wide(&path));
    let name = path.to_string_lossy();
    let mut icon: HICON = null_mut();
    let from = wide(&name);
    let found =
        unsafe { SHDefExtractIconW(from.as_ptr(), index, 0, &mut icon, null_mut(), size as u32) };
    if found != S_OK || icon.is_null() {
        return open_with::icon_of(&name, size, SIIGBF_RESIZETOFIT).map(Picture);
    }
    let (bitmap, bits) = crate::win::create_bitmap(size, size);
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, bitmap);
        DrawIconEx(dc, 0, 0, icon, size, size, 0, null_mut(), DI_NORMAL);
        GdiFlush();
        SelectObject(dc, old);
        DeleteDC(dc);
        DestroyIcon(icon);
        if !bits.is_null() {
            let pixels = std::slice::from_raw_parts_mut(bits, (size * size) as usize);
            // An old icon without alpha leaves it at none, which would hide it.
            if pixels.iter().all(|pixel| pixel >> 24 == 0) {
                for pixel in pixels.iter_mut().filter(|pixel| **pixel != 0) {
                    *pixel |= 0xFF00_0000;
                }
            }
        }
    }
    Some(Picture(bitmap))
}

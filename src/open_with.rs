//! Explorer's own "Open with" item for the right-click menu of files: the apps that can open
//! them, the Microsoft Store and "Choose another app".
//!
//! It comes from a menu extension that is part of Windows, the one Explorer uses, so its
//! texts, icons and apps are Explorer's too. Only that extension is loaded: asking for the
//! files' whole menu would load every program's into this process for good (see `quick.rs`).
//!
//! For some types, such as .log, it gives only a plain "Open with...", where Windows 11's own
//! menu, which other programs can't use, has a submenu. The submenu is made here for those.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, HBITMAP};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, STGM_READ,
};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{GUID, HRESULT, PWSTR, w};

use crate::dnd::{self, method, release, wide_path};
use crate::fs_model;

/// Registered as the "Open With" context menu handler of all files.
const CLSID_OPEN_WITH: GUID = GUID::from_u128(0x09799afb_ad67_11d1_abcd_00c04fc30936);
const IID_ISHELLEXTINIT: GUID = GUID::from_u128(0x000214e8_0000_0000_c000_000000000046);
/// It has the methods of IContextMenu and IContextMenu2 too.
const IID_ICONTEXTMENU3: GUID = GUID::from_u128(0xbcfce0a0_ec17_11d0_8d10_00a0c90f2719);

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_ISHELLLINKW: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_ISHELLITEMIMAGEFACTORY: GUID = GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);
const IID_IPERSISTFILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

/// The commands that the item and its submenu can use. The menu's own must be below these.
const FIRST: u32 = 1000;
const LAST: u32 = 1999;
/// Those of the submenu made here, which the extension isn't given: the apps, then the Store.
const FIRST_APP: u32 = 1900;
const STORE: u32 = LAST;
const STORE_APP: &str = "Microsoft.WindowsStore_8wekyb3d8bbwe!App";

/// A COM object, released when dropped.
struct Object(*mut c_void);

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

/// "Open with" for a file. Must be kept until the menu it is on is closed and its command, if
/// picked, has been run.
pub struct OpenWith {
    /// The extension.
    menu: Object,
    /// The file, as a data object.
    data: Object,
    /// Its extension, with the dot.
    extension: String,
    /// The submenu made here, if the extension gave none, the apps on it, and its icons, which
    /// are made when it opens.
    submenu: Cell<HMENU>,
    apps: RefCell<Vec<Object>>,
    icons: RefCell<Vec<HBITMAP>>,
    icon_size: i32,
}

impl Drop for OpenWith {
    fn drop(&mut self) {
        for &icon in self.icons.borrow().iter() {
            unsafe { DeleteObject(icon) };
        }
    }
}

impl OpenWith {
    /// None if Windows won't give it. For a shortcut to a file, it is for that file, as in
    /// Explorer: the extension has nothing for the shortcut itself.
    pub fn new(file: PathBuf, icon_size: i32) -> Option<OpenWith> {
        let is_shortcut = (file.extension()).is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        let (data, file) = if is_shortcut {
            shortcut_target(&file)?
        } else {
            (
                Object(dnd::data_object_for(std::slice::from_ref(&file))),
                file,
            )
        };
        if data.0.is_null() {
            return None;
        }
        unsafe {
            let mut menu = Object(null_mut());
            CoCreateInstance(
                &CLSID_OPEN_WITH,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ICONTEXTMENU3,
                &mut menu.0,
            );
            if menu.0.is_null() {
                return None;
            }
            let query: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = method(menu.0, 0);
            let mut init = Object(null_mut());
            query(menu.0, &IID_ISHELLEXTINIT, &mut init.0);
            if init.0.is_null() {
                return None;
            }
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
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            Some(OpenWith {
                menu,
                data,
                extension: fs_model::dotted_extension(&name).to_string(),
                submenu: Cell::new(null_mut()),
                apps: RefCell::new(Vec::new()),
                icons: RefCell::new(Vec::new()),
                icon_size,
            })
        }
    }

    /// The extension of the file, with the dot, or "" if it has none.
    pub fn extension(&self) -> &str {
        &self.extension
    }

    /// Puts the item at `position` of a menu. It adds none for a file that can't be opened
    /// with another app, such as a program.
    pub fn add_to(&self, menu: HMENU, position: u32) {
        unsafe {
            // IContextMenu::QueryContextMenu
            let add: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT =
                method(self.menu.0, 3);
            let before = GetMenuItemCount(menu);
            add(
                self.menu.0,
                menu,
                position,
                FIRST,
                FIRST_APP - 1,
                CMF_NORMAL,
            );
            if GetMenuItemCount(menu) == before + 1 && GetSubMenu(menu, position as i32).is_null() {
                self.add_submenu(menu, position);
            }
        }
    }

    /// Gives the extension's plain item a submenu, if Windows knows of apps for the file.
    fn add_submenu(&self, menu: HMENU, position: u32) {
        let apps = recommended_apps(&self.extension);
        // The extension's own command, which shows Windows' list of apps to choose from.
        let choose = unsafe { GetMenuItemID(menu, position as i32) };
        if apps.is_empty() || choose == u32::MAX {
            return;
        }
        unsafe {
            let submenu = CreatePopupMenu();
            for (command, app) in (FIRST_APP..STORE).zip(&apps) {
                // IAssocHandler::GetUIName. A & in it would underline a letter.
                let name = handler_text(app, 4).unwrap_or_default().replace('&', "&&");
                AppendMenuW(submenu, MF_STRING, command as usize, wide(&name).as_ptr());
            }
            AppendMenuW(submenu, MF_SEPARATOR, 0, null());
            let store = w!("&Search the Microsoft Store");
            AppendMenuW(submenu, MF_STRING, STORE as usize, store);
            let another = w!("&Choose another app");
            AppendMenuW(submenu, MF_STRING, choose as usize, another);
            let mut info: MENUITEMINFOW = std::mem::zeroed();
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_STRING | MIIM_SUBMENU;
            info.dwTypeData = w!("Open wit&h").cast_mut();
            info.hSubMenu = submenu;
            if SetMenuItemInfoW(menu, position, 1, &info) == 0 {
                DestroyMenu(submenu);
                return;
            }
            self.submenu.set(submenu);
        }
        *self.apps.borrow_mut() = apps;
    }

    /// Puts the icons on the submenu made here.
    fn add_icons(&self) {
        if !self.icons.borrow().is_empty() {
            return;
        }
        let mut icons = Vec::new();
        for (command, app) in (FIRST_APP..).zip(self.apps.borrow().iter()) {
            icons.push((command, app_icon(app, self.icon_size)));
        }
        let store = format!("shell:AppsFolder\\{STORE_APP}");
        // As an icon only, it would be a white one that hardly shows.
        icons.push((STORE, icon_of(&store, self.icon_size, SIIGBF_RESIZETOFIT)));
        for (command, icon) in icons {
            let Some(icon) = icon else { continue };
            unsafe {
                let mut info: MENUITEMINFOW = std::mem::zeroed();
                info.cbSize = size_of::<MENUITEMINFOW>() as u32;
                info.fMask = MIIM_BITMAP;
                info.hbmpItem = icon;
                SetMenuItemInfoW(self.submenu.get(), command, 0, &info);
            }
            self.icons.borrow_mut().push(icon);
        }
    }

    /// Handles a message that the menu sent its window: the extension fills the submenu when
    /// it opens, and draws its icons. Returns None if the message isn't for it.
    pub fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if !self.submenu.get().is_null() {
            if msg == WM_INITMENUPOPUP && wparam as HMENU == self.submenu.get() {
                self.add_icons();
                return Some(0);
            }
            return None;
        }
        unsafe {
            // IContextMenu3::HandleMenuMsg2
            let handle: unsafe extern "system" fn(
                *mut c_void,
                u32,
                WPARAM,
                LPARAM,
                *mut LRESULT,
            ) -> HRESULT = method(self.menu.0, 7);
            let mut result = 0;
            (handle(self.menu.0, msg, wparam, lparam, &mut result) == S_OK).then_some(result)
        }
    }

    /// Runs a command picked from the menu, if it is one of these. The menu must still exist.
    pub fn run(&self, owner: HWND, command: i32) {
        let command = command as u32;
        if !(FIRST..=LAST).contains(&command) {
            return;
        }
        if command == STORE {
            let page = format!("ms-windows-store://assoc/?FileExt={}", &self.extension[1..]);
            let page = wide(&page);
            unsafe {
                let open = w!("open");
                ShellExecuteW(owner, open, page.as_ptr(), null(), null(), SW_SHOWNORMAL)
            };
            return;
        }
        if command >= FIRST_APP {
            if let Some(app) = self.apps.borrow().get((command - FIRST_APP) as usize) {
                unsafe {
                    // IAssocHandler::Invoke
                    let invoke: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                        method(app.0, 8);
                    invoke(app.0, self.data.0);
                }
            }
            return;
        }
        let mut info: CMINVOKECOMMANDINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<CMINVOKECOMMANDINFO>() as u32;
        info.hwnd = owner;
        // A command's number, in place of its name.
        info.lpVerb = (command - FIRST) as usize as *const u8;
        info.nShow = SW_SHOWNORMAL;
        unsafe {
            // IContextMenu::InvokeCommand
            let invoke: unsafe extern "system" fn(
                *mut c_void,
                *const CMINVOKECOMMANDINFO,
            ) -> HRESULT = method(self.menu.0, 4);
            invoke(self.menu.0, &info);
        }
    }
}

/// The file that a shortcut leads to, as a data object and its path; None if it isn't a file. It goes by
/// what the shortcut has stored, without looking for the file: Windows would ask whether to
/// delete a shortcut whose file is gone, and wait for a network that can't be reached.
fn shortcut_target(shortcut: &Path) -> Option<(Object, PathBuf)> {
    let name = wide_path(shortcut);
    let mut data = Object(null_mut());
    unsafe {
        let mut link = Object(null_mut());
        CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELLLINKW,
            &mut link.0,
        );
        if link.0.is_null() {
            return None;
        }
        let query: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(link.0, 0);
        let mut file = Object(null_mut());
        query(link.0, &IID_IPERSISTFILE, &mut file.0);
        if file.0.is_null() {
            return None;
        }
        // IPersistFile::Load
        let load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT =
            method(file.0, 5);
        if load(file.0, name.as_ptr(), STGM_READ) < 0 {
            return None;
        }
        // IShellLinkW::GetPath, which finds none for a page of Settings, say.
        let get_path: unsafe extern "system" fn(
            *mut c_void,
            *mut u16,
            i32,
            *mut WIN32_FIND_DATAW,
            u32,
        ) -> HRESULT = method(link.0, 3);
        let mut path = [0u16; MAX_PATH as usize];
        let mut found: WIN32_FIND_DATAW = std::mem::zeroed();
        let result = get_path(link.0, path.as_mut_ptr(), MAX_PATH as i32, &mut found, 0);
        if result != S_OK || found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return None;
        }
        // IShellLinkW::GetIDList
        let get_id_list: unsafe extern "system" fn(*mut c_void, *mut *mut ITEMIDLIST) -> HRESULT =
            method(link.0, 4);
        let mut target: *mut ITEMIDLIST = null_mut();
        get_id_list(link.0, &mut target);
        if target.is_null() {
            return None;
        }
        let folder = ILClone(target);
        ILRemoveLastID(folder);
        let child = ILFindLastID(target) as *const ITEMIDLIST;
        SHCreateDataObject(
            folder,
            1,
            &child,
            null_mut(),
            &dnd::IID_IDATAOBJECT,
            &mut data.0,
        );
        // The data object keeps copies of the IDs.
        ILFree(folder);
        ILFree(target);
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        let path = PathBuf::from(String::from_utf16_lossy(&path[..len]));
        Some((data, path))
    }
}

/// What opens files of a type.
pub enum Opener {
    /// An app, by the names that the shell may have for it, best first.
    App(Vec<String>),
    /// Programs and scripts are run, and links lead elsewhere.
    Itself,
    None,
}

/// What opens files with an extension, given with its dot.
pub fn opener(extension: &str) -> Opener {
    // Windows opens links with a part of itself, whose icon would say nothing.
    let is_link = |link: &&str| extension.eq_ignore_ascii_case(link);
    if [".lnk", ".url", ".appref-ms"].iter().any(is_link) {
        return Opener::Itself;
    }
    let mut names = Vec::new();
    // Apps from the Store are known by their id, and others by their program.
    if let Some(id) = association(extension, ASSOCSTR_APPID) {
        names.push(format!("shell:AppsFolder\\{id}"));
    }
    if let Some(program) = association(extension, ASSOCSTR_EXECUTABLE) {
        if program.starts_with("%1") {
            return Opener::Itself;
        }
        names.push(program);
    }
    if names.is_empty() {
        Opener::None
    } else {
        Opener::App(names)
    }
}

/// The icon of an app from `opener`. The caller deletes it.
pub fn opener_icon(names: &[String], size: i32) -> Option<HBITMAP> {
    (names.iter()).find_map(|name| icon_of(name, size, SIIGBF_ICONONLY))
}

/// Something that Windows knows about the app that opens files with an extension, by default or
/// by the user's choice.
fn association(extension: &str, what: ASSOCSTR) -> Option<String> {
    if extension.is_empty() {
        return None;
    }
    // Without the flag, it would give the "How do you want to open this?" window.
    let flags = ASSOCF_INIT_IGNOREUNKNOWN;
    let mut text = [0u16; 1024];
    let mut len = text.len() as u32;
    let result = unsafe {
        AssocQueryStringW(
            flags,
            what,
            wide(extension).as_ptr(),
            null(),
            text.as_mut_ptr(),
            &mut len,
        )
    };
    let len = text.iter().position(|&c| c == 0)?;
    (result == S_OK && len > 0).then(|| String::from_utf16_lossy(&text[..len]))
}

/// The apps that Windows recommends for a type of file, as IAssocHandlers.
fn recommended_apps(extension: &str) -> Vec<Object> {
    let mut apps = Vec::new();
    if extension.is_empty() {
        return apps;
    }
    unsafe {
        let mut list = Object(null_mut());
        SHAssocEnumHandlers(
            wide(extension).as_ptr(),
            ASSOC_FILTER_RECOMMENDED,
            &mut list.0,
        );
        if list.0.is_null() {
            return apps;
        }
        // IEnumAssocHandlers::Next
        let next: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *mut *mut c_void,
            *mut u32,
        ) -> HRESULT = method(list.0, 3);
        loop {
            let mut app = Object(null_mut());
            let mut count = 0;
            if next(list.0, 1, &mut app.0, &mut count) != S_OK || app.0.is_null() {
                return apps;
            }
            apps.push(app);
        }
    }
}

/// One of the texts of an IAssocHandler, by the index of the method that gives it.
fn handler_text(app: &Object, index: usize) -> Option<String> {
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut PWSTR) -> HRESULT =
            method(app.0, index);
        let mut text: PWSTR = null_mut();
        if get(app.0, &mut text) < 0 || text.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        CoTaskMemFree(text.cast());
        Some(result)
    }
}

/// An app's icon. Its name is the path of its program or, for one from the Store, its id.
fn app_icon(app: &Object, size: i32) -> Option<HBITMAP> {
    // IAssocHandler::GetName
    let name = handler_text(app, 3)?;
    if name.contains('\\') {
        icon_of(&name, size, SIIGBF_ICONONLY)
    } else {
        icon_of(&format!("shell:AppsFolder\\{name}"), size, SIIGBF_ICONONLY)
    }
}

/// The icon of anything the shell has a name for. The caller deletes it.
fn icon_of(name: &str, size: i32, how: SIIGBF) -> Option<HBITMAP> {
    unsafe {
        let mut item = Object(null_mut());
        SHCreateItemFromParsingName(
            wide(name).as_ptr(),
            null_mut(),
            &IID_ISHELLITEMIMAGEFACTORY,
            &mut item.0,
        );
        if item.0.is_null() {
            return None;
        }
        // IShellItemImageFactory::GetImage
        let get_image: unsafe extern "system" fn(
            *mut c_void,
            SIZE,
            SIIGBF,
            *mut HBITMAP,
        ) -> HRESULT = method(item.0, 3);
        let mut icon: HBITMAP = null_mut();
        let square = SIZE { cx: size, cy: size };
        let made = get_image(item.0, square, how, &mut icon);
        if made < 0 || icon.is_null() {
            return None;
        }
        // Menus want the colours premultiplied, which these often aren't.
        let mut info: BITMAP = std::mem::zeroed();
        GetObjectW(icon, size_of::<BITMAP>() as i32, (&raw mut info).cast());
        if info.bmBitsPixel == 32 && !info.bmBits.is_null() {
            let count = (info.bmWidth * info.bmHeight.abs()) as usize;
            fs_model::premultiply(std::slice::from_raw_parts_mut(info.bmBits.cast(), count));
        }
        Some(icon)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

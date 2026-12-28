//! The letters that pick the items of the right-click menu, which File Explorer shows on grey
//! badges at the menu's edge when it is opened from the keyboard. Those that share a letter are
//! numbered, and picked by typing both.
//!
//! Windows would underline the letters, and go from one item to the next for a shared one. So this
//! sees what is typed before the menu does, and tells the menu what to pick in the answer to
//! `WM_MENUCHAR`. In submenus, Windows does it all.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::Rc;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_END, VK_TAB, VK_UP};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::com::wide;
use crate::fs_model::{self, TypedKey};
use crate::menu_row;

const CLASS: PCWSTR = w!("RsFileExplorerMenuKeys");

/// Explorer's grey. The letters are white.
const BADGE_COLOR: COLORREF = 0x0076_7676;
/// Sizes in pixels at 100%, as Explorer has them.
const BADGE_HEIGHT: f32 = 24.0;
const BADGE_PADDING: f32 = 4.0;

/// A character that nobody types and no item starts with. It is sent to the menu in place of what
/// was typed, so that Windows asks what to do with it.
const PICK: u16 = 0xE0F1;

struct Item {
    position: u32,
    /// Which of the row's buttons it is, if it is one.
    button: Option<usize>,
    /// The letter, and a number if others have it too.
    badge: String,
}

struct Keys {
    menu: HMENU,
    owner: HWND,
    by_keyboard: bool,
    font: HFONT,
    scale: f32,
    /// The menu's window, once it shows.
    window: Cell<HWND>,
    items: RefCell<Vec<Item>>,
    /// The letter that was typed, while the number isn't yet.
    typed: RefCell<String>,
    picked: Cell<usize>,
    /// Whether the keyboard is in a submenu.
    in_submenu: Cell<bool>,
    /// The window with the badges, and what is on it, in its own coordinates.
    badges: Cell<HWND>,
    drawn: RefCell<Vec<(RECT, Vec<u16>)>>,
}

thread_local! {
    /// Those of the menu that is open.
    static KEYS: RefCell<Option<Rc<Keys>>> = const { RefCell::new(None) };
}

fn keys() -> Option<Rc<Keys>> {
    KEYS.with_borrow(Clone::clone)
}

/// Opens a menu with `open`, and returns what that does.
pub fn track(
    menu: HMENU,
    by_keyboard: bool,
    font: HFONT,
    scale: f32,
    owner: HWND,
    open: impl FnOnce() -> i32,
) -> i32 {
    let keys = Rc::new(Keys {
        menu,
        owner,
        by_keyboard,
        font,
        scale,
        window: Cell::new(null_mut()),
        items: RefCell::default(),
        typed: RefCell::default(),
        picked: Cell::new(0),
        in_submenu: Cell::new(false),
        badges: Cell::new(null_mut()),
        drawn: RefCell::default(),
    });
    KEYS.set(Some(keys.clone()));
    let picked = unsafe {
        let thread = GetCurrentThreadId();
        let hook = SetWindowsHookExW(WH_MSGFILTER, Some(input_hook), null_mut(), thread);
        let picked = open();
        UnhookWindowsHookEx(hook);
        picked
    };
    keys.hide();
    KEYS.set(None);
    picked
}

/// Whether a menu has badges, so that Windows shouldn't underline the letters.
pub fn has_badges(menu: HMENU) -> bool {
    keys().is_some_and(|keys| keys.by_keyboard && keys.menu == menu)
}

/// Handles a message that the menu sent its window. Returns None if it isn't for this.
pub fn handle(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let keys = keys()?;
    match msg {
        // The menu shows, and waits for the user.
        WM_ENTERIDLE if wparam == MSGF_MENU as usize => {
            let window = lparam as HWND;
            if keys.window.get().is_null() {
                keys.window.set(window);
                keys.start();
            }
            let in_submenu = window != keys.window.get();
            keys.in_submenu.set(in_submenu);
            if in_submenu {
                keys.hide();
            }
            Some(0)
        }
        WM_MENUCHAR if (wparam & 0xFFFF) as u16 == PICK => {
            let items = keys.items.borrow();
            let item = items.get(keys.picked.get())?;
            if let Some(button) = item.button {
                menu_row::pick(button);
            }
            Some((MNC_EXECUTE << 16 | item.position) as LRESULT)
        }
        _ => None,
    }
}

impl Keys {
    fn px(&self, size: f32) -> i32 {
        (size * self.scale).round() as i32
    }

    /// Finds the letters, once Windows has put its own items on the menu.
    fn start(&self) {
        let row = menu_row::position();
        // The buttons are numbered first, wherever the row is.
        let mut items: Vec<(u32, Option<usize>, char)> = Vec::new();
        if let Some(position) = row {
            let buttons = menu_row::buttons().into_iter().enumerate();
            items.extend(buttons.map(|(index, (key, _))| (position, Some(index), key)));
        }
        for position in 0..unsafe { GetMenuItemCount(self.menu) }.max(0) as u32 {
            if row != Some(position)
                && let Some(key) = self.key_of(position)
            {
                items.push((position, None, key));
            }
        }
        let letters: Vec<char> = items.iter().map(|item| item.2).collect();
        let badges = fs_model::key_badges(&letters);
        *self.items.borrow_mut() = (items.into_iter().zip(badges))
            .map(|((position, button, _), badge)| Item {
                position,
                button,
                badge,
            })
            .collect();
        if self.by_keyboard {
            self.show();
            // Starts at the row of buttons, or at the first item if there is none. The 0 tells
            // this from a key that was pressed.
            let key = if row.is_some_and(|row| row > 0) {
                VK_UP
            } else {
                VK_DOWN
            };
            unsafe { PostMessageW(self.owner, WM_KEYDOWN, key as usize, 0) };
        }
    }

    /// The letter of an item that can be picked.
    fn key_of(&self, position: u32) -> Option<char> {
        let mut text = [0u16; 260];
        let mut info: MENUITEMINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MENUITEMINFOW>() as u32;
        info.fMask = MIIM_STRING | MIIM_STATE;
        info.dwTypeData = text.as_mut_ptr();
        info.cch = text.len() as u32;
        let found = unsafe { GetMenuItemInfoW(self.menu, position, 1, &mut info) } != 0;
        if !found || info.fState & MFS_GRAYED != 0 {
            return None;
        }
        let length = (info.cch as usize).min(text.len());
        fs_model::access_key(&String::from_utf16_lossy(&text[..length]))
    }

    /// Shows the badges, or with a letter typed, the numbers of those that have it.
    fn show(&self) {
        let mut menu: RECT = unsafe { std::mem::zeroed() };
        let mut monitor: MONITORINFO = unsafe { std::mem::zeroed() };
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        unsafe {
            let window = self.window.get();
            GetWindowRect(window, &mut menu);
            GetMonitorInfoW(
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            );
        }
        let screen = monitor.rcMonitor;
        let typed = self.typed.borrow().clone();
        let buttons = menu_row::buttons();
        let height = self.px(BADGE_HEIGHT);
        let mut badges = Vec::new();
        for item in self.items.borrow().iter() {
            let Some(text) = item.badge.strip_prefix(&typed) else {
                continue;
            };
            let text = wide(text);
            let width =
                crate::win::text_width(self.font, text.as_ptr()) + 2 * self.px(BADGE_PADDING);
            let (left, top) = match item.button.and_then(|index| buttons.get(index)) {
                // In the middle above the button, or else at the end of the item.
                Some((_, place)) => ((place.left + place.right - width) / 2, place.top - height),
                None => {
                    let mut place: RECT = unsafe { std::mem::zeroed() };
                    unsafe { GetMenuItemRect(null_mut(), self.menu, item.position, &mut place) };
                    // A menu taller than the screen doesn't show them all.
                    if place.top < menu.top || place.bottom > menu.bottom {
                        continue;
                    }
                    let top = (place.top + place.bottom - height) / 2;
                    (place.right - self.px(1.0), top)
                }
            };
            let left = left.min(screen.right - width);
            let top = top.max(screen.top);
            let place = RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            };
            badges.push((place, text));
        }
        self.draw(badges);
    }

    /// Shows a window that is cut to these badges, whose places are on the screen.
    fn draw(&self, mut badges: Vec<(RECT, Vec<u16>)>) {
        let Some(mut all) = badges.first().map(|badge| badge.0) else {
            self.hide();
            return;
        };
        for (place, _) in &badges {
            all.left = all.left.min(place.left);
            all.top = all.top.min(place.top);
            all.right = all.right.max(place.right);
            all.bottom = all.bottom.max(place.bottom);
        }
        unsafe {
            let shape = CreateRectRgn(0, 0, 0, 0);
            for (place, _) in &mut badges {
                OffsetRect(place, -all.left, -all.top);
                let one = CreateRectRgnIndirect(place);
                CombineRgn(shape, shape, one, RGN_OR);
                DeleteObject(one);
            }
            *self.drawn.borrow_mut() = badges;
            if self.badges.get().is_null() {
                self.badges.set(self.create_window());
            }
            let window = self.badges.get();
            // The window owns the region from here on.
            SetWindowRgn(window, shape, 0);
            // Above the menu, which is on top of other windows too.
            SetWindowPos(
                window,
                HWND_TOPMOST,
                all.left,
                all.top,
                all.right - all.left,
                all.bottom - all.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(window, null(), 0);
            UpdateWindow(window);
        }
    }

    unsafe fn create_window(&self) -> HWND {
        unsafe {
            let instance = GetModuleHandleW(null());
            let mut class: WNDCLASSW = std::mem::zeroed();
            class.lpfnWndProc = Some(badges_proc);
            class.hInstance = instance;
            class.lpszClassName = CLASS;
            RegisterClassW(&class); // fails harmlessly after the first time
            // The mouse goes through it, to the menu.
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                CLASS,
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                self.owner,
                null_mut(),
                instance,
                null(),
            );
            SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA);
            window
        }
    }

    fn hide(&self) {
        self.typed.borrow_mut().clear();
        let window = self.badges.replace(null_mut());
        if !window.is_null() {
            unsafe { DestroyWindow(window) };
        }
    }

    /// Whether the menu shouldn't get this message.
    fn takes_input(&self, msg: &MSG) -> bool {
        match msg.message {
            WM_KEYDOWN if msg.lParam != 0 => {
                let key = msg.wParam as u16;
                // Home, Left, Up and Right are between these two.
                if (VK_END..=VK_DOWN).contains(&key) || key == VK_TAB {
                    self.hide();
                }
                false
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                self.hide();
                false
            }
            WM_CHAR if !self.in_submenu.get() && !self.window.get().is_null() => {
                let code = msg.wParam as u16;
                match char::from_u32(u32::from(code)) {
                    Some(typed) if code != PICK && typed > ' ' => {
                        self.type_key(typed);
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn type_key(&self, typed: char) {
        let badges: Vec<String> = (self.items.borrow().iter())
            .map(|item| item.badge.clone())
            .collect();
        let before = self.typed.borrow().clone();
        match fs_model::typed_key(&badges, &before, typed) {
            TypedKey::Picks(index) => {
                self.picked.set(index);
                self.hide();
                unsafe { PostMessageW(self.owner, WM_CHAR, PICK as usize, 1) };
            }
            TypedKey::Starts(letter) => {
                *self.typed.borrow_mut() = letter;
                self.show();
            }
            TypedKey::Nothing => {}
        }
    }
}

/// Sees the keys before the open menu does.
unsafe extern "system" fn input_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == MSGF_MENU as i32
        && let Some(keys) = keys()
        && keys.takes_input(unsafe { &*(lparam as *const MSG) })
    {
        return 1;
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn badges_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(window, &mut ps);
                if let Some(keys) = keys() {
                    let brush = CreateSolidBrush(BADGE_COLOR);
                    let old_font = SelectObject(dc, keys.font);
                    SetBkMode(dc, TRANSPARENT as i32);
                    SetTextColor(dc, 0x00FF_FFFF);
                    for (place, text) in keys.drawn.borrow().iter() {
                        FillRect(dc, place, brush);
                        let mut place = *place;
                        let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
                        DrawTextW(dc, text.as_ptr(), -1, &mut place, format);
                    }
                    SelectObject(dc, old_font);
                    DeleteObject(brush);
                }
                EndPaint(window, &ps);
                0
            }
            _ => DefWindowProcW(window, msg, wparam, lparam),
        }
    }
}

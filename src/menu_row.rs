//! The row of buttons on the right-click menu (Cut, Copy, Paste, Rename, Share and Delete), as Windows
//! 11's Explorer has: at the end of the menu that is nearer to the mouse.
//!
//! Windows' menus have no such thing, so the row is one tall item, which this draws over with
//! the buttons. It isn't owner-drawn, as Windows then draws the whole menu in its old style.
//! Windows selects and picks the item as any other, and this keeps which of its buttons is meant.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::rc::Rc;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Accessibility::{
    CLSID_AccPropServices, NotifyWinEvent, PROPID_ACC_NAME,
};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_RETURN, VK_RIGHT};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{GUID, HRESULT, PCWSTR, w};

use crate::com::{self, from_wide_ptr, method, wide};
use crate::fs_model;
use crate::menu_keys;

const IID_IACCPROPSERVICES: GUID = GUID::from_u128(0x6e26e776_04f0_495d_80e4_3330352e3169);

/// Sizes in pixels at 100%.
const BUTTON_WIDTH: f32 = 56.0;
const PADDING: f32 = 6.0;
const LABEL_GAP: f32 = 4.0;
/// Under the labels. Less than above the icons, as Windows adds some, and so does the line under
/// the row, so that what is seen is in the middle.
const SPACE_BELOW: f32 = 2.0;
/// Above and below the bars between the buttons.
const BAR_MARGIN: f32 = 10.0;
/// What Windows adds to the height of an item's picture, how tall it makes the lines between the
/// items, and the edge of the menu. Measured on Windows 11.
const ITEM_SPACE: f32 = 6.0;
const LINE_HEIGHT: f32 = 9.0;
const MENU_EDGE: f32 = 3.0;

/// Characters that Windows doesn't take for the letter that picks the item, as it would a "C".
const BLANK: &str = "\u{A0}";

pub struct Button {
    pub command: i32,
    /// A character of the icon font.
    pub glyph: PCWSTR,
    pub label: PCWSTR,
    /// The letter that picks it, in lower case.
    pub key: u8,
}

/// How a row looks.
pub struct Style {
    pub scale: f32,
    pub icon_font: HFONT,
    pub icon_size: i32,
    /// How tall the pictures beside the menu's other items are.
    pub item_height: i32,
    pub icon_color: COLORREF,
    pub text_font: HFONT,
    pub text_height: i32,
}

struct Row {
    menu: HMENU,
    /// Whether the row is the menu's last item. Otherwise it is the first.
    at_bottom: bool,
    /// Its place among the items, counted from 0.
    position: u32,
    /// What Windows gives when the row is picked.
    command: i32,
    buttons: Vec<Button>,
    style: Style,
    /// The menu's window, once it has one.
    window: Cell<HWND>,
    /// Whether the row is the menu's selected item, and the button that is highlighted then.
    selected: Cell<bool>,
    hot: Cell<Option<usize>>,
    /// Whether the keyboard put it there, which shows as a box around the button.
    boxed: Cell<bool>,
    /// The button whose letter was typed, which picks it.
    typed: Cell<Option<usize>>,
    /// Whether screen readers are given a button's name for the row.
    announced: Cell<bool>,
}

thread_local! {
    /// The row on the menu that is open.
    static ROW: RefCell<Option<Rc<Row>>> = const { RefCell::new(None) };
}

fn row() -> Option<Rc<Row>> {
    ROW.with_borrow(Clone::clone)
}

/// Opens a menu with these buttons above or under its items, and returns the command picked, or 0.
/// `command` is a number for the row itself that nothing else on the menu has.
/// `by_keyboard` is whether the menu was asked for with the keyboard (see `menu_keys`).
pub fn track(
    menu: HMENU,
    command: i32,
    buttons: Vec<Button>,
    style: Style,
    place: POINT,
    owner: HWND,
    by_keyboard: bool,
) -> i32 {
    let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
    let (font, scale) = (style.text_font, style.scale);
    let open = |flags| {
        let open = || unsafe { TrackPopupMenu(menu, flags, place.x, place.y, 0, owner, null()) };
        menu_keys::track(menu, by_keyboard, font, scale, owner, open)
    };
    if buttons.is_empty() {
        return open(flags);
    }
    let (top, bottom) = screen_at(place);
    let (above, at_bottom) =
        fs_model::menu_direction(place.y, style.menu_height(menu), top, bottom);
    // Windows would go by all of the screen, with the taskbar.
    let flags = flags | if above { TPM_BOTTOMALIGN } else { TPM_TOPALIGN };
    let row = Rc::new(Row {
        menu,
        at_bottom,
        // After the line above it.
        position: if at_bottom { item_count(menu) + 1 } else { 0 },
        command,
        buttons,
        style,
        window: Cell::new(null_mut()),
        selected: Cell::new(false),
        hot: Cell::new(None),
        boxed: Cell::new(false),
        typed: Cell::new(None),
        announced: Cell::new(false),
    });
    let picture = row.add_to_menu();
    ROW.set(Some(row.clone()));
    let picked = unsafe {
        let thread = GetCurrentThreadId();
        let input = SetWindowsHookExW(WH_MSGFILTER, Some(input_hook), null_mut(), thread);
        let finder = SetWindowsHookExW(WH_CALLWNDPROC, Some(window_hook), null_mut(), thread);
        let picked = open(flags);
        UnhookWindowsHookEx(finder);
        UnhookWindowsHookEx(input);
        picked
    };
    // Windows may give another menu the same handle.
    row.forget_announced();
    ROW.set(None);
    unsafe { DeleteObject(picture) };
    if picked != command {
        return picked;
    }
    let picked = row.typed.get().or(row.hot.get());
    let hot = picked.and_then(|hot| row.buttons.get(hot));
    hot.map_or(0, |button| button.command)
}

/// Handles a message that the menu sent its window. Returns None if it isn't for the row.
pub fn handle(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let row = row().filter(|row| row.menu == lparam as HMENU)?;
    match msg {
        // Not sent when the mouse leaves the menu, so nothing is selected any more.
        WM_MENUSELECT => {
            let flags = (wparam >> 16) as u32;
            let selected =
                (wparam & 0xFFFF) as i32 == row.command && flags & (MF_POPUP | MF_SEPARATOR) == 0;
            let was_selected = row.selected.replace(selected);
            row.boxed.set(flags & MF_MOUSESELECT == 0);
            if !selected {
                row.forget_announced();
            } else if flags & MF_MOUSESELECT != 0 {
                row.hot.set(row.button_at(cursor()));
            } else if !was_selected {
                row.hot.set(Some(0));
                row.announce();
            }
            row.paint();
            Some(0)
        }
        _ => None,
    }
}

/// Where the row is among the items of the open menu, if there is one.
pub fn position() -> Option<u32> {
    row().map(|row| row.position)
}

/// The letters of the buttons, and where they are on the screen.
pub fn buttons() -> Vec<(char, RECT)> {
    let Some(row) = row() else {
        return Vec::new();
    };
    let place = row.place();
    (row.buttons.iter().enumerate())
        .map(|(index, button)| (char::from(button.key), row.button_rect(index, &place)))
        .collect()
}

/// Has the row stand for one of its buttons when Windows picks it next.
pub fn pick(button: usize) {
    if let Some(row) = row() {
        row.typed.set(Some(button));
    }
}

impl Style {
    fn px(&self, size: f32) -> i32 {
        (size * self.scale).round() as i32
    }

    /// How tall the picture beside the row's item is. Windows adds a little space to it.
    fn row_height(&self) -> i32 {
        self.icon_size
            + self.text_height
            + self.px(LABEL_GAP)
            + 2 * self.px(PADDING)
            + self.px(SPACE_BELOW)
    }

    /// About how tall a menu will be with the row added. Windows only says once it is open.
    fn menu_height(&self, menu: HMENU) -> i32 {
        let line = self.px(LINE_HEIGHT);
        let mut height = self.row_height() + self.px(ITEM_SPACE) + line + 2 * self.px(MENU_EDGE);
        for position in 0..item_count(menu) {
            let state = unsafe { GetMenuState(menu, position, MF_BYPOSITION) };
            // For an item with a submenu, the rest is how many items that has.
            height += if state & MF_POPUP == 0 && state & MF_SEPARATOR != 0 {
                line
            } else {
                self.item_height + self.px(ITEM_SPACE)
            };
        }
        height
    }
}

fn item_count(menu: HMENU) -> u32 {
    unsafe { GetMenuItemCount(menu) }.max(0) as u32
}

/// The top and bottom of the screen that a point is on, without the taskbar.
fn screen_at(point: POINT) -> (i32, i32) {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info) };
    (info.rcWork.top, info.rcWork.bottom)
}

impl Row {
    fn px(&self, size: f32) -> i32 {
        self.style.px(size)
    }

    /// Which part of the menu's window the row is to screen readers.
    fn child(&self) -> u32 {
        self.position + 1
    }

    /// Puts the item that the buttons are drawn over on the menu. Returns the picture
    /// that makes it as tall as them, which must outlive the menu's being open.
    fn add_to_menu(&self) -> HBITMAP {
        let labels: Vec<String> = (self.buttons.iter())
            .map(|button| unsafe { from_wide_ptr(button.label) })
            .collect();
        // Screen readers say the text, and it makes the menu wide enough.
        let mut text = format!("{BLANK}{}", labels.join(", "));
        let wanted = self.px(BUTTON_WIDTH) * self.buttons.len() as i32;
        let blank = self.text_width(BLANK).max(1);
        let missing = (wanted - self.text_width(&text)).max(0) / blank;
        text.push_str(&BLANK.repeat(missing as usize));

        // As wide as the other items' icons, or it would move their texts.
        let (picture, _) = crate::win::create_bitmap(self.style.icon_size, self.style.row_height());
        let text = wide(&text);
        unsafe {
            let mut info: MENUITEMINFOW = std::mem::zeroed();
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_ID | MIIM_STRING | MIIM_BITMAP;
            info.wID = self.command as u32;
            info.dwTypeData = text.as_ptr().cast_mut();
            info.hbmpItem = picture;
            // The line is under the row, or above it.
            let line = if self.at_bottom { self.position - 1 } else { 0 };
            InsertMenuW(self.menu, line, MF_BYPOSITION | MF_SEPARATOR, 0, null());
            InsertMenuItemW(self.menu, self.position, 1, &info);
        }
        picture
    }

    fn text_width(&self, text: &str) -> i32 {
        crate::win::text_width(self.style.text_font, wide(text).as_ptr())
    }

    /// Where the row is on the screen. Empty until the menu shows.
    fn place(&self) -> RECT {
        let mut place: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetMenuItemRect(null_mut(), self.menu, self.position, &mut place) };
        place
    }

    /// Where a button is in the row.
    fn button_rect(&self, index: usize, row: &RECT) -> RECT {
        let count = self.buttons.len() as i32;
        let width = self.px(BUTTON_WIDTH).min((row.right - row.left) / count);
        let left = row.left + width * index as i32;
        RECT {
            left,
            right: left + width,
            ..*row
        }
    }

    /// The button at a point on the screen.
    fn button_at(&self, point: POINT) -> Option<usize> {
        let row = self.place();
        (0..self.buttons.len())
            .find(|&index| unsafe { PtInRect(&self.button_rect(index, &row), point) } != 0)
    }

    fn set_hot(&self, hot: Option<usize>) {
        if self.hot.replace(hot) != hot {
            self.paint();
        }
    }

    /// Whether the menu shouldn't get this message.
    fn takes_input(&self, msg: &MSG) -> bool {
        if !self.selected.get() {
            return false;
        }
        match msg.message {
            WM_MOUSEMOVE => {
                // The menu notices by itself when the mouse leaves the row.
                if unsafe { PtInRect(&self.place(), msg.pt) } != 0 {
                    if self.boxed.replace(false) {
                        self.paint();
                    }
                    self.set_hot(self.button_at(msg.pt));
                }
                false
            }
            // A click beside the buttons does nothing, and doesn't close the menu.
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK
            | WM_RBUTTONDBLCLK => {
                let in_row = unsafe { PtInRect(&self.place(), msg.pt) } != 0;
                let button = self.button_at(msg.pt);
                if in_row {
                    self.set_hot(button);
                }
                in_row && button.is_none()
            }
            // Nor does Enter with the mouse there.
            WM_KEYDOWN if msg.wParam as u16 == VK_RETURN => self.hot.get().is_none(),
            WM_KEYDOWN if matches!(msg.wParam as u16, VK_LEFT | VK_RIGHT) => {
                let count = self.buttons.len();
                let next = match (self.hot.get(), msg.wParam as u16) {
                    (Some(hot), VK_RIGHT) => (hot + 1) % count,
                    (Some(hot), _) => (hot + count - 1) % count,
                    (None, VK_RIGHT) => 0,
                    (None, _) => count - 1,
                };
                self.boxed.set(true);
                self.set_hot(Some(next));
                self.announce();
                true
            }
            _ => false,
        }
    }

    /// Has screen readers say the button that the keyboard is on, in place of the whole row.
    fn announce(&self) {
        let window = self.window.get();
        let Some(button) = self.hot.get().and_then(|hot| self.buttons.get(hot)) else {
            return;
        };
        if window.is_null() {
            return;
        }
        if let Ok(names) = com::create(&CLSID_AccPropServices, &IID_IACCPROPSERVICES) {
            unsafe {
                // IAccPropServices::SetHmenuPropStr. A menu's items aren't known by its window.
                let set: unsafe extern "system" fn(
                    *mut c_void,
                    HMENU,
                    u32,
                    GUID,
                    PCWSTR,
                ) -> HRESULT = method(names.0, 13);
                set(
                    names.0,
                    self.menu,
                    self.child(),
                    PROPID_ACC_NAME,
                    button.label,
                );
            }
            self.announced.set(true);
        }
        unsafe {
            NotifyWinEvent(
                EVENT_OBJECT_FOCUS,
                window,
                OBJID_CLIENT,
                self.child() as i32,
            )
        };
    }

    /// Gives the row its own name again, after `announce`.
    fn forget_announced(&self) {
        if !self.announced.take() {
            return;
        }
        if let Ok(names) = com::create(&CLSID_AccPropServices, &IID_IACCPROPSERVICES) {
            unsafe {
                // IAccPropServices::ClearHmenuProps
                let clear: unsafe extern "system" fn(
                    *mut c_void,
                    HMENU,
                    u32,
                    *const GUID,
                    i32,
                ) -> HRESULT = method(names.0, 15);
                clear(names.0, self.menu, self.child(), &PROPID_ACC_NAME, 1);
            }
        }
    }

    /// Draws the row on the menu's window.
    fn paint(&self) {
        let window = self.window.get();
        if !window.is_null() {
            unsafe {
                let mut place = self.place();
                MapWindowPoints(null_mut(), window, (&raw mut place).cast(), 2);
                let dc = GetDC(window);
                self.paint_on(window, dc, place);
                ReleaseDC(window, dc);
            }
        }
    }

    /// Draws the picture of the row that a menu without a theme fades in with. Windows asks for it
    /// before the menu shows, when it can't tell yet where the items are, but the row is at an end.
    /// It doesn't have the menu drawn again afterwards.
    fn paint_first(&self, window: HWND, dc: HDC) {
        let mut place: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(window, &mut place) };
        let height = self.style.row_height() + self.px(ITEM_SPACE);
        if self.at_bottom {
            place.top = place.top.max(place.bottom - height);
        } else {
            place.bottom = place.bottom.min(height);
        }
        self.paint_on(window, dc, place);
    }

    /// Draws the row at a place in the menu's window.
    fn paint_on(&self, window: HWND, dc: HDC, place: RECT) {
        let mut client: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(window, &mut client) };
        let (width, height) = (place.right - place.left, place.bottom - place.top);
        // A menu taller than the screen can be scrolled, with an arrow over where the row was.
        if width <= 0 || height <= 0 || place.top < client.top || place.bottom > client.bottom {
            return;
        }
        unsafe {
            let memory = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, width, height);
            let old_bitmap = SelectObject(memory, bitmap);
            // There is none in a high contrast theme.
            let theme = OpenThemeData(null_mut(), w!("MENU"));
            let all = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            FillRect(memory, &all, GetSysColorBrush(COLOR_MENU));
            if theme != 0 {
                DrawThemeBackground(theme, memory, MENU_POPUPBACKGROUND, 0, &all, null());
            }
            SetBkMode(memory, TRANSPARENT as i32);
            let old_font = SelectObject(memory, self.style.text_font);
            for (index, button) in self.buttons.iter().enumerate() {
                let hot = self.selected.get() && self.hot.get() == Some(index);
                let rect = self.button_rect(index, &all);
                self.paint_button(memory, theme, button, rect, hot);
                if index > 0 {
                    // The bar between this button and the one before, in about the grey of the
                    // lines between the items.
                    let bar = RECT {
                        top: self.px(BAR_MARGIN),
                        right: rect.left + self.px(1.0).max(1),
                        bottom: height - self.px(BAR_MARGIN),
                        ..rect
                    };
                    let color = if theme != 0 {
                        COLOR_3DLIGHT
                    } else {
                        COLOR_MENUTEXT
                    };
                    FillRect(memory, &bar, GetSysColorBrush(color));
                }
            }
            if theme != 0 {
                CloseThemeData(theme);
            }
            BitBlt(
                dc, place.left, place.top, width, height, memory, 0, 0, SRCCOPY,
            );
            SelectObject(memory, old_font);
            SelectObject(memory, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(memory);
        }
    }

    unsafe fn paint_button(&self, dc: HDC, theme: HTHEME, button: &Button, rect: RECT, hot: bool) {
        let padding = self.px(PADDING);
        let format = DT_CENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP;
        unsafe {
            if hot {
                // Clear of the bars beside it.
                let back = RECT {
                    left: rect.left + self.px(3.0),
                    right: rect.right - self.px(2.0),
                    top: rect.top + padding / 2,
                    bottom: rect.bottom - padding / 2,
                };
                if theme != 0 && self.boxed.get() {
                    let color = GetSysColor(COLOR_MENUTEXT);
                    let pen = CreatePen(PS_INSIDEFRAME, self.px(2.0), color);
                    let old_pen = SelectObject(dc, pen);
                    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                    let round = self.px(8.0);
                    let RECT { left, top, .. } = back;
                    RoundRect(dc, left, top, back.right, back.bottom, round, round);
                    SelectObject(dc, old_brush);
                    SelectObject(dc, old_pen);
                    DeleteObject(pen);
                } else if theme != 0 {
                    DrawThemeBackground(theme, dc, MENU_POPUPITEM, MPI_HOT, &back, null());
                } else {
                    FillRect(dc, &back, GetSysColorBrush(COLOR_HIGHLIGHT));
                }
            }
            let (icon_color, text_color) = if hot && theme == 0 {
                let color = GetSysColor(COLOR_HIGHLIGHTTEXT);
                (color, color)
            } else {
                (self.style.icon_color, GetSysColor(COLOR_MENUTEXT))
            };
            // The line above the row takes more space than the edge of the menu.
            let above = 2 * padding - if self.at_bottom { self.px(1.0) } else { 0 };
            let mut icon = RECT {
                top: rect.top + above,
                bottom: rect.top + above + self.style.icon_size,
                ..rect
            };
            SelectObject(dc, self.style.icon_font);
            SetTextColor(dc, icon_color);
            DrawTextW(dc, button.glyph, -1, &mut icon, format | DT_VCENTER);
            let mut label = RECT {
                top: icon.bottom + self.px(LABEL_GAP),
                ..rect
            };
            SelectObject(dc, self.style.text_font);
            SetTextColor(dc, text_color);
            DrawTextW(dc, button.label, -1, &mut label, format);
        }
    }
}

fn cursor() -> POINT {
    let mut point = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut point) };
    point
}

/// Sees the mouse and the keys before the open menu does.
unsafe extern "system" fn input_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == MSGF_MENU as i32
        && let Some(row) = row()
        && row.takes_input(unsafe { &*(lparam as *const MSG) })
    {
        return 1;
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

/// Finds the menu's window by the messages it is sent before it shows. It can't be told by its
/// being made, as Windows keeps one to use again.
unsafe extern "system" fn window_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let sent = unsafe { &*(lparam as *const CWPSTRUCT) };
    if code == HC_ACTION as i32
        // The question below comes here too.
        && sent.message != MN_GETHMENU
        && let Some(row) = row()
        && row.window.get().is_null()
        && is_menu(sent.hwnd)
        && unsafe { SendMessageW(sent.hwnd, MN_GETHMENU, 0, 0) } == row.menu as LRESULT
    {
        row.window.set(sent.hwnd);
        unsafe { SetWindowSubclass(sent.hwnd, Some(menu_proc), 1, 0) };
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

pub fn is_menu(window: HWND) -> bool {
    let mut name = [0u16; 8];
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    name[..length.max(0) as usize] == *"#32768".encode_utf16().collect::<Vec<_>>()
}

/// Sent to a menu's window to have an item drawn, whenever it has to be: when the menu shows, or
/// fades in, and when the item is selected or not any more. Windows' headers don't have it, or
/// `DrawItem`. High contrast themes do without.
pub const WM_UAHDRAWMENUITEM: u32 = 0x92;

/// The start of what comes with that.
#[repr(C)]
pub struct DrawItem {
    pub item: DRAWITEMSTRUCT,
    pub menu: DrawMenu,
    pub position: i32,
}

#[repr(C)]
pub struct DrawMenu {
    pub menu: HMENU,
    dc: HDC,
    flags: u32,
}

/// The menu's window, which draws the buttons over the row's item.
unsafe extern "system" fn menu_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(window, msg, wparam, lparam) };
    match msg {
        WM_UAHDRAWMENUITEM => {
            let draw = unsafe { &*(lparam as *const DrawItem) };
            if let Some(row) = row()
                && draw.menu.menu == row.menu
                && draw.position == row.position as i32
            {
                if draw.item.itemState & (ODS_SELECTED | ODS_HOTLIGHT) == 0 {
                    row.selected.set(false);
                }
                row.paint_on(window, draw.item.hDC, draw.item.rcItem);
            }
        }
        WM_PAINT | WM_PRINTCLIENT => {
            if let Some(row) = row().filter(|row| row.window.get() == window) {
                match msg {
                    WM_PAINT => row.paint(),
                    _ => row.paint_first(window, wparam as HDC),
                }
            }
        }
        WM_NCDESTROY => unsafe {
            windows_sys::Win32::UI::Shell::RemoveWindowSubclass(window, Some(menu_proc), id);
        },
        _ => {}
    }
    result
}

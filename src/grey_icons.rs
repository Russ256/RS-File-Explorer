//! Keeps Windows from greying the icons of menu items that can't be picked: on some PCs it draws
//! those on a black block. They are grey already, so it is made to draw them as it does the
//! icons of other items. The app can't draw them itself (`HBMMENU_CALLBACK`), as Windows then
//! draws the whole menu in its old style.

use std::cell::Cell;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use crate::menu_row::{DrawItem, WM_UAHDRAWMENUITEM, is_menu};

/// From the start of an item, how much further than its picture's width the middle of the space
/// between the picture and the text is, at 100%. Measured on Windows 11 at 100% and 175%.
const BETWEEN: u32 = 10;

thread_local! {
    static HOOK: Cell<HHOOK> = const { Cell::new(null_mut()) };
}

/// Whether menus are drawn with a theme. In a high contrast one they aren't, and Windows greys
/// the icons after all.
pub fn shown() -> bool {
    unsafe {
        let theme = OpenThemeData(null_mut(), w!("MENU"));
        theme != 0 && CloseThemeData(theme) == S_OK
    }
}

/// Watches the menus that open, until `stop`.
pub fn start() {
    if HOOK.get().is_null() {
        let thread = unsafe { GetCurrentThreadId() };
        HOOK.set(unsafe { SetWindowsHookExW(WH_CALLWNDPROC, Some(hook), null_mut(), thread) });
    }
}

pub fn stop() {
    let hook = HOOK.replace(null_mut());
    if !hook.is_null() {
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

/// Finds the windows of menus as they are given their places, before they show.
unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let sent = unsafe { &*(lparam as *const CWPSTRUCT) };
    if code == HC_ACTION as i32 && sent.message == WM_WINDOWPOSCHANGING && is_menu(sent.hwnd) {
        // Does nothing if it was done before.
        unsafe { SetWindowSubclass(sent.hwnd, Some(menu_proc), 2, 0) };
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

/// How wide the picture beside an item is, if it has one that isn't Windows' own.
fn picture_width(menu: HMENU, position: u32) -> Option<i32> {
    unsafe {
        let mut info: MENUITEMINFOW = std::mem::zeroed();
        info.cbSize = size_of::<MENUITEMINFOW>() as u32;
        info.fMask = MIIM_BITMAP;
        let mut picture: BITMAP = std::mem::zeroed();
        let size = size_of::<BITMAP>() as i32;
        let found = GetMenuItemInfoW(menu, position, 1, &mut info) != 0
            && GetObjectW(info.hbmpItem, size, (&raw mut picture).cast()) != 0;
        found.then_some(picture.bmWidth)
    }
}

/// The window of a menu. An item that can't be picked is drawn in two goes: its text as such an
/// item, and its icon as another.
unsafe extern "system" fn menu_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let pass = || unsafe { DefSubclassProc(window, msg, wparam, lparam) };
    match msg {
        WM_UAHDRAWMENUITEM => {
            let draw = lparam as *mut DrawItem;
            let (state, dc, place, menu, position) = unsafe {
                let item = &(*draw).item;
                let menu = (*draw).menu.menu;
                (
                    item.itemState,
                    item.hDC,
                    item.rcItem,
                    menu,
                    (*draw).position,
                )
            };
            const GREY: u32 = ODS_GRAYED | ODS_DISABLED;
            if state & GREY == 0 || picture_width(menu, position as u32).is_none() {
                return pass();
            }
            // The texts come after the widest.
            let count = unsafe { GetMenuItemCount(menu) }.max(0) as u32;
            let widest = (0..count).filter_map(|position| picture_width(menu, position));
            let gap = BETWEEN * unsafe { GetDpiForWindow(window) } / 96;
            let middle = place.left + widest.max().unwrap_or(0) + gap as i32;
            unsafe {
                let saved = SaveDC(dc);
                ExcludeClipRect(dc, place.left, place.top, middle, place.bottom);
                let result = pass();
                RestoreDC(dc, saved);

                let saved = SaveDC(dc);
                IntersectClipRect(dc, place.left, place.top, middle, place.bottom);
                (*draw).item.itemState = state & !GREY;
                pass();
                (*draw).item.itemState = state;
                RestoreDC(dc, saved);
                result
            }
        }
        WM_NCDESTROY => {
            unsafe { RemoveWindowSubclass(window, Some(menu_proc), id) };
            pass()
        }
        _ => pass(),
    }
}

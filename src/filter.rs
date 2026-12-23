//! The list of choices that drops down from a column heading, to filter the contents pane.
//!
//! A small window of its own, holding a list with a tick box per choice and, for dates, a
//! calendar above it. It has to be, as
//! a menu would close at the first tick. It keeps no state: it tells its owner what is
//! ticked, and when to close it.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::fs_model::Days;

/// Posted to the owner when a choice is ticked or unticked: its index, and 1 or 0. Also
/// posted for those that are ticked to start with.
pub const WM_FILTER_TICKED: u32 = WM_APP + 6;
/// Posted to the owner, with the window, when it should be closed as something else was
/// clicked. (Escape and Enter are handled in the owner's message loop.)
pub const WM_FILTER_DONE: u32 = WM_APP + 7;

/// Posted to the owner when days are picked in the calendar: the first and the last. When
/// they are no longer picked, the first is after the last.
pub const WM_FILTER_DAYS: u32 = WM_APP + 8;

// The controls in the window.
const ID_CHOICES: i32 = 10;
const ID_CALENDAR: i32 = 11;
const ID_USE_DAYS: i32 = 12;

const CLASS: PCWSTR = w!("RsFileExplorerFilter");
/// At 100% scaling: the space above and below the choices, and the least width.
const PADDING: f32 = 4.0;
const MIN_WIDTH: f32 = 160.0;
/// More choices than this are scrolled through.
const MAX_ROWS: i32 = 16;

const TICKED: u32 = 2 << 12;
const UNTICKED: u32 = 1 << 12;

/// One of the choices to list.
pub struct Choice {
    /// Null-terminated.
    pub text: Vec<u16>,
    /// Its icon's index in the image list given to `open`.
    pub icon: i32,
    pub ticked: bool,
}

/// Opens the list under `heading`, a rectangle on the screen. `days` is given for a date column, which
/// gets a calendar, with the days picked in it. The image list is destroyed with the window. The owner destroys the window it returns.
pub fn open(
    owner: HWND,
    font: HFONT,
    scale: f32,
    heading: RECT,
    icons: HIMAGELIST,
    choices: &[Choice],
    days: Option<Option<Days>>,
) -> HWND {
    let px = |v: f32| (v * scale).round() as i32;
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.style = CS_DROPSHADOW;
        class.lpfnWndProc = Some(popup_proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        class.hbrBackground = GetSysColorBrush(COLOR_WINDOW);
        class.lpszClassName = CLASS;
        RegisterClassW(&class); // fails harmlessly after the first time

        let popup = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            null(),
            WS_POPUP | WS_BORDER,
            0,
            0,
            0,
            0,
            owner,
            null_mut(),
            instance,
            null(),
        );
        let calendar = days.map(|days| add_calendar(popup, font, days));

        // Sized to fit below. If it started small, it would get scroll bars, whose own size
        // would then keep them there.
        const LARGE: i32 = 4000;
        let list = CreateWindowExW(
            0,
            WC_LISTVIEWW,
            null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_NOCOLUMNHEADER | LVS_SINGLESEL,
            0,
            0,
            LARGE,
            LARGE,
            popup,
            ID_CHOICES as usize as HMENU,
            instance,
            null(),
        );
        SendMessageW(list, WM_SETFONT, font as usize, 0);
        SetWindowTheme(list, w!("Explorer"), null());
        let style = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            style as usize,
            style as isize,
        );

        SendMessageW(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, icons);

        let mut column: LVCOLUMNW = std::mem::zeroed();
        SendMessageW(list, LVM_INSERTCOLUMNW, 0, &mut column as *mut _ as isize);
        for (index, choice) in choices.iter().enumerate() {
            let mut item: LVITEMW = std::mem::zeroed();
            item.mask = LVIF_TEXT | LVIF_IMAGE;
            item.iItem = index as i32;
            item.iImage = choice.icon;
            item.pszText = choice.text.as_ptr() as *mut u16;
            SendMessageW(list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
            if choice.ticked {
                set_state(list, index, TICKED, LVIS_STATEIMAGEMASK);
            }
        }
        set_state(list, 0, LVIS_FOCUSED, LVIS_FOCUSED);

        // As wide as the longest choice, with room for the tick boxes and a scroll bar.
        SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE as isize);
        let text_w = SendMessageW(list, LVM_GETCOLUMNWIDTH, 0, 0) as i32;
        let rows = (choices.len() as i32).min(MAX_ROWS);
        let bar_w = if rows < choices.len() as i32 {
            GetSystemMetricsForDpi(SM_CXVSCROLL, (scale * 96.0).round() as u32)
        } else {
            0
        };
        let mut row: RECT = std::mem::zeroed();
        row.left = LVIR_BOUNDS as i32;
        SendMessageW(list, LVM_GETITEMRECT, 0, &mut row as *mut _ as isize);

        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(
            MonitorFromRect(&heading, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let work = monitor.rcWork;
        let pad = px(PADDING);
        let mut month: RECT = std::mem::zeroed();
        let mut use_days_h = 0;
        if let Some((_, calendar)) = calendar {
            SendMessageW(
                calendar,
                MCM_GETMINREQRECT,
                0,
                &mut month as *mut _ as isize,
            );
            use_days_h = row.bottom - row.top + pad;
        }
        let column_w = (text_w + px(12.0))
            .max(px(MIN_WIDTH))
            .max(month.right + 2 * pad);
        let w = (column_w + bar_w).min(work.right - work.left - 2);
        let h = rows * (row.bottom - row.top);
        let list_y = pad + use_days_h + month.bottom;
        // One more pixel all round for the border.
        let (outer_w, outer_h) = (w + 2, list_y + h + pad + 2);
        // Narrowed first: a column as wide as the list would bring up a scroll bar.
        let column_w = w - bar_w - px(4.0);
        SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, column_w as isize);
        MoveWindow(list, 0, list_y, w, h, 0);
        if let Some((use_days, calendar)) = calendar {
            MoveWindow(use_days, pad, pad, w - 2 * pad, use_days_h - pad, 0);
            let x = (w - month.right) / 2;
            MoveWindow(calendar, x, pad + use_days_h, month.right, month.bottom, 0);
        }
        SetWindowPos(
            popup,
            null_mut(),
            heading.left.min(work.right - outer_w).max(work.left),
            heading.bottom.min(work.bottom - outer_h).max(work.top),
            outer_w,
            outer_h,
            SWP_NOZORDER | SWP_SHOWWINDOW,
        );
        SetFocus(list);
        // The window this belongs to still looks active, as with a menu.
        SendMessageW(owner, WM_NCACTIVATE, 1, 0);
        popup
    }
}

/// Adds the calendar, and the box above it that is ticked while it is being used.
unsafe fn add_calendar(popup: HWND, font: HFONT, days: Option<Days>) -> (HWND, HWND) {
    let add = |class, text, style, id: i32| unsafe {
        let control = CreateWindowExW(
            0,
            class,
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
            0,
            0,
            0,
            0,
            popup,
            id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(control, WM_SETFONT, font as usize, 0);
        control
    };
    let use_days = add(
        w!("BUTTON"),
        w!("Select a &date or date range:"),
        BS_AUTOCHECKBOX as u32,
        ID_USE_DAYS,
    );
    let style = MCS_MULTISELECT | MCS_NOTODAY;
    let calendar = add(MONTHCAL_CLASSW, null(), style, ID_CALENDAR);
    unsafe {
        // It allows a week at most unless told otherwise.
        SendMessageW(calendar, MCM_SETMAXSELCOUNT, i32::MAX as usize, 0);
        if let Some((first, last)) = days {
            let range = [date_of(first), date_of(last)];
            SendMessageW(calendar, MCM_SETSELRANGE, 0, range.as_ptr() as isize);
            SendMessageW(use_days, BM_SETCHECK, BST_CHECKED as usize, 0);
        }
    }
    (use_days, calendar)
}

/// The day of a date, counted from 1 January 1601.
pub fn day_of(date: &SYSTEMTIME) -> Option<i64> {
    let mut ft: FILETIME = unsafe { std::mem::zeroed() };
    if unsafe { SystemTimeToFileTime(date, &mut ft) } == 0 {
        return None;
    }
    let ticks = u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime);
    Some((ticks / TICKS_PER_DAY) as i64)
}

fn date_of(day: i64) -> SYSTEMTIME {
    let ticks = day as u64 * TICKS_PER_DAY;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut date: SYSTEMTIME = std::mem::zeroed();
        FileTimeToSystemTime(&ft, &mut date);
        date
    }
}

const TICKS_PER_DAY: u64 = 864_000_000_000;

fn set_state(list: HWND, index: usize, state: u32, mask: u32) {
    let mut item: LVITEMW = unsafe { std::mem::zeroed() };
    item.state = state;
    item.stateMask = mask;
    unsafe { SendMessageW(list, LVM_SETITEMSTATE, index, &item as *const _ as isize) };
}

unsafe extern "system" fn popup_proc(
    popup: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let owner = GetWindow(popup, GW_OWNER);
        // Tells the owner the first and last day picked in the calendar.
        let post_days = |[first, last]: [SYSTEMTIME; 2]| {
            // Only the date counts: the calendar can leave anything in the time.
            let day = |date| {
                day_of(&SYSTEMTIME {
                    wHour: 0,
                    wMinute: 0,
                    wSecond: 0,
                    wMilliseconds: 0,
                    ..date
                })
            };
            if let (Some(first), Some(last)) = (day(first), day(last)) {
                PostMessageW(owner, WM_FILTER_DAYS, first as usize, last as isize);
            }
        };
        match msg {
            WM_COMMAND if (wparam & 0xFFFF) as i32 == ID_USE_DAYS => {
                if IsDlgButtonChecked(popup, ID_USE_DAYS) == BST_CHECKED {
                    let mut range: [SYSTEMTIME; 2] = std::mem::zeroed();
                    let calendar = GetDlgItem(popup, ID_CALENDAR);
                    let to = range.as_mut_ptr() as isize;
                    SendMessageW(calendar, MCM_GETSELRANGE, 0, to);
                    post_days(range);
                } else {
                    PostMessageW(owner, WM_FILTER_DAYS, 1, 0);
                }
                return 0;
            }
            // The tick box above the calendar is on white, like the rest.
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                SetBkColor(wparam as HDC, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as isize;
            }
            WM_ACTIVATE if (wparam & 0xFFFF) as u32 == WA_INACTIVE => {
                if lparam as HWND != owner {
                    SendMessageW(owner, WM_NCACTIVATE, 0, 0);
                }
                PostMessageW(owner, WM_FILTER_DONE, popup as usize, 0);
                return 0;
            }
            WM_NOTIFY => {
                let hdr = &*(lparam as *const NMHDR);
                match hdr.code {
                    LVN_ITEMCHANGED => {
                        let change = &*(lparam as *const NMLISTVIEW);
                        let was = change.uOldState & LVIS_STATEIMAGEMASK;
                        let now = change.uNewState & LVIS_STATEIMAGEMASK;
                        // An item starts with no tick box at all.
                        if change.iItem >= 0 && was != 0 && now != 0 && was != now {
                            let ticked = (now == TICKED) as isize;
                            PostMessageW(owner, WM_FILTER_TICKED, change.iItem as usize, ticked);
                        }
                    }
                    // The box itself is ticked by the list; the rest of the row works too.
                    NM_CLICK | NM_DBLCLK => {
                        let mut hit: LVHITTESTINFO = std::mem::zeroed();
                        hit.pt = (*(lparam as *const NMITEMACTIVATE)).ptAction;
                        let index =
                            SendMessageW(hdr.hwndFrom, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
                        if index >= 0 && hit.flags & LVHT_ONITEM != LVHT_ONITEMSTATEICON {
                            let state = SendMessageW(
                                hdr.hwndFrom,
                                LVM_GETITEMSTATE,
                                index as usize,
                                LVIS_STATEIMAGEMASK as isize,
                            ) as u32;
                            let state = if state == TICKED { UNTICKED } else { TICKED };
                            set_state(hdr.hwndFrom, index as usize, state, LVIS_STATEIMAGEMASK);
                        }
                    }
                    // Days were picked, which also ticks the box.
                    MCN_SELECT => {
                        let picked = &*(lparam as *const NMSELCHANGE);
                        CheckDlgButton(popup, ID_USE_DAYS, BST_CHECKED);
                        post_days([picked.stSelStart, picked.stSelEnd]);
                    }
                    _ => {}
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(popup, msg, wparam, lparam)
    }
}

/// Any part of an item.
const LVHT_ONITEM: u32 = LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON;

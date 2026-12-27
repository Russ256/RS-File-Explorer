//! The Choose Details dialog: which columns the contents pane has, in what order and how wide,
//! as File Explorer's. Its layout is in build.rs. What can be done with the columns is decided by
//! `fs_model::ColumnChoice`.

use std::cell::{Cell, RefCell};

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::PCWSTR;

use crate::com::wide;
use crate::fs_model::{Column, ColumnChoice, Columns, Widths};
use crate::options::DWLP_USER;

// These match the dialog's layout in build.rs.
const DIALOG: PCWSTR = 5 as PCWSTR;
const LIST: i32 = 200;
const MOVE_UP: i32 = 201;
const MOVE_DOWN: i32 = 202;
const SHOW: i32 = 203;
const HIDE: i32 = 204;
const WIDTH: i32 = 205;

/// The state of a row whose box is ticked. One lower is that of one that isn't.
const TICKED: u32 = 2 << 12;

struct Dialog {
    choice: RefCell<ColumnChoice>,
    widths: Cell<Widths>,
    scale: f32,
    /// Set while the app itself changes the controls, which tell of it as if the user had.
    filling: Cell<bool>,
}

/// Shows the dialog over `owner` until it is closed. Returns what was picked, or None if it was
/// cancelled. `choices` are the columns that can be shown, and `scale` turns widths into pixels.
pub fn choose(
    owner: HWND,
    columns: Columns,
    choices: &[Column],
    widths: Widths,
    scale: f32,
) -> Option<(Columns, Widths)> {
    let dialog = Dialog {
        choice: RefCell::new(ColumnChoice::new(columns, choices)),
        widths: Cell::new(widths),
        scale,
        filling: Cell::new(false),
    };
    let picked = unsafe {
        let app = GetModuleHandleW(std::ptr::null());
        let state = &dialog as *const Dialog as isize;
        DialogBoxParamW(app, DIALOG, owner, Some(dialog_proc), state)
    };
    (picked == IDOK as isize).then(|| (dialog.choice.borrow().columns(), dialog.widths.get()))
}

impl Dialog {
    /// Makes the changes to the controls without hearing of them.
    fn fill(&self, change: impl FnOnce()) {
        let before = self.filling.replace(true);
        change();
        self.filling.set(before);
    }

    /// Puts the columns in the list again, in their order, with one selected.
    fn fill_list(&self, window: HWND, selected: usize) {
        let list = unsafe { GetDlgItem(window, LIST) };
        self.fill(|| unsafe {
            SendMessageW(list, LVM_DELETEALLITEMS, 0, 0);
            for (index, &(column, shown)) in self.choice.borrow().rows().iter().enumerate() {
                let mut text = wide(column.title());
                let mut item: LVITEMW = std::mem::zeroed();
                item.mask = LVIF_TEXT;
                item.iItem = index as i32;
                item.pszText = text.as_mut_ptr();
                SendMessageW(list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
                // Only taken once the item is there.
                set_state(list, index, box_state(shown), LVIS_STATEIMAGEMASK);
            }
            let state = LVIS_SELECTED | LVIS_FOCUSED;
            set_state(list, selected, state, state);
            SendMessageW(list, LVM_ENSUREVISIBLE, selected, 0);
        });
        self.show_row(window);
    }

    /// The row that is selected.
    fn selected(&self, window: HWND) -> Option<usize> {
        let which = LVNI_SELECTED as isize;
        let row = unsafe { SendDlgItemMessageW(window, LIST, LVM_GETNEXTITEM, usize::MAX, which) };
        usize::try_from(row).ok()
    }

    /// Makes the buttons and the width match the row that is selected.
    fn show_row(&self, window: HWND) {
        let row = self.selected(window);
        let choice = self.choice.borrow();
        let on = |can: &dyn Fn(usize) -> bool| row.is_some_and(can);
        let shown = |row: usize| choice.rows()[row].1;
        let buttons = [
            (MOVE_UP, on(&|row| choice.can_move(row, true))),
            (MOVE_DOWN, on(&|row| choice.can_move(row, false))),
            (SHOW, on(&|row| !shown(row))),
            (HIDE, on(&|row| shown(row) && choice.can_hide(row))),
        ];
        unsafe {
            for (id, enabled) in buttons {
                let button = GetDlgItem(window, id);
                // One that is greyed keeps the keyboard, and then no key does anything.
                if !enabled && GetFocus() == button {
                    SetFocus(GetDlgItem(window, LIST));
                }
                EnableWindow(button, enabled as i32);
            }
            EnableWindow(GetDlgItem(window, WIDTH), row.is_some() as i32);
        }
        if let Some(row) = row {
            let width = self.widths.get().pixels(choice.rows()[row].0, self.scale);
            self.fill(|| unsafe {
                SetDlgItemInt(window, WIDTH, width as u32, 0);
            });
        }
    }

    /// Takes over what was typed as the width of the selected column.
    fn width_typed(&self, window: HWND) {
        let Some(row) = self.selected(window) else {
            return;
        };
        let column = self.choice.borrow().rows()[row].0;
        let width = unsafe { GetDlgItemInt(window, WIDTH, std::ptr::null_mut(), 0) };
        let mut widths = self.widths.get();
        // Nothing, or 0, leaves it as it was.
        widths.set_pixels(column, width.min(i32::MAX as u32) as i32, self.scale);
        self.widths.set(widths);
    }

    fn button(&self, window: HWND, id: i32) {
        let Some(row) = self.selected(window) else {
            return;
        };
        match id {
            MOVE_UP | MOVE_DOWN => {
                let moved = self.choice.borrow_mut().move_row(row, id == MOVE_UP);
                self.fill_list(window, moved);
            }
            _ => {
                self.choice.borrow_mut().set_shown(row, id == SHOW);
                let shown = self.choice.borrow().rows()[row].1;
                let list = unsafe { GetDlgItem(window, LIST) };
                self.fill(|| set_state(list, row, box_state(shown), LVIS_STATEIMAGEMASK));
                self.show_row(window);
            }
        }
    }

    /// Something changed in the list, or is about to. Returns whether to refuse it.
    fn list_changed(&self, window: HWND, change: &NMLISTVIEW) -> bool {
        let Ok(row) = usize::try_from(change.iItem) else {
            return false;
        };
        let state = change.uNewState & LVIS_STATEIMAGEMASK;
        let ticked = state != 0 && change.uOldState & LVIS_STATEIMAGEMASK != state;
        if self.filling.get() || change.uChanged & LVIF_STATE == 0 {
            return false;
        }
        if change.hdr.code == LVN_ITEMCHANGING {
            return ticked && state != TICKED && !self.choice.borrow().can_hide(row);
        }
        if ticked {
            self.choice.borrow_mut().set_shown(row, state == TICKED);
        }
        self.show_row(window);
        false
    }
}

fn box_state(ticked: bool) -> u32 {
    if ticked { TICKED } else { 1 << 12 }
}

fn set_state(list: HWND, row: usize, state: u32, mask: u32) {
    let mut item: LVITEMW = unsafe { std::mem::zeroed() };
    item.state = state;
    item.stateMask = mask;
    unsafe { SendMessageW(list, LVM_SETITEMSTATE, row, &item as *const _ as isize) };
}

unsafe extern "system" fn dialog_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(window, DWLP_USER, lparam);
            let list = GetDlgItem(window, LIST);
            let style = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
            SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, style as isize);
            let mut area: RECT = std::mem::zeroed();
            GetClientRect(list, &mut area);
            let mut column: LVCOLUMNW = std::mem::zeroed();
            column.mask = LVCF_WIDTH;
            column.cx = area.right - GetSystemMetrics(SM_CXVSCROLL);
            SendMessageW(list, LVM_INSERTCOLUMNW, 0, &column as *const _ as isize);
            // More digits than any width needs could be more than a number can hold.
            SendDlgItemMessageW(window, WIDTH, EM_SETLIMITTEXT, 4, 0);
            let dialog = &*(lparam as *const Dialog);
            dialog.fill_list(window, 0);
            return 1;
        }
        // Some messages come before that one.
        let state = GetWindowLongPtrW(window, DWLP_USER) as *const Dialog;
        let Some(dialog) = state.as_ref() else {
            return 0;
        };
        match msg {
            WM_COMMAND => {
                let (id, code) = ((wparam & 0xFFFF) as i32, (wparam >> 16) as u32);
                match id {
                    IDOK | IDCANCEL => {
                        EndDialog(window, id as isize);
                    }
                    WIDTH if code == EN_CHANGE && !dialog.filling.get() => {
                        dialog.width_typed(window)
                    }
                    MOVE_UP..=HIDE if code == BN_CLICKED => dialog.button(window, id),
                    _ => return 0,
                }
                1
            }
            WM_NOTIFY => {
                let header = &*(lparam as *const NMHDR);
                if !matches!(header.code, LVN_ITEMCHANGING | LVN_ITEMCHANGED) {
                    return 0;
                }
                let refuse = dialog.list_changed(window, &*(lparam as *const NMLISTVIEW));
                SetWindowLongPtrW(window, DWLP_MSGRESULT as i32, refuse as isize);
                1
            }
            _ => 0,
        }
    }
}

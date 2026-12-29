//! Groups in the contents list, with a heading above each, as in Explorer.
//!
//! The list control only has documented support for groups when it holds its own items, and
//! ours is virtual. Explorer's is too, and gets its groups through two interfaces of the
//! control that are in no header file: IListView, which the control hands out, and
//! IOwnerDataCallback, which we implement so that it can ask which items are in a group.
//! The control has no groups in its list view. There the window lays them out itself, in
//! columns (`fs_model::GroupColumns`), and draws their headings: the control is then in its
//! small icons view, without groups, and asks the same IOwnerDataCallback where each item is.
//! If the control doesn't have the interfaces, the items are still in the order of their groups.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ops::Range;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongPtrW, SendMessageW, SetWindowLongPtrW,
};
use windows_sys::core::{GUID, HRESULT};

use crate::com::{IID_IUNKNOWN, method, same_guid, wide};
use crate::fs_model::{GroupColumns, GroupRun};

/// Asks the list control for one of its interfaces.
const LVM_QUERYINTERFACE: u32 = LVM_FIRST + 189;
const IID_ILISTVIEW: GUID = GUID::from_u128(0xe5b16af2_3990_4681_a609_1f060cd14269);
const IID_IOWNERDATACALLBACK: GUID = GUID::from_u128(0x44c09d56_8d3b_419d_a462_7b956b105b47);
// Places in IListView's vtable.
const ENSURE_ITEM_VISIBLE: usize = 48;
const SET_OWNER_DATA_CALLBACK: usize = 112;
/// How far above the highest item the control scrolls to, in pixels.
const TOP_MARGIN: i32 = 2;

/// The groups of a list. A group's id in the control is its index in `Callback::runs`.
pub struct Groups {
    list: HWND,
    /// The control's IListView, or null if it has none. Kept until the app exits.
    view: Cell<*mut c_void>,
    callback: &'static Callback,
    /// Whether the groups are in columns that the window lays out.
    in_columns: Cell<bool>,
}

impl Groups {
    pub fn new(list: HWND) -> Groups {
        // The control holds on to it, and is there until the app exits.
        let callback: &'static Callback = Box::leak(Box::new(Callback {
            vtable: &CALLBACK_VTABLE,
            runs: RefCell::new(Vec::new()),
            columns: RefCell::new(None),
            lifts: Cell::new(0),
        }));
        let mut view: *mut c_void = null_mut();
        unsafe {
            SendMessageW(
                list,
                LVM_QUERYINTERFACE,
                &IID_ILISTVIEW as *const _ as usize,
                &mut view as *mut _ as isize,
            );
            if !view.is_null() {
                let set: unsafe extern "system" fn(*mut c_void, *const Callback) -> HRESULT =
                    method(view, SET_OWNER_DATA_CALLBACK);
                if set(view, callback) < 0 {
                    view = null_mut();
                }
            }
        }
        Groups {
            list,
            view: Cell::new(view),
            callback,
            in_columns: Cell::new(false),
        }
    }

    /// Whether the list has groups now.
    pub fn any(&self) -> bool {
        !self.callback.runs.borrow().is_empty()
    }

    /// Whether the control is showing the list's groups itself.
    pub fn shown(&self) -> bool {
        self.any() && !self.in_columns()
    }

    /// Whether the groups are in columns that the window lays out.
    pub fn in_columns(&self) -> bool {
        self.in_columns.get()
    }

    /// Starts or stops having the groups in columns, and returns whether they are, as the
    /// control may not be able to. The control's view must be set afterwards.
    pub fn use_columns(&self, wanted: bool) -> bool {
        let wanted = wanted && !self.view.get().is_null();
        if self.in_columns.replace(wanted) != wanted {
            if !wanted {
                self.callback.columns.replace(None);
            }
            self.send(LVM_ENABLEGROUPVIEW, self.shown() as usize, 0);
        }
        wanted
    }

    /// Starts telling the control that the items in columns are where they would be without
    /// headings above them and space on the left, or stops. When it works out how far it can
    /// scroll, it scrolls to the highest and leftmost items, and would leave the headings out
    /// of sight for good.
    pub fn lift(&self, start: bool) {
        let lifts = &self.callback.lifts;
        // These can be inside one another, as when a scroll bar comes and changes the size.
        lifts.set(if start {
            lifts.get() + 1
        } else {
            lifts.get() - 1
        });
    }

    /// Sets how many times `lift` was started and not stopped, and returns how many it was.
    pub fn set_lifts(&self, lifts: u32) -> u32 {
        self.callback.lifts.replace(lifts)
    }

    /// Tells the control how many items there are.
    pub fn set_count(&self, count: usize, flags: u32) {
        self.lift(true);
        self.send(LVM_SETITEMCOUNT, count, flags as isize);
        self.lift(false);
    }

    /// Puts the items, of which there are `count`, where `columns` has them. If not `moved`,
    /// only if that is somewhere else than before.
    pub fn arrange(&self, columns: GroupColumns, count: usize, moved: bool) {
        let same = self.callback.columns.borrow().as_ref() == Some(&columns);
        if same && !moved {
            return;
        }
        self.callback.columns.replace(Some(columns));
        // It asks for the places only once an item was put somewhere by hand, and not at all
        // while it arranges them itself.
        unsafe {
            let style = GetWindowLongPtrW(self.list, GWL_STYLE);
            if style & LVS_AUTOARRANGE as isize != 0 {
                SetWindowLongPtrW(self.list, GWL_STYLE, style & !(LVS_AUTOARRANGE as isize));
            }
        }
        let left = self.scrolled();
        self.lift(true);
        // The last too, so that it knows how far the items go.
        let first = (count > 0).then_some(0);
        for index in count.checked_sub(1).into_iter().chain(first) {
            let (x, y) = self.callback.place(index as i32).unwrap_or_default();
            let place = POINT { x, y };
            self.send(LVM_SETITEMPOSITION32, index, &place as *const _ as isize);
        }
        // Only this makes it work out again how far it can scroll.
        self.set_count(count, LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL);
        self.lift(false);
        // That can scroll to the end.
        self.scroll_across(left);
        unsafe { InvalidateRect(self.list, null(), 1) };
    }

    /// The headings of the groups in columns, and where they are in the list now.
    pub fn column_headings(&self) -> Vec<(String, RECT)> {
        let origin = self.origin();
        let runs = self.callback.runs.borrow();
        let columns = self.callback.columns.borrow();
        let Some(columns) = columns.as_ref() else {
            return Vec::new();
        };
        let place = |(left, right)| RECT {
            left: left - origin.x,
            top: -origin.y,
            right: right - origin.x,
            bottom: columns.top() - origin.y,
        };
        let labels = runs.iter().map(|run| run.label.clone());
        labels.zip(columns.spans().map(place)).collect()
    }

    /// The items of the group whose heading is at a point in the list, when the groups are in
    /// columns.
    pub fn under_column_heading(&self, x: i32, y: i32) -> Option<Range<usize>> {
        let origin = self.origin();
        let columns = self.callback.columns.borrow();
        let group = columns.as_ref()?.heading_at(x + origin.x, y + origin.y)?;
        let runs = self.callback.runs.borrow();
        runs.get(group).map(|run| run.start..run.end())
    }

    /// How far the list is scrolled to the right, in the views with icons.
    pub fn scrolled(&self) -> i32 {
        self.origin().x
    }

    /// Scrolls the list to be that far to the right, or as near as it can be.
    pub fn scroll_across(&self, left: i32) {
        // The control says this while its size changes and it hasn't worked out where it is.
        // Scrolling from there takes it to the end, so it takes a second go.
        const UNKNOWN: i32 = i32::MAX;
        for _ in 0..2 {
            let distance = left.wrapping_sub(self.scrolled());
            if left == UNKNOWN || distance == 0 {
                return;
            }
            self.send(LVM_SCROLL, distance as usize, 0);
        }
    }

    /// How far the list is scrolled, in the views with icons.
    fn origin(&self) -> POINT {
        let mut origin = POINT { x: 0, y: 0 };
        self.send(LVM_GETORIGIN, 0, &mut origin as *mut _ as isize);
        origin
    }

    /// Puts the list's items in these groups, or in none. Those that were collapsed stay so
    /// if `keep_collapsed`. The list's item count must be set afterwards.
    pub fn show(&self, runs: Vec<GroupRun>, keep_collapsed: bool) {
        if self.view.get().is_null() || (runs.is_empty() && !self.any()) {
            return;
        }
        let collapsed = if keep_collapsed {
            self.collapsed()
        } else {
            Vec::new()
        };
        self.send(LVM_ENABLEGROUPVIEW, 0, 0);
        self.send(LVM_REMOVEALLGROUPS, 0, 0);
        // The control asks about them as soon as it has them.
        *self.callback.runs.borrow_mut() = runs.clone();
        for (id, run) in runs.iter().enumerate() {
            // Drawn by the window, but this is what screen readers say.
            let mut text = wide(&run.label);
            let mut group: LVGROUP = unsafe { std::mem::zeroed() };
            group.cbSize = size_of::<LVGROUP>() as u32;
            group.mask = LVGF_HEADER | LVGF_GROUPID | LVGF_STATE | LVGF_ITEMS;
            group.pszHeader = text.as_mut_ptr();
            group.iGroupId = id as i32;
            group.cItems = run.count as u32;
            group.stateMask = LVGS_COLLAPSIBLE | LVGS_COLLAPSED;
            group.state = LVGS_COLLAPSIBLE;
            if collapsed.contains(&run.label) {
                group.state |= LVGS_COLLAPSED;
            }
            // -1 puts it after the others.
            self.send(LVM_INSERTGROUP, usize::MAX, &group as *const _ as isize);
        }
        if self.shown() {
            self.send(LVM_ENABLEGROUPVIEW, 1, 0);
        }
    }

    /// Sets how far in the items in groups are, in the views with icons, in pixels.
    pub fn set_indent(&self, indent: i32) {
        let mut metrics: LVGROUPMETRICS = unsafe { std::mem::zeroed() };
        metrics.cbSize = size_of::<LVGROUPMETRICS>() as u32;
        metrics.mask = LVGMF_BORDERSIZE;
        // The other borders stay as they are.
        self.send(LVM_GETGROUPMETRICS, 0, &mut metrics as *mut _ as isize);
        metrics.Left = indent as u32;
        self.send(LVM_SETGROUPMETRICS, 0, &metrics as *const _ as isize);
    }

    /// The labels of the groups that are collapsed.
    pub fn collapsed(&self) -> Vec<String> {
        let runs = self.callback.runs.borrow().clone();
        runs.into_iter()
            .enumerate()
            .filter(|&(id, _)| self.is_collapsed(id))
            .map(|(_, run)| run.label)
            .collect()
    }

    pub fn is_collapsed(&self, id: usize) -> bool {
        self.send(LVM_GETGROUPSTATE, id, LVGS_COLLAPSED as isize) as u32 & LVGS_COLLAPSED != 0
    }

    /// Collapses a group, or opens it again.
    pub fn toggle(&self, id: usize) {
        let mut group: LVGROUP = unsafe { std::mem::zeroed() };
        group.cbSize = size_of::<LVGROUP>() as u32;
        group.mask = LVGF_STATE;
        group.stateMask = LVGS_COLLAPSED;
        if !self.is_collapsed(id) {
            group.state = LVGS_COLLAPSED;
        }
        self.send(LVM_SETGROUPINFO, id, &group as *const _ as isize);
    }

    /// Collapses the groups with these labels.
    pub fn collapse(&self, labels: &[String]) {
        let count = self.callback.runs.borrow().len();
        for id in 0..count {
            if !self.is_collapsed(id) && self.label(id).is_some_and(|label| labels.contains(&label))
            {
                self.toggle(id);
            }
        }
    }

    /// Collapses or opens the group an item is in.
    pub fn toggle_for(&self, index: usize) {
        if let Some(id) = self.callback.group_of(index as i32) {
            self.toggle(id as usize);
        }
    }

    pub fn label(&self, id: usize) -> Option<String> {
        let runs = self.callback.runs.borrow();
        runs.get(id).map(|run| run.label.clone())
    }

    /// Where a group's heading is.
    pub fn heading_rect(&self, id: usize) -> RECT {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        rect.top = LVGGR_HEADER as i32;
        self.send(LVM_GETGROUPRECT, id, &mut rect as *mut _ as isize);
        rect
    }

    /// The group whose heading is at a height in the list. The headings are as wide as it is.
    pub fn heading_at(&self, y: i32) -> Option<usize> {
        let count = self.callback.runs.borrow().len();
        (0..count).find(|&id| {
            let rect = self.heading_rect(id);
            (rect.top..rect.bottom).contains(&y)
        })
    }

    /// The items, of `count`, that aren't in a collapsed group. Those have no place.
    pub fn open_items(&self, count: usize) -> Vec<usize> {
        if !self.shown() {
            return (0..count).collect();
        }
        let runs = self.callback.runs.borrow().clone();
        runs.iter()
            .enumerate()
            .filter(|&(id, _)| !self.is_collapsed(id))
            .flat_map(|(_, run)| run.start..run.end())
            .collect()
    }

    /// Whether an item is in a collapsed group. Groups in columns are all open.
    pub fn is_hidden(&self, index: usize) -> bool {
        if !self.shown() {
            return false;
        }
        let group = self.callback.group_of(index as i32);
        group.is_some_and(|id| self.is_collapsed(id as usize))
    }

    /// An item as the control's newer calls know it: by its index and its group's.
    fn place(&self, index: i32) -> LVITEMINDEX {
        LVITEMINDEX {
            iItem: index,
            iGroup: self.callback.group_of(index).unwrap_or(0),
        }
    }

    /// Part of an item's place in the list (one of the `LVIR_` values).
    pub fn item_rect(&self, index: i32, part: u32) -> RECT {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        rect.left = part as i32;
        let to = &mut rect as *mut _ as isize;
        if self.shown() {
            let place = self.place(index);
            self.send(LVM_GETITEMINDEXRECT, &place as *const _ as usize, to);
        } else {
            self.send(LVM_GETITEMRECT, index as usize, to);
        }
        rect
    }

    /// Scrolls an item into sight.
    pub fn ensure_visible(&self, index: usize) {
        if !self.shown() {
            self.send(LVM_ENSUREVISIBLE, index, 0);
            // The space before it too, which has the start of its group's heading over it.
            let columns = self.callback.columns.borrow().clone();
            if let Some(left) = columns.map(|columns| columns.column_left(index))
                && self.scrolled() > left
            {
                self.scroll_across(left);
            }
            return;
        }
        let view = self.view.get();
        unsafe {
            let ensure: unsafe extern "system" fn(*mut c_void, LVITEMINDEX, i32) -> HRESULT =
                method(view, ENSURE_ITEM_VISIBLE);
            ensure(view, self.place(index as i32), 0);
        }
    }

    fn send(&self, msg: u32, wparam: usize, lparam: isize) -> isize {
        unsafe { SendMessageW(self.list, msg, wparam, lparam) }
    }
}

/// Our IOwnerDataCallback. It is never freed, so it doesn't count its references.
#[repr(C)]
struct Callback {
    vtable: &'static CallbackVtable,
    runs: RefCell<Vec<GroupRun>>,
    /// Where the items are, if the groups are in columns.
    columns: RefCell<Option<GroupColumns>>,
    /// Not 0 while the control is told that they are elsewhere (`Groups::lift`).
    lifts: Cell<u32>,
}

impl Callback {
    fn place(&self, index: i32) -> Option<(i32, i32)> {
        let index = usize::try_from(index).ok()?;
        let columns = self.columns.borrow();
        let columns = columns.as_ref()?;
        if self.lifts.get() == 0 {
            return Some(columns.place(index));
        }
        let (x, y) = columns.place_without_headings(index);
        Some((x, y + TOP_MARGIN))
    }

    fn group_of(&self, index: i32) -> Option<i32> {
        let index = usize::try_from(index).ok()?;
        let group = self.runs.borrow().partition_point(|run| run.end() <= index);
        (group < self.runs.borrow().len()).then_some(group as i32)
    }

    fn item_at(&self, group: i32, position: i32) -> Option<i32> {
        let runs = self.runs.borrow();
        let run = runs.get(usize::try_from(group).ok()?)?;
        let position = usize::try_from(position).ok()?;
        (position < run.count).then_some((run.start + position) as i32)
    }
}

#[repr(C)]
struct CallbackVtable {
    query_interface:
        unsafe extern "system" fn(*const Callback, *const GUID, *mut *const c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*const Callback) -> u32,
    release: unsafe extern "system" fn(*const Callback) -> u32,
    get_item_position: unsafe extern "system" fn(*const Callback, i32, *mut POINT) -> HRESULT,
    set_item_position: unsafe extern "system" fn(*const Callback, i32, POINT) -> HRESULT,
    get_item_in_group: unsafe extern "system" fn(*const Callback, i32, i32, *mut i32) -> HRESULT,
    get_item_group: unsafe extern "system" fn(*const Callback, i32, i32, *mut i32) -> HRESULT,
    get_item_group_count: unsafe extern "system" fn(*const Callback, i32, *mut i32) -> HRESULT,
    on_cache_hint: unsafe extern "system" fn(*const Callback, LVITEMINDEX, LVITEMINDEX) -> HRESULT,
}

static CALLBACK_VTABLE: CallbackVtable = CallbackVtable {
    query_interface,
    add_ref: count_ref,
    release: count_ref,
    get_item_position,
    set_item_position,
    get_item_in_group,
    get_item_group,
    get_item_group_count,
    on_cache_hint,
};

unsafe extern "system" fn query_interface(
    this: *const Callback,
    iid: *const GUID,
    out: *mut *const c_void,
) -> HRESULT {
    unsafe {
        let known = [IID_IUNKNOWN, IID_IOWNERDATACALLBACK];
        let found = known.iter().any(|known| same_guid(&*iid, known));
        *out = if found { this.cast() } else { null() };
        if found { S_OK } else { E_NOINTERFACE }
    }
}

unsafe extern "system" fn count_ref(_this: *const Callback) -> u32 {
    1
}

/// Where an item is, in the views with icons, if it isn't for the control to say.
unsafe extern "system" fn get_item_position(
    this: *const Callback,
    index: i32,
    position: *mut POINT,
) -> HRESULT {
    match unsafe { (*this).place(index) } {
        Some((x, y)) => {
            unsafe { *position = POINT { x, y } };
            S_OK
        }
        None => E_NOTIMPL,
    }
}

// Items can't be put anywhere by hand, but `Groups::arrange` needs the control to think so.
unsafe extern "system" fn set_item_position(
    this: *const Callback,
    index: i32,
    _position: POINT,
) -> HRESULT {
    match unsafe { (*this).place(index) } {
        Some(_) => S_OK,
        None => E_NOTIMPL,
    }
}

/// Answers one of the control's questions.
unsafe fn answer(to: *mut i32, found: Option<i32>) -> HRESULT {
    match found {
        Some(value) => {
            unsafe { *to = value };
            S_OK
        }
        None => E_INVALIDARG,
    }
}

/// The item that is `position` items into a group.
unsafe extern "system" fn get_item_in_group(
    this: *const Callback,
    group: i32,
    position: i32,
    index: *mut i32,
) -> HRESULT {
    unsafe { answer(index, (*this).item_at(group, position)) }
}

/// The group an item is in. An item could be in several, but ours are in one.
unsafe extern "system" fn get_item_group(
    this: *const Callback,
    index: i32,
    _occurrence: i32,
    group: *mut i32,
) -> HRESULT {
    unsafe { answer(group, (*this).group_of(index)) }
}

unsafe extern "system" fn get_item_group_count(
    _this: *const Callback,
    _index: i32,
    count: *mut i32,
) -> HRESULT {
    unsafe { answer(count, Some(1)) }
}

unsafe extern "system" fn on_cache_hint(
    _this: *const Callback,
    _first: LVITEMINDEX,
    _last: LVITEMINDEX,
) -> HRESULT {
    S_OK
}

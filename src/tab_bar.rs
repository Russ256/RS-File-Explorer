//! The strip of tabs in the title bar, as Explorer has it. It draws them, follows the mouse on
//! them, and tells `win.rs` what the user wants (`Event`); `win/app_tabs.rs` does it.
//!
//! It is one of Windows' own tab controls, but only for screen readers, which know what that is:
//! drawing, the places of the tabs and the mouse are all handled here, as Windows' own can't be in
//! a title bar, be dragged or have a cross. What is decided without Windows is in `tabs.rs`.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use crate::com::wide;
use crate::tabs::{Row, corner_coverage};
use crate::win::{create_bitmap, draw_system_icon, on_tab_event, with_tab_bar};

/// How tall the strip is, at 100% scaling as the rest. The buttons of the window are on it too.
pub const HEIGHT: f32 = 38.0;
/// Above the tabs, and before the first.
const ABOVE: f32 = 6.0;
const BEFORE: f32 = 8.0;
/// The widest a tab gets, and one that is too narrow for a cross unless it is shown.
const WIDEST: f32 = 240.0;
const NARROW: f32 = 84.0;
/// The space for the cross, and for the button after the tabs.
const CROSS: f32 = 26.0;
const NEW: f32 = 34.0;
/// What is left free after that, to drag the window by.
const FREE: f32 = 40.0;
const ICON: f32 = 16.0;
const PAD: f32 = 10.0;
const RADIUS: f32 = 8.0;

/// What the strip shows of a tab: its name, and its icon in the system image list.
#[derive(Clone, PartialEq)]
pub struct Label {
    pub title: String,
    pub icon: i32,
}

/// What the user did on the strip. Tabs are meant by their places. Points are on the screen.
#[derive(Clone, Copy)]
pub enum Event {
    Pick(usize),
    Close(usize),
    New,
    Menu(usize, POINT),
    Move {
        from: usize,
        to: usize,
    },
    /// The only tab is dragged, which moves the window.
    MoveWindow,
    /// A tab was dropped outside the strip.
    TakeOut(usize, POINT),
}

#[derive(Clone, Copy)]
pub struct Style {
    pub scale: f32,
    pub text: HFONT,
    /// The icon font, at the sizes of the crosses and the plus.
    pub cross: HFONT,
    pub plus: HFONT,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Tab(usize),
    Cross(usize),
    New,
}

/// A tab with the mouse button held on it.
#[derive(Clone, Copy)]
struct Drag {
    tab: usize,
    /// Where it was pressed, and how far that is from the start of the tab.
    from: POINT,
    grip: i32,
    /// Where it is drawn, once it moves.
    left: Option<i32>,
    /// The picture of it under the mouse while that is away from the strip, or null.
    picture: HWND,
}

pub struct TabBar {
    pub window: HWND,
    tip: HWND,
    tip_text: RefCell<Vec<u16>>,
    style: Cell<Style>,
    labels: RefCell<Vec<Label>>,
    active: Cell<usize>,
    hover: Cell<Option<Part>>,
    /// The cross or button that was pressed.
    pressed: Cell<Option<Part>>,
    drag: Cell<Option<Drag>>,
    /// The tab that files are dragged over.
    drop_target: Cell<Option<usize>>,
}

/// The colour of the strip, which Windows is to give its part of the title bar too.
pub fn color() -> COLORREF {
    unsafe { GetSysColor(COLOR_3DLIGHT) }
}

/// A part of `other` in 256 mixed into a colour. Works on either order of red and blue.
fn mix(color: u32, other: u32, part: u32) -> u32 {
    (0..3).fold(0, |mixed, i| {
        let of = |color: u32| (color >> (8 * i)) & 0xFF;
        mixed | ((of(color) * (256 - part) + of(other) * part) / 256) << (8 * i)
    })
}

/// 32-bit pixels being drawn on.
struct Canvas<'a> {
    dc: HDC,
    pixels: &'a mut [u32],
    width: i32,
}

impl Canvas<'_> {
    /// Fills an area whose upper corners, or all of them, are round.
    fn fill(&mut self, place: &RECT, color: COLORREF, radius: i32, all_corners: bool) {
        unsafe { GdiFlush() };
        let color = color.swap_bytes() >> 8;
        let height = self.pixels.len() as i32 / self.width;
        for y in place.top.max(0)..place.bottom.min(height) {
            let down = match all_corners {
                true => (y - place.top).min(place.bottom - 1 - y),
                false => y - place.top,
            };
            for x in place.left.max(0)..place.right.min(self.width) {
                let across = (x - place.left).min(place.right - 1 - x);
                let part = corner_coverage(across, down, radius);
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                *pixel = mix(*pixel, color, part + part / 255);
            }
        }
    }

    fn text(&self, font: HFONT, text: &[u16], place: &RECT, color: COLORREF, format: u32) {
        let mut place = *place;
        let format = format | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        unsafe {
            SelectObject(self.dc, font);
            SetTextColor(self.dc, color);
            DrawTextW(self.dc, text.as_ptr(), -1, &mut place, format);
        }
    }
}

/// Has something drawn on a bitmap of this size, whose pixels all hide what is under them.
/// `done` gets it, before it is deleted.
fn draw_on(size: SIZE, draw: impl FnOnce(&mut Canvas), done: impl FnOnce(HDC)) {
    let (bitmap, bits) = create_bitmap(size.cx, size.cy);
    if bits.is_null() {
        return;
    }
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let state = SaveDC(dc);
        SelectObject(dc, bitmap);
        SetBkMode(dc, TRANSPARENT as i32);
        let pixels = std::slice::from_raw_parts_mut(bits, (size.cx * size.cy) as usize);
        let mut canvas = Canvas {
            dc,
            pixels,
            width: size.cx,
        };
        draw(&mut canvas);
        GdiFlush();
        // Where the title bar is Windows takes this for how much they hide, and what draws text
        // leaves it at nothing.
        for pixel in canvas.pixels.iter_mut() {
            *pixel |= 0xFF00_0000;
        }
        done(dc);
        RestoreDC(dc, state);
        DeleteDC(dc);
        DeleteObject(bitmap);
    }
}

fn point_of(lparam: LPARAM) -> POINT {
    POINT {
        x: lparam as i16 as i32,
        y: (lparam >> 16) as i16 as i32,
    }
}

impl TabBar {
    /// `window` is a tab control.
    pub fn new(window: HWND, style: Style) -> TabBar {
        let tip = unsafe {
            SetWindowSubclass(window, Some(bar_proc), 1, 0);
            let tip = CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                0,
                0,
                0,
                0,
                window,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            let tool = tool_at(window, RECT::default());
            SendMessageW(tip, TTM_ADDTOOLW, 0, &raw const tool as isize);
            tip
        };
        // The control's own places aren't used. This keeps it from ever wanting to scroll.
        unsafe {
            SendMessageW(window, TCM_SETMINTABWIDTH, 0, 1);
            SendMessageW(window, TCM_SETITEMSIZE, 0, 1 << 16 | 1);
        }
        TabBar {
            window,
            tip,
            tip_text: RefCell::new(Vec::new()),
            style: Cell::new(style),
            labels: RefCell::new(Vec::new()),
            active: Cell::new(0),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            drag: Cell::new(None),
            drop_target: Cell::new(None),
        }
    }

    pub fn set_style(&self, style: Style) {
        self.style.set(style);
        self.redraw();
    }

    fn px(&self, value: f32) -> i32 {
        (value * self.style.get().scale).round() as i32
    }

    fn redraw(&self) {
        unsafe { InvalidateRect(self.window, null(), 0) };
    }

    /// Shows these tabs, one of them as the one in front.
    pub fn show(&self, labels: Vec<Label>, active: usize) {
        let was_active = self.active.replace(active);
        let send = |msg, wparam, lparam| unsafe { SendMessageW(self.window, msg, wparam, lparam) };
        if *self.labels.borrow() != labels {
            // Only what screen readers say.
            let count = labels.len();
            while send(TCM_GETITEMCOUNT, 0, 0) > count as isize {
                send(TCM_DELETEITEM, count, 0);
            }
            for (index, label) in labels.iter().enumerate() {
                let mut text = wide(&label.title);
                let mut item: TCITEMW = unsafe { std::mem::zeroed() };
                item.mask = TCIF_TEXT;
                item.pszText = text.as_mut_ptr();
                let has = send(TCM_GETITEMCOUNT, 0, 0) > index as isize;
                let msg = if has { TCM_SETITEMW } else { TCM_INSERTITEMW };
                send(msg, index, &raw const item as isize);
            }
            if count != self.labels.replace(labels).len() {
                // They are elsewhere now.
                self.pressed.set(None);
                self.hover_at(None);
            }
        } else if was_active == active {
            return;
        }
        send(TCM_SETCURSEL, active, 0);
        self.redraw();
    }

    fn size(&self) -> SIZE {
        let mut client = RECT::default();
        unsafe { GetClientRect(self.window, &mut client) };
        SIZE {
            cx: client.right,
            cy: client.bottom,
        }
    }

    fn row(&self) -> Row {
        let left = self.px(BEFORE);
        let room = self.size().cx - left - self.px(NEW) - self.px(FREE);
        Row::new(left, room, self.px(WIDEST), self.labels.borrow().len())
    }

    fn tab_rect(&self, index: usize) -> RECT {
        let row = self.row();
        RECT {
            left: row.start(index),
            top: self.px(ABOVE),
            right: row.start(index + 1),
            bottom: self.size().cy,
        }
    }

    /// The space for a tab's cross, if it has one.
    fn cross_rect(&self, index: usize, tab: &RECT) -> Option<RECT> {
        let fits = tab.right - tab.left >= self.px(NARROW);
        let size = self.px(CROSS) - self.px(4.0);
        let top = (tab.top + tab.bottom - size) / 2;
        let right = tab.right - self.px(5.0);
        let only = index == self.active.get() && tab.right - tab.left >= self.px(ICON + CROSS);
        (fits || only).then_some(RECT {
            left: right - size,
            top,
            right,
            bottom: top + size,
        })
    }

    fn new_rect(&self) -> RECT {
        let left = self.row().end() + self.px(4.0);
        let top = self.px(ABOVE) + self.px(2.0);
        RECT {
            left,
            top,
            right: left + self.px(NEW) - self.px(4.0),
            bottom: self.size().cy - self.px(2.0),
        }
    }

    fn part_at(&self, at: POINT) -> Option<Part> {
        let inside = |rect: &RECT| unsafe { PtInRect(rect, at) } != 0;
        if inside(&self.new_rect()) {
            return Some(Part::New);
        }
        // The space above a tab is the tab's too, so that it can't be missed in a maximized window.
        let index = self.row().at(at.x).filter(|_| at.y < self.size().cy)?;
        let cross = self.cross_rect(index, &self.tab_rect(index));
        Some(match cross {
            Some(cross) if inside(&cross) => Part::Cross(index),
            _ => Part::Tab(index),
        })
    }

    fn client_point(&self, mut at: POINT) -> POINT {
        unsafe { ScreenToClient(self.window, &mut at) };
        at
    }

    /// The tab at a place on the screen.
    pub fn tab_at(&self, at: POINT) -> Option<usize> {
        match self.part_at(self.client_point(at))? {
            Part::Tab(index) | Part::Cross(index) => Some(index),
            Part::New => None,
        }
    }

    /// Where a tab goes that is dropped at a place on the screen. None if that isn't on the strip.
    pub fn gap_at(&self, at: POINT) -> Option<usize> {
        let at = self.client_point(at);
        let size = self.size();
        let on = (0..size.cx).contains(&at.x) && (0..size.cy).contains(&at.y);
        on.then(|| self.row().gap_at(at.x))
    }

    /// Marks the tab that dragged files would go to.
    pub fn set_drop_target(&self, tab: Option<usize>) {
        if self.drop_target.replace(tab) != tab {
            self.redraw();
            unsafe { UpdateWindow(self.window) };
        }
    }

    fn hover_at(&self, at: Option<POINT>) {
        let part = at.and_then(|at| self.part_at(at));
        if self.hover.replace(part) == part {
            return;
        }
        self.redraw();
        let place = match part {
            Some(Part::New) => self.new_rect(),
            Some(Part::Tab(index)) => self.tab_rect(index),
            Some(Part::Cross(index)) => {
                let tab = self.tab_rect(index);
                self.cross_rect(index, &tab).unwrap_or(tab)
            }
            None => RECT::default(),
        };
        let tool = tool_at(self.window, place);
        unsafe {
            SendMessageW(self.tip, TTM_POP, 0, 0);
            SendMessageW(self.tip, TTM_NEWTOOLRECTW, 0, &raw const tool as isize);
            if part.is_some() {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.window,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            }
        }
    }

    fn tip(&self, info: &mut NMTTDISPINFOW) {
        let text = match self.hover.get() {
            Some(Part::New) => "New tab (Ctrl+T)".to_owned(),
            Some(Part::Cross(_)) => "Close tab (Ctrl+W)".to_owned(),
            Some(Part::Tab(index)) => {
                let labels = self.labels.borrow();
                labels.get(index).map_or(String::new(), |l| l.title.clone())
            }
            None => return,
        };
        let mut kept = self.tip_text.borrow_mut();
        *kept = wide(&text);
        info.lpszText = kept.as_mut_ptr();
    }

    // ---- Drawing ----

    fn paint(&self) {
        let size = self.size();
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let to = BeginPaint(self.window, &mut ps);
            draw_on(
                size,
                |canvas| self.draw(canvas, size),
                |from| {
                    BitBlt(to, 0, 0, size.cx, size.cy, from, 0, 0, SRCCOPY);
                },
            );
            EndPaint(self.window, &ps);
        }
    }

    fn draw(&self, canvas: &mut Canvas, size: SIZE) {
        let all = RECT {
            left: 0,
            top: 0,
            right: size.cx,
            bottom: size.cy,
        };
        canvas.fill(&all, color(), 0, false);
        let labels = self.labels.borrow();
        let moving = self.drag.get().filter(|drag| drag.left.is_some());
        let raised = |index: usize| {
            index == self.active.get()
                || matches!(self.hover.get(), Some(Part::Tab(i) | Part::Cross(i)) if i == index)
        };
        for (index, label) in labels.iter().enumerate() {
            if moving.is_some_and(|drag| drag.tab == index) {
                continue;
            }
            let place = self.tab_rect(index);
            self.draw_tab(canvas, index, label, &place);
            // A line between two that are both only text on the strip.
            if index + 1 < labels.len() && !raised(index) && !raised(index + 1) {
                let line = RECT {
                    left: place.right - self.px(1.0).max(1),
                    top: place.top + self.px(8.0),
                    right: place.right,
                    bottom: place.bottom - self.px(8.0),
                };
                canvas.fill(&line, unsafe { GetSysColor(COLOR_3DSHADOW) }, 0, false);
            }
        }
        if let Some(drag) = moving
            && drag.picture.is_null()
            && let (Some(left), Some(label)) = (drag.left, labels.get(drag.tab))
        {
            let place = self.tab_rect(drag.tab);
            let place = RECT {
                left,
                right: left + place.right - place.left,
                ..place
            };
            self.draw_tab(canvas, drag.tab, label, &place);
        }
        let new = self.new_rect();
        if self.hover.get() == Some(Part::New) {
            let window = unsafe { GetSysColor(COLOR_WINDOW) };
            canvas.fill(&new, mix(color(), window, 128), self.px(4.0), true);
        }
        let text = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
        let plus = self.style.get().plus;
        canvas.text(plus, &wide("\u{E710}"), &new, text, DT_CENTER);
    }

    fn draw_tab(&self, canvas: &mut Canvas, index: usize, label: &Label, place: &RECT) {
        let style = self.style.get();
        let system = |color| unsafe { GetSysColor(color) };
        let (window, text) = (system(COLOR_WINDOW), system(COLOR_WINDOWTEXT));
        let hovered = self.hover.get();
        let active = index == self.active.get();
        let back = if self.drop_target.get() == Some(index) {
            Some(mix(window, system(COLOR_HIGHLIGHT), 64))
        } else if active {
            Some(window)
        } else if matches!(hovered, Some(Part::Tab(i) | Part::Cross(i)) if i == index) {
            Some(mix(color(), window, 128))
        } else {
            None
        };
        if let Some(back) = back {
            canvas.fill(place, back, self.px(RADIUS), false);
        }
        let icon = self.px(ICON);
        let width = place.right - place.left;
        // In the middle if there is room for nothing else.
        let left = place.left + self.px(PAD).min(((width - icon) / 2).max(0));
        let top = (place.top + place.bottom - icon) / 2;
        let square = RECT {
            left,
            top,
            right: left + icon,
            bottom: top + icon,
        };
        if width > icon {
            draw_system_icon(canvas.dc, label.icon, &square, false);
        }
        let cross = self.cross_rect(index, place);
        let name = RECT {
            left: square.right + self.px(8.0),
            right: cross.map_or(place.right - self.px(4.0), |cross| cross.left),
            ..*place
        };
        if name.right > name.left {
            let format = DT_LEFT | DT_END_ELLIPSIS;
            canvas.text(style.text, &wide(&label.title), &name, text, format);
        }
        if let Some(cross) = cross {
            if hovered == Some(Part::Cross(index)) {
                let back = mix(back.unwrap_or(color()), text, 24);
                canvas.fill(&cross, back, self.px(4.0), true);
            }
            let format = DT_CENTER;
            canvas.text(style.cross, &wide("\u{E711}"), &cross, text, format);
        }
    }

    // ---- The mouse ----

    fn press(&self, at: POINT) {
        let part = self.part_at(at);
        match part {
            Some(Part::Tab(tab)) => {
                self.drag.set(Some(Drag {
                    tab,
                    from: at,
                    grip: at.x - self.tab_rect(tab).left,
                    left: None,
                    picture: null_mut(),
                }));
                unsafe { SetCapture(self.window) };
                on_tab_event(Event::Pick(tab));
            }
            Some(_) => {
                self.pressed.set(part);
                unsafe { SetCapture(self.window) };
            }
            None => {}
        }
    }

    fn move_to(&self, at: POINT) {
        let Some(mut drag) = self.drag.get() else {
            self.hover_at(Some(at));
            return;
        };
        let dpi = (self.style.get().scale * 96.0).round() as u32;
        if drag.left.is_none() {
            let far = |distance: i32, metric| unsafe {
                distance.abs() > GetSystemMetricsForDpi(metric, dpi)
            };
            if !far(at.x - drag.from.x, SM_CXDRAG) && !far(at.y - drag.from.y, SM_CYDRAG) {
                return;
            }
            if self.labels.borrow().len() == 1 {
                self.drag.set(None);
                unsafe { ReleaseCapture() };
                on_tab_event(Event::MoveWindow);
                return;
            }
            // Until it is let go only this one stands out, not those that it is dragged past.
            self.hover_at(None);
        }
        let size = self.size();
        let row = self.row();
        // A little way out it still slides along the strip.
        let slack = self.px(16.0);
        let out = !(-slack..size.cy + slack).contains(&at.y)
            || !(-slack..size.cx + slack).contains(&at.x);
        let left = at.x - drag.grip;
        drag.left = Some(left.clamp(row.left, row.start(row.count.saturating_sub(1))));
        if out && drag.picture.is_null() {
            drag.picture = self.picture_of(drag.tab);
        } else if !out {
            drop_picture(&mut drag);
        }
        if out {
            let mut place = POINT {
                x: left,
                y: at.y - self.px(HEIGHT) / 2,
            };
            unsafe {
                ClientToScreen(self.window, &mut place);
                let how = SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                SetWindowPos(drag.picture, HWND_TOPMOST, place.x, place.y, 0, 0, how);
            }
        }
        let to = row.place_of(left);
        let from = drag.tab;
        if !out && to != from {
            drag.tab = to;
        }
        self.drag.set(Some(drag));
        if drag.tab != from {
            on_tab_event(Event::Move { from, to });
        }
        self.redraw();
    }

    fn release(&self, at: POINT) {
        let drag = self.drag.take();
        let pressed = self.pressed.take();
        if unsafe { GetCapture() } == self.window {
            unsafe { ReleaseCapture() };
        }
        self.redraw();
        if let Some(mut drag) = drag {
            let out = !drag.picture.is_null();
            drop_picture(&mut drag);
            if out {
                let mut place = at;
                unsafe { ClientToScreen(self.window, &mut place) };
                on_tab_event(Event::TakeOut(drag.tab, place));
            }
        } else if pressed.is_some() && pressed == self.part_at(at) {
            match pressed {
                Some(Part::Cross(tab)) => on_tab_event(Event::Close(tab)),
                _ => on_tab_event(Event::New),
            }
        }
    }

    /// The mouse was taken away, as by another window: the tab stays where it is.
    fn let_go(&self) {
        self.pressed.set(None);
        if let Some(mut drag) = self.drag.take() {
            drop_picture(&mut drag);
            self.redraw();
        }
    }

    /// Stops a drag, for Escape. Returns whether there was one.
    pub fn cancel_drag(&self) -> bool {
        let moving = self.drag.get().is_some_and(|drag| drag.left.is_some());
        if moving {
            self.let_go();
            unsafe { ReleaseCapture() };
        }
        moving
    }

    /// A small window with the picture of a tab, which the mouse goes through.
    fn picture_of(&self, tab: usize) -> HWND {
        let place = self.tab_rect(tab);
        let size = SIZE {
            cx: place.right - place.left,
            cy: place.bottom - place.top,
        };
        let labels = self.labels.borrow();
        let Some(label) = labels.get(tab) else {
            return null_mut();
        };
        let style =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let picture = unsafe {
            CreateWindowExW(
                style,
                w!("Static"),
                null(),
                WS_POPUP,
                0,
                0,
                size.cx,
                size.cy,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        let whole = RECT {
            left: 0,
            top: 0,
            right: size.cx,
            bottom: size.cy,
        };
        draw_on(
            size,
            |canvas| {
                canvas.fill(&whole, color(), 0, false);
                self.draw_tab(canvas, tab, label, &whole);
            },
            |from| {
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 220,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let start = POINT::default();
                unsafe {
                    UpdateLayeredWindow(
                        picture,
                        null_mut(),
                        null(),
                        &size,
                        from,
                        &start,
                        0,
                        &blend,
                        ULW_ALPHA,
                    )
                };
            },
        );
        picture
    }
}

fn drop_picture(drag: &mut Drag) {
    if !drag.picture.is_null() {
        unsafe { DestroyWindow(drag.picture) };
        drag.picture = null_mut();
    }
}

/// The tooltip's area. Its text is asked for when it shows.
fn tool_at(window: HWND, rect: RECT) -> TTTOOLINFOW {
    let mut tool: TTTOOLINFOW = unsafe { std::mem::zeroed() };
    tool.cbSize = size_of::<TTTOOLINFOW>() as u32;
    tool.uFlags = TTF_SUBCLASS;
    tool.hwnd = window;
    tool.uId = 1;
    tool.rect = rect;
    tool.lpszText = -1isize as *mut u16; // LPSTR_TEXTCALLBACK
    tool
}

unsafe extern "system" fn bar_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let pass = || unsafe { DefSubclassProc(window, msg, wparam, lparam) };
    let mut answer = 0;
    let at = point_of(lparam);
    let handled = with_tab_bar(&mut |bar| {
        match msg {
            WM_PAINT => bar.paint(),
            WM_ERASEBKGND => answer = 1,
            // What isn't a tab or a button is the title bar.
            WM_NCHITTEST => {
                let at = bar.client_point(at);
                // The edge that resizes the window, which can't be reached if it is maximized.
                let edge = at.y < bar.px(4.0) && unsafe { IsZoomed(GetParent(window)) } == 0;
                let part = bar.part_at(at).filter(|_| !edge);
                answer = part.map_or(HTTRANSPARENT as isize, |_| HTCLIENT as isize);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => bar.press(at),
            WM_MOUSEMOVE => bar.move_to(at),
            WM_LBUTTONUP => bar.release(at),
            WM_MOUSELEAVE => bar.hover_at(None),
            WM_CAPTURECHANGED => bar.let_go(),
            WM_MBUTTONUP => {
                if let Some(Part::Tab(tab) | Part::Cross(tab)) = bar.part_at(at) {
                    on_tab_event(Event::Close(tab));
                }
            }
            WM_RBUTTONUP => {
                if let Some(Part::Tab(tab) | Part::Cross(tab)) = bar.part_at(at) {
                    let mut place = at;
                    unsafe { ClientToScreen(window, &mut place) };
                    on_tab_event(Event::Menu(tab, place));
                }
            }
            WM_MBUTTONDOWN | WM_RBUTTONDOWN => {}
            WM_SIZE => bar.redraw(),
            // Where they really are, for screen readers.
            TCM_GETITEMRECT if wparam < bar.labels.borrow().len() => {
                unsafe { *(lparam as *mut RECT) = bar.tab_rect(wparam) };
                answer = 1;
            }
            WM_NOTIFY => unsafe {
                if (*(lparam as *const NMHDR)).code != TTN_GETDISPINFOW {
                    return false;
                }
                bar.tip(&mut *(lparam as *mut NMTTDISPINFOW));
            },
            _ => return false,
        }
        true
    });
    if handled { answer } else { pass() }
}

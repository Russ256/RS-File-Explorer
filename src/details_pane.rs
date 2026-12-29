//! The details pane on the right: a picture of what is selected, its name, and what is known of it,
//! with buttons for Share and Properties, as in Explorer. `App::update_details` says what to show.
//!
//! What only some types of files have, such as the size of a photo in pixels or the length of a
//! song, comes from Windows, which has a list for each type of what to show of it here. Reading it
//! can take a while and runs other programs' code, which can crash, so a process of its own does it
//! (see `run`), and only once a file has been selected for a moment.
//!
//! The pane draws its texts itself. They are also the text of its window, for screen readers.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::fs::File as Pipe;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::Shell::PropertiesSystem::{
    GPS_BESTEFFORT, PDFF_DEFAULT, PSGetPropertyKeyFromName,
};
use windows_sys::Win32::UI::Shell::SHCreateItemFromParsingName;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{GUID, HRESULT, PCWSTR, PWSTR, w};

use crate::com::{Com, get, get_text, method, wide, wide_path};
use crate::fs_model::{self, Entry};
use crate::pictures::{Pictures, WM_PICTURES_READY};
use crate::quick::IID_ISHELLITEM2;
use crate::search;
use crate::win;

pub const CLASS: PCWSTR = w!("RsFileExplorerDetails");
/// Posted to the pane when a file has been read. `wparam` is the number of the reading, and `lparam`
/// a `Box<Vec<(String, String)>>`.
const WM_DETAILS_READ: u32 = WM_APP + 27;
/// Runs from when a file is selected until it is read, so that going past files reads none.
const TIMER_READ: usize = 1;
const READ_DELAY: u32 = 150;

/// Runs from when the pane's width changes until its thumbnail is made at the new size.
const TIMER_WIDTH: usize = 2;
const WIDTH_DELAY: u32 = 200;

// The sizes are Explorer's, at 100% scaling.
/// How tall the grey band at the top is. A thumbnail fills it as far as its shape allows.
const BAND: f32 = 220.0;
/// The size of an icon on it, or of the pictures of several items together, and how far apart those
/// are.
const PICTURE: f32 = 96.0;
const PICTURE_STEP: f32 = 10.0;
/// The space under the band, and the size of the icon in front of the name.
const UNDER_BAND: f32 = 22.0;
const NAME_ICON: f32 = 32.0;
/// The space around what is in the pane, and between its parts.
const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
const BUTTON_HEIGHT: f32 = 32.0;
/// How wide the names of the details are, unless that is more than two fifths of the pane.
const LABELS: f32 = 104.0;

const SHARE: (PCWSTR, PCWSTR) = (w!("\u{E72D}"), w!("Share"));
const PROPERTIES: (PCWSTR, PCWSTR) = (w!("\u{E90F}"), w!("Properties"));
const HINT: &str = "Select a single file to get more information.";

/// An item to show the picture of.
#[derive(PartialEq)]
pub struct Shown {
    pub entry: Entry,
    /// The folder that its name is in.
    pub folder: PathBuf,
    /// In the system image list, for when the shell has no picture of it.
    pub icon: i32,
    /// Whether the shell may be asked for one.
    pub has_picture: bool,
}

/// What is in the pane.
#[derive(Default, PartialEq)]
pub struct Content {
    /// At most three. The first is in front.
    pub items: Vec<Shown>,
    pub name: String,
    /// In front of the name, in the system image list.
    pub icon: Option<i32>,
    pub rows: Vec<(String, String)>,
    /// Whether to say that selecting a file shows more.
    pub hint: bool,
    pub share: bool,
    pub properties: bool,
}

/// A file that Windows may know more of, as it was when it was listed.
#[derive(PartialEq)]
pub struct File {
    pub path: PathBuf,
    pub entry: Entry,
}

/// What the app's fonts and scaling are.
#[derive(Clone, Copy)]
pub struct Style {
    pub scale: f32,
    pub text: HFONT,
    pub heading: HFONT,
    pub title: HFONT,
    pub icon: HFONT,
}

impl Style {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// How wide one of the pane's buttons is.
    fn button_width(&self, text: PCWSTR) -> i32 {
        self.px(16.0 + 16.0 + GAP + 16.0) + win::text_width(self.text, text)
    }
}

/// Where the parts that aren't drawn go, and how tall all of it is.
#[derive(Default)]
struct Places {
    share: RECT,
    properties: RECT,
    height: i32,
}

pub struct DetailsPane {
    pub window: HWND,
    pub share: HWND,
    pub properties: HWND,
    pub pictures: Pictures,
    style: Cell<Style>,
    content: RefCell<Content>,
    file: RefCell<Option<File>>,
    /// What Windows knows of that file.
    more: RefCell<Vec<(String, String)>>,
    /// Closed when dropped, which ends the process that is reading a file.
    process: RefCell<Option<Pipe>>,
    /// Counts the files, to know what an answer is about.
    reading: Cell<usize>,
    scrolled: Cell<i32>,
    /// What is left of turns of the mouse wheel that were too small to scroll it.
    wheel: Cell<i32>,
    /// Set while the pane is being arranged, which can change its size.
    arranging: Cell<bool>,
}

impl DetailsPane {
    /// `window` is of `CLASS`, and the buttons are in it.
    pub fn new(window: HWND, share: HWND, properties: HWND, style: Style) -> DetailsPane {
        unsafe {
            SetWindowTheme(window, w!("Explorer"), null());
            SetWindowTextW(share, SHARE.1);
            SetWindowTextW(properties, PROPERTIES.1);
        }
        DetailsPane {
            window,
            share,
            properties,
            pictures: Pictures::new(window),
            style: Cell::new(style),
            content: RefCell::default(),
            file: RefCell::default(),
            more: RefCell::default(),
            process: RefCell::default(),
            reading: Cell::new(0),
            scrolled: Cell::new(0),
            wheel: Cell::new(0),
            arranging: Cell::new(false),
        }
    }

    pub fn set_style(&self, style: Style) {
        if self.style.replace(style).scale != style.scale {
            // They are made at the size they are shown at.
            self.pictures.clear();
        }
        for button in [self.share, self.properties] {
            unsafe { SendMessageW(button, WM_SETFONT, style.text as usize, 1) };
        }
        self.arrange();
    }

    /// Shows something else, unless it is the same. `file` is what to ask Windows more about.
    pub fn show(&self, content: Content, file: Option<File>) {
        let same_file = *self.file.borrow() == file;
        if !same_file {
            self.reading.set(self.reading.get() + 1);
            self.process.take();
            self.more.take();
            unsafe {
                if file.is_some() {
                    SetTimer(self.window, TIMER_READ, READ_DELAY, None);
                } else {
                    KillTimer(self.window, TIMER_READ);
                }
            }
            self.file.replace(file);
        }
        let old = self.content.replace(content);
        let content = self.content.borrow();
        if same_file && old == *content {
            return;
        }
        if old.items != content.items {
            self.pictures.clear();
            self.scrolled.set(0);
        }
        drop(content);
        self.changed();
    }

    /// Has the pictures made again, and the file read again. What was read of it shows until then.
    pub fn forget(&self) {
        self.pictures.clear();
        self.reading.set(self.reading.get() + 1);
        unsafe {
            if self.file.borrow().is_some() {
                SetTimer(self.window, TIMER_READ, READ_DELAY, None);
            }
            InvalidateRect(self.window, null(), 0);
        }
    }

    fn changed(&self) {
        let text = {
            let content = self.content.borrow();
            let more = self.more.borrow();
            let rows = content.rows.iter().chain(more.iter());
            let rows = rows.map(|(label, value)| format!("{label}: {value}"));
            let hint = content.hint.then(|| HINT.to_owned());
            let lines: Vec<String> = Some(content.name.clone())
                .into_iter()
                .chain(rows)
                .chain(hint)
                .collect();
            lines.join("\r\n")
        };
        unsafe { SetWindowTextW(self.window, wide(&text).as_ptr()) };
        self.arrange();
    }

    // ---- Layout and drawing ----

    fn size(&self) -> (i32, i32) {
        let mut place = RECT::default();
        unsafe { GetWindowRect(self.window, &mut place) };
        (place.right - place.left, place.bottom - place.top)
    }

    /// Places the buttons, and gives the pane a scroll bar if what is in it doesn't fit.
    fn arrange(&self) {
        if self.arranging.replace(true) {
            return;
        }
        let (width, height) = self.size();
        let style = self.style.get();
        let places = unsafe {
            let dc = GetDC(self.window);
            let mut places = self.lay_out(dc, width, 0, false);
            if places.height > height {
                let dpi = (style.scale * 96.0).round() as u32;
                let bar = GetSystemMetricsForDpi(SM_CXVSCROLL, dpi);
                places = self.lay_out(dc, width - bar, 0, false);
            }
            ReleaseDC(self.window, dc);
            places
        };
        let scrolled = (self.scrolled.get().min(places.height - height)).max(0);
        self.scrolled.set(scrolled);
        let bar = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: places.height - 1,
            nPage: height.max(1) as u32,
            nPos: scrolled,
            nTrackPos: 0,
        };
        unsafe {
            SetScrollInfo(self.window, SB_VERT, &bar, 1);
            for (button, place) in [
                (self.share, places.share),
                (self.properties, places.properties),
            ] {
                let shown = place.bottom > place.top;
                if !shown && GetFocus() == button {
                    // Which gives it to another pane.
                    SetFocus(GetParent(self.window));
                }
                let (w, h) = (place.right - place.left, place.bottom - place.top);
                if shown {
                    MoveWindow(button, place.left, place.top - scrolled, w, h, 1);
                }
                ShowWindow(button, if shown { SW_SHOWNA } else { SW_HIDE });
            }
            InvalidateRect(self.window, null(), 0);
        }
        self.arranging.set(false);
    }

    /// Works out where everything goes in a pane that is this wide, with its start at `top`, and
    /// draws it if `draw`.
    fn lay_out(&self, dc: HDC, width: i32, top: i32, draw: bool) -> Places {
        let style = self.style.get();
        let px = |v| style.px(v);
        let content = self.content.borrow();
        let more = self.more.borrow();
        let mut places = Places::default();
        if content.name.is_empty() {
            return places;
        }
        // Explorer's greys, unless other colours are in use, as with a contrast theme.
        let ordinary = unsafe { GetSysColor(COLOR_WINDOW) } == 0x00FF_FFFF;
        let black = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
        let grey = if ordinary { 0x005D_5D5D } else { black };
        // Returns how tall the text is.
        let text_at = |align: u32,
                       font: HFONT,
                       color: COLORREF,
                       text: &str,
                       left: i32,
                       top: i32,
                       right: i32| {
            let text = wide(text);
            // The last has paths, which have no spaces, continue on the next line too.
            let format = align | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
            let mut place = RECT {
                left,
                top,
                right: right.max(left + 1),
                bottom: top,
            };
            unsafe {
                SelectObject(dc, font);
                SetTextColor(dc, color);
                let measure = format | DT_CALCRECT;
                let height = DrawTextW(dc, text.as_ptr(), -1, &mut place, measure);
                if draw {
                    place.right = right;
                    DrawTextW(dc, text.as_ptr(), -1, &mut place, format);
                }
                height
            }
        };
        let text = |font, color, words: &str, left, top, right| {
            text_at(DT_LEFT, font, color, words, left, top, right)
        };
        let saved = unsafe { SaveDC(dc) };
        unsafe { SetBkMode(dc, TRANSPARENT as i32) };
        let (left, right) = (px(PAD), width - px(PAD));
        let mut y = top + px(BAND);
        if draw {
            let band = RECT {
                left: 0,
                top,
                right: width,
                bottom: y,
            };
            if ordinary {
                unsafe {
                    SetDCBrushColor(dc, 0x00F9_F9F9);
                    FillRect(dc, &band, GetStockObject(DC_BRUSH));
                }
            }
            let all = px(PICTURE);
            let step = px(PICTURE_STEP);
            let size = all - step * (content.items.len().max(1) as i32 - 1);
            for (item, i) in content.items.iter().zip([0, 1, 2]).rev() {
                let (x, y) = (
                    (width - all) / 2 + i * step,
                    top + (px(BAND) - all) / 2 + i * step,
                );
                let square = RECT {
                    left: x,
                    top: y,
                    right: x + size,
                    bottom: y + size,
                };
                let (entry, folder, hidden) = (&item.entry, &item.folder, item.entry.hidden);
                let drawn = item.has_picture
                    && match content.items.len() {
                        1 => (self.pictures).draw_large(dc, &band, size, entry, folder, hidden),
                        _ => self.pictures.draw(dc, &square, entry, folder, hidden),
                    };
                if !item.has_picture {
                    win::draw_large_icon(dc, item.icon, &square, hidden);
                } else if !drawn {
                    win::draw_system_icon(dc, item.icon, &square, hidden);
                }
            }
        }
        y += px(UNDER_BAND);

        let mut name_left = left;
        // As tall as the icon even without one.
        let row = px(NAME_ICON);
        if let Some(icon) = content.icon {
            name_left += row + px(GAP);
            if draw {
                let square = RECT {
                    left,
                    top: y,
                    right: left + row,
                    bottom: y + row,
                };
                win::draw_system_icon(dc, icon, &square, false);
            }
        }
        let line = text(style.title, black, " ", 0, y, 1);
        let above = ((row - line) / 2).max(0);
        let name = text(
            style.title,
            black,
            &content.name,
            name_left,
            y + above,
            right,
        );
        y += row.max(above + name) + px(PAD);

        let button = |label, y: &mut i32| {
            let place = RECT {
                left,
                top: *y - top,
                right: (left + style.button_width(label)).min(right),
                bottom: *y - top + px(BUTTON_HEIGHT),
            };
            *y += px(BUTTON_HEIGHT) + px(PAD);
            place
        };
        if content.share {
            places.share = button(SHARE.1, &mut y);
        }
        if !content.rows.is_empty() {
            y += text(style.heading, black, "Details", left, y, right) + px(GAP);
            let values = left + px(LABELS).min((right - left) * 2 / 5) + px(GAP);
            for (label, value) in content.rows.iter().chain(more.iter()) {
                let label = text(style.text, grey, label, left, y, values - px(GAP));
                let value = text_at(DT_RIGHT, style.text, black, value, values, y, right);
                y += label.max(value) + px(GAP);
            }
            y += px(GAP);
        }
        if content.properties {
            places.properties = button(PROPERTIES.1, &mut y);
        }
        if content.hint {
            let inside = left + px(12.0) + px(16.0) + px(GAP);
            let end = right - px(12.0);
            // Drawn below, on the box.
            let height = {
                let mut place = RECT {
                    left: inside,
                    top: 0,
                    right: end.max(inside + 1),
                    bottom: 0,
                };
                let format = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL | DT_CALCRECT;
                unsafe {
                    SelectObject(dc, style.text);
                    DrawTextW(dc, wide(HINT).as_ptr(), -1, &mut place, format)
                }
            };
            let place = RECT {
                left,
                top: y,
                right,
                bottom: y + height + 2 * px(12.0),
            };
            if draw {
                unsafe {
                    if ordinary {
                        SetDCBrushColor(dc, 0x00F5_F5F5);
                        FillRect(dc, &place, GetStockObject(DC_BRUSH));
                    }
                    let mut glyph = RECT {
                        left: left + px(12.0),
                        right: inside,
                        ..place
                    };
                    SelectObject(dc, style.icon);
                    SetTextColor(dc, if ordinary { 0x00D4_7800 } else { black });
                    let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
                    DrawTextW(dc, w!("\u{E946}"), 1, &mut glyph, format);
                }
                text(style.text, black, HINT, inside, y + px(12.0), end);
            }
            y = place.bottom + px(PAD);
        }
        unsafe { RestoreDC(dc, saved) };
        places.height = y - top;
        places
    }

    /// Draws the pane, all of it at once so that it doesn't flicker.
    fn paint(&self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.window, &mut ps);
            let mut all = RECT::default();
            GetClientRect(self.window, &mut all);
            let (w, h) = (all.right, all.bottom);
            let picture = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, w.max(1), h.max(1));
            let old = SelectObject(picture, bitmap);
            FillRect(picture, &all, GetSysColorBrush(COLOR_WINDOW));
            self.lay_out(picture, w, -self.scrolled.get(), true);
            BitBlt(dc, 0, 0, w, h, picture, 0, 0, SRCCOPY);
            SelectObject(picture, old);
            DeleteObject(bitmap);
            DeleteDC(picture);
            EndPaint(self.window, &ps);
        }
    }

    /// Draws what is on a button: an icon and a word. Windows has drawn the button.
    fn paint_button(&self, draw: &NMCUSTOMDRAW) {
        let style = self.style.get();
        let (glyph, text) = if draw.hdr.hwndFrom == self.share {
            SHARE
        } else {
            PROPERTIES
        };
        let mut place = draw.rc;
        place.left = (place.left + place.right - style.button_width(text)) / 2 + style.px(16.0);
        unsafe {
            let saved = SaveDC(draw.hdc);
            SetBkMode(draw.hdc, TRANSPARENT as i32);
            SetTextColor(draw.hdc, GetSysColor(COLOR_BTNTEXT));
            let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            SelectObject(draw.hdc, style.icon);
            DrawTextW(draw.hdc, glyph, -1, &mut place, format);
            place.left += style.px(16.0 + GAP);
            SelectObject(draw.hdc, style.text);
            DrawTextW(draw.hdc, text, -1, &mut place, format);
            RestoreDC(draw.hdc, saved);
        }
    }

    // ---- Scrolling ----

    fn scroll(&self, to: i32) {
        self.scrolled.set(to.max(0));
        self.arrange();
        unsafe { UpdateWindow(self.window) };
    }

    /// The scroll bar was used.
    fn scroll_bar(&self, request: i32) {
        let row = self.style.get().px(24.0);
        let page = (self.size().1 - row).max(row);
        let now = self.scrolled.get();
        self.scroll(match request {
            SB_LINEUP => now - row,
            SB_LINEDOWN => now + row,
            SB_PAGEUP => now - page,
            SB_PAGEDOWN => now + page,
            SB_THUMBTRACK | SB_THUMBPOSITION => {
                // The message only has 16 bits of it.
                let mut bar = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                unsafe { GetScrollInfo(self.window, SB_VERT, &mut bar) };
                bar.nTrackPos
            }
            _ => return,
        });
    }

    /// The mouse wheel was turned over the pane. 120 is one notch.
    fn turn_wheel(&self, turn: i32) {
        let mut lines = 3u32;
        let get = SPI_GETWHEELSCROLLLINES;
        unsafe { SystemParametersInfoW(get, 0, (&raw mut lines).cast(), 0) };
        let step = fs_model::wheel_step(lines, self.style.get().px(24.0), self.size().1);
        let turned = self.wheel.get() + turn * step;
        self.wheel.set(turned % 120);
        self.scroll(self.scrolled.get() - turned / 120);
    }

    /// Has the thumbnail made at the pane's width. Until then, the one there was is stretched.
    fn fit_picture(&self) {
        let content = self.content.borrow();
        if let [item] = &content.items[..]
            && item.has_picture
            && !item.entry.is_dir
        {
            let style = self.style.get();
            let mut inside = RECT::default();
            unsafe { GetClientRect(self.window, &mut inside) };
            let space = (inside.right, style.px(BAND));
            (self.pictures).ask(&item.entry, &item.folder, style.px(PICTURE), Some(space));
        }
    }

    // ---- What Windows knows of a file ----

    fn start_reading(&self) {
        let Some(path) = self.file.borrow().as_ref().map(|file| file.path.clone()) else {
            return;
        };
        // The one that was reading, if it still is, needn't go on.
        self.process.take();
        let started = search::start_process(&[ARG, &path.to_string_lossy()]);
        let Some((_, input, output)) = started else {
            return;
        };
        self.process.replace(Some(input));
        let (window, number) = (self.window as usize, self.reading.get());
        std::thread::spawn(move || {
            // If it crashes, what it found before is still good.
            let lines = BufReader::new(output).lines().map_while(Result::ok);
            let rows = lines.filter_map(|line| fs_model::read_detail_line(&line));
            let rows = Box::into_raw(Box::new(rows.collect::<Vec<_>>()));
            unsafe {
                if PostMessageW(window as HWND, WM_DETAILS_READ, number, rows as isize) == 0 {
                    drop(Box::from_raw(rows));
                }
            }
        });
    }

    fn show_read(&self, number: usize, rows: Vec<(String, String)>) {
        if number == self.reading.get() && *self.more.borrow() != rows {
            self.more.replace(rows);
            self.changed();
        }
    }
}

/// The pane's window. Clicks on its buttons go to the main window.
pub unsafe extern "system" fn proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let with = |act: &dyn Fn(&DetailsPane)| {
        win::with_details(act);
        0
    };
    unsafe {
        match msg {
            WM_COMMAND => SendMessageW(GetParent(window), msg, wparam, lparam),
            WM_NOTIFY if (*(lparam as *const NMHDR)).code == NM_CUSTOMDRAW => {
                let draw = &*(lparam as *const NMCUSTOMDRAW);
                // Before that Windows draws the button, and then it would draw its text.
                if draw.dwDrawStage != CDDS_PREPAINT {
                    return CDRF_DODEFAULT as isize;
                }
                with(&|pane| pane.paint_button(draw));
                CDRF_SKIPDEFAULT as isize
            }
            WM_SIZE => {
                SetTimer(window, TIMER_WIDTH, WIDTH_DELAY, None);
                with(&DetailsPane::arrange)
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => with(&DetailsPane::paint),
            WM_VSCROLL => with(&|pane| pane.scroll_bar((wparam & 0xFFFF) as i32)),
            WM_MOUSEWHEEL => with(&|pane| pane.turn_wheel((wparam >> 16) as i16 as i32)),
            // It has no menu, and the main window's would be that of the folder.
            WM_CONTEXTMENU => 0,
            WM_PICTURES_READY => with(&|pane| {
                if !pane.pictures.collect().is_empty() {
                    InvalidateRect(window, null(), 0);
                }
            }),
            WM_TIMER if wparam == TIMER_READ => {
                KillTimer(window, TIMER_READ);
                with(&DetailsPane::start_reading)
            }
            WM_TIMER if wparam == TIMER_WIDTH => {
                KillTimer(window, TIMER_WIDTH);
                with(&DetailsPane::fit_picture)
            }
            WM_DETAILS_READ => {
                let rows = *Box::from_raw(lparam as *mut Vec<(String, String)>);
                with(&|pane| pane.show_read(wparam, rows.clone()))
            }
            _ => DefWindowProcW(window, msg, wparam, lparam),
        }
    }
}

const IID_IPROPERTYSTORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
const IID_IPROPERTYDESCRIPTION: GUID = GUID::from_u128(0x6f79d558_3e96_4549_a1d1_7d75d2288814);
const IID_IPROPERTYDESCRIPTIONLIST: GUID = GUID::from_u128(0x1f9fc1d0_c39b_4b26_817f_011967d3440e);

/// The argument that makes the app read a file, which comes after it, instead of opening a window.
pub const ARG: &str = "--details";

/// How long reading a file may take.
const LONGEST_READING: Duration = Duration::from_secs(30);

/// The work of the process that is started to read a file. It writes a line for each thing that
/// Windows has in its details pane for it, without what is always in this one. Other programs' code
/// does the reading, so it can crash or hang.
pub fn run(path: &Path) -> ! {
    // Without what a process does as it exits, which could wait for code that hangs.
    fn end() -> ! {
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
        std::process::exit(0)
    }
    // Wait for the input to be closed.
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        end();
    });
    std::thread::spawn(|| {
        std::thread::sleep(LONGEST_READING);
        end();
    });
    unsafe {
        // Windows says nothing of a crash.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0 {
            let _ = read_properties(path);
        }
    }
    end()
}

unsafe fn read_properties(path: &Path) -> Result<(), HRESULT> {
    unsafe {
        let name = wide_path(path);
        let item: Com = get(|out| {
            SHCreateItemFromParsingName(name.as_ptr(), null_mut(), &IID_ISHELLITEM2, out)
        })?;
        let mut which = PROPERTYKEY::default();
        crate::com::check(PSGetPropertyKeyFromName(
            w!("System.PropList.PreviewDetails"),
            &mut which,
        ))?;
        // IShellItem2::GetPropertyDescriptionList
        let get_list: unsafe extern "system" fn(
            *mut c_void,
            *const PROPERTYKEY,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(item.0, 11);
        let list = get(|out| get_list(item.0, &which, &IID_IPROPERTYDESCRIPTIONLIST, out))?;
        // IShellItem2::GetPropertyStore
        let get_store: unsafe extern "system" fn(
            *mut c_void,
            i32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(item.0, 8);
        let store = get(|out| get_store(item.0, GPS_BESTEFFORT, &IID_IPROPERTYSTORE, out))?;
        // IPropertyDescriptionList::GetCount and GetAt
        let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
            method(list.0, 3);
        let get_at: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = method(list.0, 4);
        let mut output = std::io::stdout();
        let mut count = 0;
        crate::com::check(get_count(list.0, &mut count))?;
        for index in 0..count {
            let property = get(|out| get_at(list.0, index, &IID_IPROPERTYDESCRIPTION, out));
            if let Some((label, text)) = property
                .ok()
                .and_then(|property| read_row(&property, &store))
            {
                let _ = writeln!(output, "{}", fs_model::detail_line(&label, &text));
            }
        }
    }
    Ok(())
}

/// The name of a property in the user's language, and its value in words. None if the file doesn't
/// have it.
unsafe fn read_row(property: &Com, store: &Com) -> Option<(String, String)> {
    type GetText = unsafe extern "system" fn(*mut c_void, *mut PWSTR) -> HRESULT;
    unsafe {
        // IPropertyDescription::GetCanonicalName
        let get_name: GetText = method(property.0, 4);
        let name = get_text(|out| get_name(property.0, out))?;
        if !fs_model::is_further_detail(&name) {
            return None;
        }
        let mut key = PROPERTYKEY::default();
        // IPropertyDescription::GetPropertyKey
        let get_key: unsafe extern "system" fn(*mut c_void, *mut PROPERTYKEY) -> HRESULT =
            method(property.0, 3);
        if get_key(property.0, &mut key) < 0 {
            return None;
        }
        let mut value: PROPVARIANT = std::mem::zeroed();
        // IPropertyStore::GetValue
        let get_value: unsafe extern "system" fn(
            *mut c_void,
            *const PROPERTYKEY,
            *mut PROPVARIANT,
        ) -> HRESULT = method(store.0, 5);
        // 0 is VT_EMPTY.
        if get_value(store.0, &key, &mut value) < 0 || value.Anonymous.Anonymous.vt == 0 {
            return None;
        }
        // IPropertyDescription::FormatForDisplay
        let format: unsafe extern "system" fn(
            *mut c_void,
            *const PROPVARIANT,
            i32,
            *mut PWSTR,
        ) -> HRESULT = method(property.0, 22);
        let text = get_text(|out| format(property.0, &value, PDFF_DEFAULT, out));
        PropVariantClear(&mut value);
        let text = fs_model::without_direction_marks(&text?);
        // IPropertyDescription::GetDisplayName
        let get_label: GetText = method(property.0, 6);
        let label = get_text(|out| get_label(property.0, out))?;
        (!text.is_empty()).then_some((label, text))
    }
}

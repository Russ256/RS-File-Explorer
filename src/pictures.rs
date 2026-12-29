//! The pictures in the views with big icons: a thumbnail where the shell has one, as for
//! photos, or else the item's icon, at the size asked for.
//!
//! They can take a while to make, so a thread of their own does it. The window draws an
//! item without its picture at first, and is told when more pictures are ready. Only
//! pictures of items that were drawn are ever made, and the ones drawn longest ago are
//! dropped when they take up too much memory.
//!
//! The shell's interface for this is called by vtable index (see `com.rs`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::UI::Shell::{
    SHCreateItemFromParsingName, SHGetSetSettings, SIIGBF, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
    SIIGBF_SCALEUP, SIIGBF_THUMBNAILONLY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_sys::core::{GUID, HRESULT};

use crate::com::{Com, check, create, get, method, wide_path};
use crate::fs_model::{self, Entry, premultiply, shrink};
use crate::win::bitmap_info;

/// Posted to the window when pictures it asked for are ready to be collected.
pub const WM_PICTURES_READY: u32 = WM_APP + 12;

const IID_ISHELLITEMIMAGEFACTORY: GUID = GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);

const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const LOCAL_THUMBNAIL_CACHE: GUID = GUID::from_u128(0x50ef4544_ac9f_4a8e_b21b_8a26180db13f);
const IID_ITHUMBNAILCACHE: GUID = GUID::from_u128(0xf676c15d_596a_4ce2_8234_33996f445db1);

/// How much memory the pictures may take, in bytes. More than fills a large screen.
const MEMORY_LIMIT: usize = 32 << 20;
/// How many pictures can wait to be made. The oldest requests are forgotten beyond this, as
/// they are for items that were scrolled past. They are asked for again if they are drawn.
const QUEUE_LIMIT: usize = 300;

/// The shell sometimes gives pictures with transparent parts a black background at sizes up
/// to 256 pixels, depending on which sizes were asked for before. (It keeps thumbnails it
/// has made, and spoils those.) Larger ones come out right, so files that may have such
/// parts are asked for at this size at least, and shrunk here.
const SAFE_SIZE: i32 = 257;
const MAY_BE_TRANSPARENT: &[&str] = &["png", "gif", "webp", "svg", "ico", "tif", "tiff", "psd"];

/// A 32-bit bitmap, deleted when dropped.
struct Picture {
    bitmap: HBITMAP,
    width: i32,
    height: i32,
    /// Whether it has transparent parts. Its colours are then premultiplied.
    has_alpha: bool,
    /// Whether it is a thumbnail that `Pictures::draw_large` asked for, and not an icon.
    large: bool,
}

impl Picture {
    /// Draws it `w` by `h` pixels large in the middle of a space.
    fn draw(&self, dc: HDC, space: &RECT, (w, h): (i32, i32), faded: bool) {
        unsafe {
            let from = CreateCompatibleDC(dc);
            let old = SelectObject(from, self.bitmap);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: if faded { 128 } else { 255 },
                AlphaFormat: if self.has_alpha {
                    AC_SRC_ALPHA as u8
                } else {
                    0
                },
            };
            GdiAlphaBlend(
                dc,
                (space.left + space.right - w) / 2,
                (space.top + space.bottom - h) / 2,
                w,
                h,
                from,
                0,
                0,
                self.width,
                self.height,
                blend,
            );
            SelectObject(from, old);
            DeleteDC(from);
        }
    }
}

// A GDI bitmap can be used on any thread, by one at a time.
unsafe impl Send for Picture {}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.bitmap) };
    }
}

struct Request {
    name: String,
    path: PathBuf,
    is_dir: bool,
    icon_only: bool,
    /// Whether to get a thumbnail even if File Explorer is set to show icons only.
    from_cache: bool,
    /// Whether to ask the shell for `SAFE_SIZE`.
    may_be_transparent: bool,
    size: i32,
    /// The width and height for a thumbnail, if that isn't `size`.
    large: Option<(i32, i32)>,
}

/// What the window and the thread share.
#[derive(Default)]
struct Work {
    /// The last one is made first, as it was drawn most recently.
    queue: Vec<Request>,
    /// The item whose picture is being made. Cleared if it is no longer wanted.
    making: Option<String>,
    /// None for an item the shell has no picture of.
    done: Vec<(String, Option<Picture>)>,
}

#[derive(Default)]
struct Shared {
    work: Mutex<Work>,
    wake: Condvar,
}

impl Shared {
    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The pictures of the items in the folder being shown, by the items' names.
pub struct Pictures {
    window: HWND,
    /// With when each was last drawn, on a clock that counts drawings.
    made: RefCell<HashMap<String, (Option<Picture>, u64)>>,
    clock: Cell<u64>,
    /// Whether to show icons only, never thumbnails.
    icons_only: Cell<bool>,
    /// Whether that is File Explorer's setting, which Windows follows by itself.
    shared_setting: Cell<bool>,
    /// None until the first picture is asked for, when the thread is started.
    shared: RefCell<Option<Arc<Shared>>>,
}

impl Pictures {
    pub fn new(window: HWND) -> Pictures {
        Pictures {
            window,
            made: RefCell::default(),
            clock: Cell::new(0),
            icons_only: Cell::new(false),
            shared_setting: Cell::new(true),
            shared: RefCell::default(),
        }
    }

    /// Sets whether to show icons only, never thumbnails, and whether that is File Explorer's
    /// setting (`Options::share`).
    pub fn set_icons_only(&self, icons_only: bool, shared: bool) {
        let changed = self.icons_only.replace(icons_only) != icons_only;
        if self.shared_setting.replace(shared) != shared || changed {
            // Windows' code in this process remembers File Explorer's settings, and makes no
            // thumbnails until it reads them again. This only asks it to: giving it the new
            // value would also write the others that it remembers, which may be out of date.
            unsafe { SHGetSetSettings(null_mut(), 0, 1) };
            self.clear();
        }
    }

    /// Draws an item's picture in the middle of a square, half faded if `faded`. If it
    /// isn't ready, asks for it and returns false.
    pub fn draw(&self, dc: HDC, square: &RECT, entry: &Entry, folder: &Path, faded: bool) -> bool {
        let now = self.clock.get() + 1;
        self.clock.set(now);
        let mut made = self.made.borrow_mut();
        let Some((picture, last_drawn)) = made.get_mut(&entry.name) else {
            self.ask(entry, folder, square.right - square.left, None);
            return false;
        };
        *last_drawn = now;
        let Some(picture) = picture else {
            return false;
        };
        picture.draw(dc, square, (picture.width, picture.height), faded);
        true
    }

    /// The same, but a thumbnail is made as large as fits in `space`, and only an icon keeps to
    /// `size`.
    pub fn draw_large(
        &self,
        dc: HDC,
        space: &RECT,
        size: i32,
        entry: &Entry,
        folder: &Path,
        faded: bool,
    ) -> bool {
        let large = (space.right - space.left, space.bottom - space.top);
        let made = self.made.borrow();
        let Some((picture, _)) = made.get(&entry.name) else {
            self.ask(entry, folder, size, Some(large));
            return false;
        };
        let Some(picture) = picture else {
            return false;
        };
        let own = (picture.width, picture.height);
        let shown = match picture.large {
            true => fs_model::fit_picture(own, large),
            false => own,
        };
        picture.draw(dc, space, shown, faded);
        true
    }

    /// Has an item's picture made. The one it has shows until then.
    pub fn ask(&self, entry: &Entry, folder: &Path, size: i32, large: Option<(i32, i32)>) {
        let name = &entry.name;
        let mut shared = self.shared.borrow_mut();
        let shared = shared.get_or_insert_with(|| {
            let shared = Arc::new(Shared::default());
            let (for_thread, window) = (shared.clone(), self.window as usize);
            std::thread::spawn(move || make_pictures(&for_thread, window));
            shared
        });
        let mut work = shared.work();
        if work.making.as_ref() == Some(name) || work.done.iter().any(|(done, _)| done == name) {
            return;
        }
        let request = match work.queue.iter().position(|r| r.name == *name) {
            Some(at) => work.queue.remove(at),
            None => Request {
                name: name.clone(),
                is_dir: entry.is_dir,
                icon_only: self.icons_only.get(),
                from_cache: !self.icons_only.get() && !self.shared_setting.get(),
                may_be_transparent: entry.is_dir
                    || MAY_BE_TRANSPARENT.contains(&entry.extension().as_str()),
                path: folder.join(name),
                size,
                large,
            },
        };
        work.queue.push(request);
        if work.queue.len() > QUEUE_LIMIT {
            work.queue.remove(0);
        }
        drop(work);
        shared.wake.notify_one();
    }

    /// Takes over the pictures that are ready, and returns the names of their items, which
    /// need drawing again.
    pub fn collect(&self) -> Vec<String> {
        let done = match &*self.shared.borrow() {
            Some(shared) => std::mem::take(&mut shared.work().done),
            None => Vec::new(),
        };
        let now = self.clock.get();
        let mut made = self.made.borrow_mut();
        let mut names = Vec::new();
        for (name, picture) in done {
            names.push(name.clone());
            made.insert(name, (picture, now));
        }
        let bytes = |picture: &Option<Picture>| {
            picture
                .as_ref()
                .map_or(0, |p| (p.width * p.height * 4) as usize)
        };
        let mut total: usize = made.values().map(|(picture, _)| bytes(picture)).sum();
        while total > MEMORY_LIMIT {
            let pictures = made.iter().filter(|(_, (picture, _))| picture.is_some());
            let oldest = pictures.min_by_key(|(_, (_, drawn))| *drawn);
            let Some(name) = oldest.map(|(name, _)| name.clone()) else {
                break;
            };
            total -= made.remove(&name).map_or(0, |(picture, _)| bytes(&picture));
        }
        names
    }

    /// Forgets an item's picture, as the item changed.
    pub fn forget(&self, name: &str) {
        self.made.borrow_mut().remove(name);
        if let Some(shared) = &*self.shared.borrow() {
            let mut work = shared.work();
            work.queue.retain(|request| request.name != name);
            work.done.retain(|(done, _)| done != name);
            if work.making.as_deref() == Some(name) {
                work.making = None;
            }
        }
    }

    /// Forgets every picture, for another folder or size.
    pub fn clear(&self) {
        *self.made.borrow_mut() = HashMap::new();
        if let Some(shared) = &*self.shared.borrow() {
            *shared.work() = Work::default();
        }
    }
}

/// The thread's work: makes the pictures that are asked for, for as long as the app runs.
fn make_pictures(shared: &Shared, window: usize) {
    unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) };
    let mut work = shared.work();
    loop {
        let Some(request) = work.queue.pop() else {
            work = shared
                .wake
                .wait(work)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        work.making = Some(request.name.clone());
        drop(work);
        let picture = make_picture(&request);
        work = shared.work();
        if work.making.as_ref() == Some(&request.name) {
            work.making = None;
            work.done.push((request.name, picture));
            // One message covers every picture made before it is handled.
            if work.done.len() == 1 {
                unsafe { PostMessageW(window as HWND, WM_PICTURES_READY, 0, 0) };
            }
        }
    }
}

/// An item's thumbnail or icon, no wider or higher than asked for.
fn make_picture(request: &Request) -> Option<Picture> {
    let path = wide_path(&request.path);
    unsafe {
        let factory = get(|out| {
            SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &IID_ISHELLITEMIMAGEFACTORY, out)
        })
        .ok()?;
        // IShellItemImageFactory::GetImage
        let get_image: unsafe extern "system" fn(
            *mut c_void,
            SIZE,
            SIIGBF,
            *mut HBITMAP,
        ) -> HRESULT = method(factory.0, 3);
        if let Some(large) = request.large
            && !request.icon_only
            && !request.is_dir
        {
            // Never too small, as neither side is longer than this.
            let longest = large.0.max(large.1);
            let asked = if request.may_be_transparent {
                longest.max(SAFE_SIZE)
            } else {
                longest
            };
            let fit = |bitmap| finish_large(bitmap, large);
            if request.from_cache
                && let Ok(picture) = cached_thumbnail(&factory, asked, &fit)
            {
                return picture;
            }
            let mut bitmap: HBITMAP = null_mut();
            let square = SIZE {
                cx: asked,
                cy: asked,
            };
            let made = get_image(factory.0, square, SIIGBF_THUMBNAILONLY, &mut bitmap);
            if made >= 0 && !bitmap.is_null() {
                let picture = fit(bitmap);
                DeleteObject(bitmap);
                return picture;
            }
        }
        let mut bitmap: HBITMAP = null_mut();
        let asked = if request.may_be_transparent {
            request.size.max(SAFE_SIZE)
        } else {
            request.size
        };
        if request.from_cache
            && let Ok(picture) =
                cached_thumbnail(&factory, asked, &|bitmap| finish(bitmap, request.size))
        {
            return picture;
        }
        let square = SIZE {
            cx: asked,
            cy: asked,
        };
        // A folder with a picture of what is in it comes in fixed sizes. (Small photos
        // aren't scaled up, as in Explorer.)
        let how = if request.is_dir {
            SIIGBF_SCALEUP
        } else {
            SIIGBF_RESIZETOFIT
        } | if request.icon_only {
            SIIGBF_ICONONLY
        } else {
            0
        };
        let made = get_image(factory.0, square, how, &mut bitmap);
        if made < 0 || bitmap.is_null() {
            return None;
        }
        let picture = finish(bitmap, request.size);
        DeleteObject(bitmap);
        picture
    }
}

/// An item's thumbnail from Windows' thumbnail cache, which makes it if need be. Unlike the
/// shell's pictures, it doesn't depend on File Explorer's setting. It is asked for at one size and
/// shrunk to the other by `finish`. Fails for an item without one.
unsafe fn cached_thumbnail(
    item: &Com,
    asked: i32,
    finish: &dyn Fn(HBITMAP) -> Option<Picture>,
) -> Result<Option<Picture>, HRESULT> {
    unsafe {
        let item = item.query(&IID_ISHELLITEM)?;
        let cache = create(&LOCAL_THUMBNAIL_CACHE, &IID_ITHUMBNAILCACHE)?;
        // IThumbnailCache::GetThumbnail
        let get_thumbnail: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            u32,
            u32,
            *mut *mut c_void,
            *mut u32,
            *mut c_void,
        ) -> HRESULT = method(cache.0, 3);
        const WTS_EXTRACT: u32 = 0;
        let thumbnail = get(|out| {
            get_thumbnail(
                cache.0,
                item.0,
                asked as u32,
                WTS_EXTRACT,
                out,
                null_mut(),
                null_mut(),
            )
        })?;
        // ISharedBitmap::GetSharedBitmap. The bitmap stays the thumbnail's.
        let get_bitmap: unsafe extern "system" fn(*mut c_void, *mut HBITMAP) -> HRESULT =
            method(thumbnail.0, 3);
        let mut bitmap: HBITMAP = null_mut();
        check(get_bitmap(thumbnail.0, &mut bitmap))?;
        Ok(finish(bitmap))
    }
}

/// Makes a picture no larger than `size`, ready for drawing, from what the shell gave.
unsafe fn finish(bitmap: HBITMAP, size: i32) -> Option<Picture> {
    unsafe {
        // Asked for as rows from the top down, whichever way up it is kept.
        let mut info: BITMAP = std::mem::zeroed();
        let length = size_of::<BITMAP>() as i32;
        if GetObjectW(bitmap, length, &mut info as *mut _ as *mut c_void) == 0 {
            return None;
        }
        let (mut width, mut height) = (info.bmWidth, info.bmHeight.abs());
        let mut pixels = vec![0u32; (width * height) as usize];
        let dc = GetDC(null_mut());
        let read = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut bitmap_info(width, height),
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        if read == 0 {
            return None;
        }
        let has_alpha = info.bmBitsPixel == 32 && premultiply(&mut pixels);
        if let Some((small, w, h)) = shrink(&pixels, width as usize, size as usize) {
            pixels = small;
            (width, height) = (w as i32, h as i32);
        }
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(
            null_mut(),
            &bitmap_info(width, height),
            DIB_RGB_COLORS,
            &mut bits,
            null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        Some(Picture {
            bitmap,
            width,
            height,
            has_alpha,
            large: false,
        })
    }
}

/// The same, no larger than fits in `space`.
unsafe fn finish_large(bitmap: HBITMAP, space: (i32, i32)) -> Option<Picture> {
    unsafe {
        let mut info: BITMAP = std::mem::zeroed();
        let length = size_of::<BITMAP>() as i32;
        if GetObjectW(bitmap, length, (&raw mut info).cast()) == 0 {
            return None;
        }
        let (width, height) = fs_model::fit_picture((info.bmWidth, info.bmHeight.abs()), space);
        let mut picture = finish(bitmap, width.max(height))?;
        picture.large = true;
        Some(picture)
    }
}

//! Reading folders. Kept free of UI code so it can be unit tested on any OS.

// Only the Windows UI uses these outside of tests.
#![cfg_attr(not(windows), allow(dead_code))]

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::recycle;

/// One item in a folder. Kept small on purpose: the contents pane holds one per item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The item's name in the folder, or for one that a search found, its full path. Either
    /// can be joined to the path of the folder being shown to get the item's.
    pub name: String,
    pub is_dir: bool,
    /// Hidden, so shown faded when hidden items are shown at all.
    pub hidden: bool,
    /// Found by a search inside a ZIP file or the like. Its path goes through that file, so only
    /// the shell can do anything with it.
    pub in_archive: bool,
    /// Size in bytes (0 for folders).
    pub size: u64,
    /// Last write time as a Windows FILETIME (100 ns ticks since 1601), 0 if unknown.
    pub modified: u64,
    /// Creation and last access times, in the same form.
    pub created: u64,
    pub accessed: u64,
    /// Windows file attributes; a link's own, not its target's.
    pub attributes: u32,
    /// Index into the UI's table of icons and type names, filled in by the UI.
    pub kind: u32,
}

impl Entry {
    /// Whether it is a folder on the disk, which can be gone into or have things put in it.
    pub fn is_real_folder(&self) -> bool {
        self.is_dir && !self.in_archive
    }

    /// The name without the path that a search result has. A drive's is all of "C:\\".
    pub fn file_name(&self) -> &str {
        match self.name.trim_end_matches('\\').rfind('\\') {
            Some(slash) => &self.name[slash + 1..],
            None => &self.name,
        }
    }

    /// The path of the folder that a search result is in, or "" for other items.
    pub fn folder(&self) -> &str {
        match self.name.len() - self.file_name().len() {
            0 => "",
            // A drive's root keeps its backslash.
            end if is_drive_root(&self.name[..end]) => &self.name[..end],
            end => &self.name[..end - 1],
        }
    }

    /// The lower-case extension, or "" if there is none.
    pub fn extension(&self) -> String {
        self.extension_as_named().to_lowercase()
    }

    /// The extension as it is in the name, or "" if there is none.
    pub fn extension_as_named(&self) -> &str {
        if self.is_dir {
            return "";
        }
        Path::new(self.file_name())
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
    }
}

/// The extension that Windows opens a file by, with its dot, or "" if there is none. Unlike in
/// Rust's `Path`, a file named just ".log" has one.
pub fn dotted_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot + 1 < name.len() => &name[dot..],
        _ => "",
    }
}

/// A way of showing the contents pane. The numbers are used in the saved choice, and match
/// Explorer's shortcuts (Ctrl+Shift+1 to 8), so they must not change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    ExtraLargeIcons = 1,
    LargeIcons = 2,
    MediumIcons = 3,
    SmallIcons = 4,
    List = 5,
    #[default]
    Details = 6,
    Tiles = 7,
    Content = 8,
}

impl View {
    /// Every view, in the order Explorer lists them.
    pub const ALL: [View; 8] = [
        View::ExtraLargeIcons,
        View::LargeIcons,
        View::MediumIcons,
        View::SmallIcons,
        View::List,
        View::Details,
        View::Tiles,
        View::Content,
    ];

    pub fn title(self) -> &'static str {
        match self {
            View::ExtraLargeIcons => "Extra large icons",
            View::LargeIcons => "Large icons",
            View::MediumIcons => "Medium icons",
            View::SmallIcons => "Small icons",
            View::List => "List",
            View::Details => "Details",
            View::Tiles => "Tiles",
            View::Content => "Content",
        }
    }

    pub fn from_number(number: u64) -> Option<View> {
        View::ALL.into_iter().find(|&view| view as u64 == number)
    }

    /// The size of the items' pictures at 100% scaling, or None for the views that have
    /// only the small icons.
    pub fn picture_size(self) -> Option<u16> {
        match self {
            View::ExtraLargeIcons => Some(256),
            View::LargeIcons => Some(96),
            View::MediumIcons | View::Tiles => Some(48),
            View::Content => Some(32),
            View::SmallIcons | View::List | View::Details => None,
        }
    }

    /// The size of the items' pictures in pixels, at a scaling where 1.0 is 100%. Explorer
    /// scales them all but the largest, which stay as big as Windows' largest icons.
    pub fn picture_pixels(self, scale: f32) -> Option<i32> {
        let size = self.picture_size()?;
        Some(match self {
            View::ExtraLargeIcons => i32::from(size),
            _ => (f32::from(size) * scale).round() as i32,
        })
    }

    /// The view that Ctrl and the mouse wheel change to, stopping at either end.
    pub fn zoomed(self, larger: bool) -> View {
        let number = self as u64;
        let next = if larger { number - 1 } else { number + 1 };
        View::from_number(next).unwrap_or(self)
    }
}

/// The middle of a picture `width` pixels wide, as a square of `size`. Where the picture is
/// smaller than that, the square is see-through.
pub fn centre_square(pixels: &[u32], width: usize, size: usize) -> Vec<u32> {
    let height = pixels.len() / width;
    // Where a place in the square is in the picture, along one side.
    let from = |place: usize, side: usize| {
        (place + side.saturating_sub(size) / 2).checked_sub(size.saturating_sub(side) / 2)
    };
    (0..size * size)
        .map(|i| {
            let x = from(i % size, width).filter(|&x| x < width);
            let y = from(i / size, height).filter(|&y| y < height);
            x.zip(y).map_or(0, |(x, y)| pixels[y * width + x])
        })
        .collect()
}

/// Gets a picture's pixels (alpha, red, green, blue, from the highest byte) ready to be
/// blended by Windows, which wants the colours already multiplied by the alpha. The shell
/// gives some pictures that way and others not. Returns whether to use the alpha at all.
pub fn premultiply(pixels: &mut [u32]) -> bool {
    // Some come with an alpha that was never filled in, which would hide them.
    if pixels.iter().all(|pixel| pixel >> 24 == 0) {
        return pixels.iter().all(|&pixel| pixel == 0);
    }
    let channels = |pixel: u32| [pixel >> 16 & 0xFF, pixel >> 8 & 0xFF, pixel & 0xFF];
    // Once multiplied, no colour is stronger than the alpha.
    let done = |&pixel: &u32| channels(pixel).into_iter().all(|c| c <= pixel >> 24);
    if !pixels.iter().all(done) {
        for pixel in pixels {
            let alpha = *pixel >> 24;
            let [r, g, b] = channels(*pixel).map(|c| (c * alpha + 127) / 255);
            *pixel = alpha << 24 | r << 16 | g << 8 | b;
        }
    }
    true
}

/// Shrinks a picture, `width` pixels wide and with its colours premultiplied, to fit in a
/// square of `size` pixels. Each new pixel is the average of those it stands for. Returns
/// its pixels, width and height, or None if it already fits.
pub fn shrink(pixels: &[u32], width: usize, size: usize) -> Option<(Vec<u32>, usize, usize)> {
    let height = pixels.len().checked_div(width)?;
    let longest = width.max(height);
    if longest <= size {
        return None;
    }
    let scaled = |length: usize| ((length * size + longest / 2) / longest).max(1);
    let (new_width, new_height) = (scaled(width), scaled(height));
    // The pixels that new pixel `at` of `count` covers, out of `length`.
    let covered = |at: usize, count: usize, length: usize| {
        let start = at * length / count;
        start..((at + 1) * length).div_ceil(count).min(length)
    };
    let mut result = Vec::with_capacity(new_width * new_height);
    for y in 0..new_height {
        for x in 0..new_width {
            let mut sums = [0u32; 4];
            let mut count = 0;
            for row in covered(y, new_height, height) {
                for column in covered(x, new_width, width) {
                    let pixel = pixels[row * width + column].to_be_bytes();
                    for (sum, channel) in sums.iter_mut().zip(pixel) {
                        *sum += u32::from(channel);
                    }
                    count += 1;
                }
            }
            let average = sums.map(|sum| ((sum + count / 2) / count) as u8);
            result.push(u32::from_be_bytes(average));
        }
    }
    Some((result, new_width, new_height))
}

/// The size of a picture, `width` by `height`, when it is made as large as fits in a space without
/// changing its shape.
pub fn fit_picture((width, height): (i32, i32), (most, tallest): (i32, i32)) -> (i32, i32) {
    let (width, height) = (width.max(1) as i64, height.max(1) as i64);
    let (most, tallest) = (most.max(1) as i64, tallest.max(1) as i64);
    let scaled = |length: i64, by: i64, of: i64| ((length * by + of / 2) / of).max(1) as i32;
    if width * tallest > height * most {
        (most as i32, scaled(height, most, width))
    } else {
        (scaled(width, tallest, height), tallest as i32)
    }
}

/// Shrinks a square icon, `width` pixels wide and with its colours not premultiplied, to `size`
/// pixels. None if it is no larger than that.
pub fn shrink_icon(pixels: &[u32], width: usize, size: usize) -> Option<Vec<u32>> {
    // Weighted by the alpha, or the colours of see-through pixels would show at the edges.
    let each = |pixel: &u32, change: fn(u32, u32) -> u32| {
        let alpha = pixel >> 24;
        let part = |shift: u32| change(pixel >> shift & 0xFF, alpha) << shift;
        alpha << 24 | part(16) | part(8) | part(0)
    };
    let multiply = |pixel| each(pixel, |c, alpha| (c * alpha + 127) / 255);
    let divide = |pixel| {
        each(pixel, |c, alpha| {
            (c * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255)
        })
    };
    let multiplied: Vec<u32> = pixels.iter().map(multiply).collect();
    let (shrunk, ..) = shrink(&multiplied, width, size)?;
    Some(shrunk.iter().map(divide).collect())
}

/// Shrinks an icon of Windows' largest size, `width` pixels wide, to `size` pixels, with its colours
/// premultiplied. None if it only has a picture of up to `small` pixels, in its corner.
pub fn shrink_large_icon(
    mut pixels: Vec<u32>,
    width: usize,
    small: usize,
    size: usize,
) -> Option<Vec<u32>> {
    let outside = |i: usize| i % width >= small || i / width >= small;
    if !(0..pixels.len()).any(|i| outside(i) && pixels[i] >> 24 != 0) {
        return None;
    }
    premultiply(&mut pixels);
    match shrink(&pixels, width, size) {
        Some((shrunk, ..)) => Some(shrunk),
        None => Some(pixels),
    }
}

/// Where something of a certain `size` goes, and its size, to be between `low` and `high`: moved
/// if it sticks out, and made smaller only if there isn't room for it.
pub fn fit_between(start: i32, size: i32, low: i32, high: i32) -> (i32, i32) {
    let size = size.min(high - low);
    (start.clamp(low, high - size), size)
}

/// Where a window is, in pixels on the screen, which is saved for the next one to open there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPlace {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    /// The scaling of the monitor it was on, which the size is for.
    pub dpi: i32,
    /// The rest is then where it goes when it is no longer maximized.
    pub maximized: bool,
}

impl WindowPlace {
    pub const BYTES: usize = 24;

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        let maximized = i32::from(self.maximized);
        let numbers = [
            self.left,
            self.top,
            self.width,
            self.height,
            self.dpi,
            maximized,
        ];
        let mut bytes = [0; Self::BYTES];
        for (to, number) in bytes.as_chunks_mut().0.iter_mut().zip(numbers) {
            *to = number.to_le_bytes();
        }
        bytes
    }

    /// None if it can't be what `to_bytes` made.
    pub fn from_bytes(bytes: &[u8; Self::BYTES]) -> Option<WindowPlace> {
        let number = |i: usize| {
            let at = i * 4;
            i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let place = WindowPlace {
            left: number(0),
            top: number(1),
            width: number(2),
            height: number(3),
            dpi: number(4),
            maximized: number(5) != 0,
        };
        // Windows has no larger coordinates than 16 bits hold in its messages.
        let fits = |number: i32, low: i32| (low..=0x7FFF).contains(&number);
        let whole = fits(place.left, -0x8000)
            && fits(place.top, -0x8000)
            && fits(place.width, 1)
            && fits(place.height, 1)
            && (96..=960).contains(&place.dpi);
        whole.then_some(place)
    }

    /// As large as it looks at another scaling.
    pub fn at_dpi(self, dpi: i32) -> WindowPlace {
        WindowPlace {
            width: self.width * dpi / self.dpi,
            height: self.height * dpi / self.dpi,
            dpi,
            ..self
        }
    }

    /// Moved down and to the right until it is not exactly over another window, whose corners are
    /// in `taken`.
    pub fn beside(mut self, taken: &[(i32, i32)], step: i32) -> WindowPlace {
        while step > 0 && taken.contains(&(self.left, self.top)) {
            self.left += step;
            self.top += step;
        }
        self
    }

    /// Left alone if all of it is on the screen, on one monitor or more, and otherwise made to fit
    /// between the sides of `work`. The outermost `edge` pixels don't count, as Windows leaves them
    /// transparent, and puts them off the screen when it snaps a window to a side.
    pub fn in_sight(
        self,
        edge: i32,
        work: [i32; 4],
        on_screen: &dyn Fn(i32, i32) -> bool,
    ) -> WindowPlace {
        let across = [self.left + edge, self.left + self.width - 1 - edge];
        let down = [self.top + edge, self.top + self.height - 1 - edge];
        if across
            .iter()
            .all(|&x| down.iter().all(|&y| on_screen(x, y)))
        {
            return self;
        }
        let [left, top, right, bottom] = work;
        let (left, width) = fit_between(self.left, self.width, left - edge, right + edge);
        let (top, height) = fit_between(self.top, self.height, top, bottom + edge);
        WindowPlace {
            left,
            top,
            width,
            height,
            ..self
        }
    }
}

/// A column the contents pane can show and be sorted by. The numbers are used in the
/// saved choice of columns, so they must not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name = 0,
    Modified = 1,
    Type = 2,
    Size = 3,
    Created = 4,
    Accessed = 5,
    Extension = 6,
    Attributes = 7,
    /// The folder an item is in. Only search results have it.
    Folder = 8,
    /// Whether an item in OneDrive is on this device. Only folders kept in a cloud have it.
    Status = 9,
    // Only This PC has the rest. They are about drives.
    TotalSize = 10,
    FreeSpace = 11,
    Comments = 12,
    FileSystem = 13,
    NetworkLocation = 14,
    PercentFull = 15,
    /// What Windows says of a drive, which is hardly ever anything.
    DriveStatus = 16,
    /// Only the computers and devices in Network have it.
    Workgroup = 17,
}

impl Column {
    /// Every column, in the order they are shown and listed in the headings' menu, which is that
    /// of their numbers.
    pub const ALL: [Column; 18] = [
        Column::Name,
        Column::Modified,
        Column::Type,
        Column::Size,
        Column::Created,
        Column::Accessed,
        Column::Extension,
        Column::Attributes,
        Column::Folder,
        Column::Status,
        Column::TotalSize,
        Column::FreeSpace,
        Column::Comments,
        Column::FileSystem,
        Column::NetworkLocation,
        Column::PercentFull,
        Column::DriveStatus,
        Column::Workgroup,
    ];

    /// How many of those a folder or a search can have. They come first.
    const IN_FOLDERS: usize = 10;

    /// The columns to choose from in This PC, as in Explorer. The numbers in the saved choice are
    /// places in this list, so the order must not change.
    pub const FOR_DRIVES: [Column; 9] = [
        Column::Name,
        Column::Type,
        Column::TotalSize,
        Column::FreeSpace,
        Column::Comments,
        Column::FileSystem,
        Column::NetworkLocation,
        Column::PercentFull,
        Column::DriveStatus,
    ];

    /// Those that Network always has. Its Type is called Category.
    pub const FOR_NETWORK: [Column; 4] = [
        Column::Name,
        Column::Type,
        Column::Workgroup,
        Column::NetworkLocation,
    ];

    /// Those of a computer in Network, which holds what it shares.
    pub const FOR_SERVER: [Column; 3] = [Column::Name, Column::Type, Column::Comments];

    /// The columns to choose from elsewhere, which outside of a search leave out Folder path. Status is
    /// never one: it comes and goes by itself, and can't be sorted by.
    pub fn choices(searching: bool) -> &'static [Column] {
        let end = if searching {
            Column::Status
        } else {
            Column::Folder
        };
        &Column::ALL[..end as usize]
    }

    /// Whether the contents can be sorted, grouped and filtered by it.
    pub fn can_sort(self) -> bool {
        self != Column::Status
    }

    /// The heading, with the name Explorer gives it.
    pub fn title(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Modified => "Date modified",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Created => "Date created",
            Column::Accessed => "Date accessed",
            Column::Extension => "File extension",
            Column::Attributes => "Attributes",
            Column::Folder => "Folder path",
            Column::Status | Column::DriveStatus => "Status",
            Column::TotalSize => "Total Size",
            Column::FreeSpace => "Free Space",
            Column::Comments => "Comments",
            Column::FileSystem => "File System",
            Column::NetworkLocation => "Network Location",
            Column::PercentFull => "Percent Full",
            Column::Workgroup => "Workgroup",
        }
    }

    /// The width it has until it is resized, at 100% scaling.
    fn default_width(self) -> u16 {
        match self {
            Column::Name | Column::Folder => 320,
            Column::Size | Column::Attributes => 100,
            Column::Extension | Column::TotalSize | Column::FreeSpace | Column::FileSystem => 120,
            Column::Status => 70,
            _ => 150,
        }
    }

    /// Whether it holds dates, and so has a calendar in its filter.
    pub fn is_date(self) -> bool {
        matches!(self, Column::Modified | Column::Created | Column::Accessed)
    }

    /// Whether the first click on the heading sorts newest or largest first.
    pub fn starts_descending(self) -> bool {
        use Column::*;
        self.is_date() || matches!(self, Size | TotalSize | FreeSpace | PercentFull)
    }
}

/// Which columns the contents pane shows, and their order. Name is always shown, as in
/// Explorer, but needn't come first.
///
/// Kept in five bits per column, the leftmost column in the lowest ones, each holding the
/// column's own number plus one. Zero marks the end. There is room for twelve, more than any
/// page can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns(u64);

impl Default for Columns {
    fn default() -> Columns {
        use Column::*;
        Columns::new([Name, Modified, Type, Size])
    }
}

impl Columns {
    fn new(columns: impl IntoIterator<Item = Column>) -> Columns {
        let bits = columns
            .into_iter()
            .enumerate()
            .fold(0, |bits, (i, c)| bits | (c as u64 + 1) << (5 * i));
        Columns(bits)
    }

    /// From the number saved for folders, ignoring anything in it that makes no sense.
    pub fn from_bits(bits: u64) -> Columns {
        Columns::from_saved(bits, &Column::ALL[..Column::IN_FOLDERS])
    }

    /// From the number saved for This PC.
    pub fn from_drive_bits(bits: u64) -> Columns {
        Columns::from_saved(bits, &Column::FOR_DRIVES)
    }

    /// What is saved has four bits per column, holding its place in `among` plus one.
    fn from_saved(bits: u64, among: &[Column]) -> Columns {
        let mut columns = Vec::new();
        let places = (0..u64::BITS / 4).map(|i| (bits >> (4 * i) & 0xF) as usize);
        for place in places.take_while(|&place| place != 0) {
            if let Some(&column) = among.get(place - 1)
                && !columns.contains(&column)
            {
                columns.push(column);
            }
        }
        if !columns.contains(&Column::Name) {
            columns.insert(0, Column::Name);
        }
        Columns::new(columns)
    }

    /// The number to save for folders.
    pub fn bits(self) -> u64 {
        self.to_saved(&Column::ALL[..Column::IN_FOLDERS])
    }

    /// The number to save for This PC.
    pub fn drive_bits(self) -> u64 {
        self.to_saved(&Column::FOR_DRIVES)
    }

    fn to_saved(self, among: &[Column]) -> u64 {
        let places = self
            .left_to_right()
            .filter_map(|column| among.iter().position(|&c| c == column));
        let places = places.zip(0..);
        places.fold(0, |bits, (place, i)| bits | (place as u64 + 1) << (4 * i))
    }

    /// The columns shown, in the order they are seen.
    pub fn left_to_right(self) -> impl Iterator<Item = Column> {
        (0..u64::BITS / 5)
            .map(move |i| self.0 >> (5 * i) & 0x1F)
            .take_while(|&number| number != 0)
            .filter_map(|number| Column::ALL.into_iter().find(|&c| c as u64 + 1 == number))
    }

    pub fn contains(self, column: Column) -> bool {
        self.left_to_right().any(|c| c == column)
    }

    /// The columns of the recent files on the Home page. They are always the same.
    pub fn for_home() -> Columns {
        use Column::*;
        Columns::new([Name, Accessed, Folder])
    }

    pub fn for_network() -> Columns {
        Columns::new(Column::FOR_NETWORK)
    }

    pub fn for_server() -> Columns {
        Columns::new(Column::FOR_SERVER)
    }

    /// The columns of This PC until others are picked: Explorer's.
    pub fn for_drives() -> Columns {
        use Column::*;
        Columns::new([Name, Type, TotalSize, FreeSpace])
    }

    /// The columns to show for a search, or for a folder, which may be `in_cloud`. A search
    /// always has Folder path, and a folder in the cloud Status, after Name unless it was
    /// dragged elsewhere. Otherwise they are never there.
    pub fn for_page(self, searching: bool, in_cloud: bool) -> Columns {
        let extra = match (searching, in_cloud) {
            (true, _) => Some(Column::Folder),
            (false, true) => Some(Column::Status),
            (false, false) => None,
        };
        let missing = extra.filter(|&column| !self.contains(column));
        Columns::new(self.left_to_right().flat_map(|column| {
            let comes_and_goes = matches!(column, Column::Folder | Column::Status);
            let kept = (!comes_and_goes || extra == Some(column)).then_some(column);
            let added = missing.filter(|_| column == Column::Name);
            kept.into_iter().chain(added)
        }))
    }

    /// With `column` added on the right if it wasn't shown, or hidden if it was.
    pub fn toggled(self, column: Column) -> Columns {
        if self.contains(column) {
            let rest = self.left_to_right();
            Columns::new(rest.filter(|&c| c != column || c == Column::Name))
        } else {
            Columns::new(self.left_to_right().chain([column]))
        }
    }

    /// The columns shown, by their index in the list control. This is always the order of
    /// `Column::ALL`, wherever they are seen, so Name keeps index 0, which has the icon.
    pub fn by_index(self) -> impl Iterator<Item = Column> {
        Column::ALL.into_iter().filter(move |&c| self.contains(c))
    }

    /// The column with an index in the list control.
    pub fn at(self, index: i32) -> Option<Column> {
        self.by_index().nth(usize::try_from(index).ok()?)
    }

    /// The control's index of each column, from left to right.
    pub fn order(self) -> Vec<i32> {
        self.left_to_right()
            .filter_map(|column| self.by_index().position(|c| c == column))
            .map(|index| index as i32)
            .collect()
    }

    /// The same columns put in another order, given as `order` returns it.
    pub fn reordered(self, order: &[i32]) -> Columns {
        let new = Columns::new(order.iter().filter_map(|&index| self.at(index)));
        if order.len() == self.by_index().count() && self.by_index().eq(new.by_index()) {
            new
        } else {
            self
        }
    }
}

/// The columns in the Choose Details dialog, in the order they are listed there: those that are
/// shown, from left to right, and then the others.
pub struct ColumnChoice(Vec<(Column, bool)>);

impl ColumnChoice {
    /// `choices` are the columns to choose from. Any others that are shown are listed too.
    pub fn new(columns: Columns, choices: &[Column]) -> ColumnChoice {
        let mut rows: Vec<(Column, bool)> = columns.left_to_right().map(|c| (c, true)).collect();
        let rest = choices.iter().filter(|&&column| !columns.contains(column));
        rows.extend(rest.map(|&column| (column, false)));
        ColumnChoice(rows)
    }

    /// Every column, and whether it is to be shown.
    pub fn rows(&self) -> &[(Column, bool)] {
        &self.0
    }

    /// Name is always shown, as in Explorer, and the two that come and go by themselves are when
    /// they are there.
    pub fn can_hide(&self, row: usize) -> bool {
        let column = self.0[row].0;
        !matches!(column, Column::Name | Column::Folder | Column::Status)
    }

    pub fn set_shown(&mut self, row: usize, shown: bool) {
        if shown || self.can_hide(row) {
            self.0[row].1 = shown;
        }
    }

    pub fn can_move(&self, row: usize, up: bool) -> bool {
        if up { row > 0 } else { row + 1 < self.0.len() }
    }

    /// Swaps a column with the one before or after it. Returns where it is then.
    pub fn move_row(&mut self, row: usize, up: bool) -> usize {
        if !self.can_move(row, up) {
            return row;
        }
        let to = if up { row - 1 } else { row + 1 };
        self.0.swap(row, to);
        to
    }

    /// The columns that were picked.
    pub fn columns(&self) -> Columns {
        let shown = self.0.iter().filter(|&&(_, shown)| shown);
        Columns::new(shown.map(|&(column, _)| column))
    }
}

/// The width of every column at 100% scaling, by the column's number. Those not shown keep
/// theirs for when they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widths([u16; Column::ALL.len()]);

impl Default for Widths {
    fn default() -> Widths {
        Widths::from_bytes([0; Widths::BYTES])
    }
}

impl Widths {
    pub const BYTES: usize = 2 * Column::ALL.len();
    /// How many of the bytes are for the columns that folders can have.
    pub const FOLDER_BYTES: usize = 2 * Column::IN_FOLDERS;

    /// From saved bytes, two per column. Zero, as for a column that wasn't saved, means the
    /// column's default width.
    pub fn from_bytes(bytes: [u8; Widths::BYTES]) -> Widths {
        let mut widths = Widths([0; Column::ALL.len()]);
        for column in Column::ALL {
            let i = column as usize;
            widths.0[i] = match u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]) {
                0 => column.default_width(),
                width => width,
            };
        }
        widths
    }

    pub fn to_bytes(self) -> [u8; Widths::BYTES] {
        let mut bytes = [0; Widths::BYTES];
        for (pair, width) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(self.0) {
            pair.copy_from_slice(&width.to_le_bytes());
        }
        bytes
    }

    /// A column's width in pixels.
    pub fn pixels(self, column: Column, scale: f32) -> i32 {
        (f32::from(self.0[column as usize]) * scale).round() as i32
    }

    /// Notes the width in pixels a column was given. One dragged shut keeps the width it
    /// had, so that it comes back the next time the app is started.
    pub fn set_pixels(&mut self, column: Column, pixels: i32, scale: f32) {
        if pixels > 0 {
            // `as` stops at the largest u16.
            self.0[column as usize] = ((pixels as f32 / scale).round() as u16).max(1);
        }
    }
}

/// How the contents pane shows a folder. Each folder has one of its own (see `folder_views.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderLook {
    pub view: View,
    pub sort: (Column, bool),
    pub group_by: Option<(Column, bool)>,
    pub columns: Columns,
    pub widths: Widths,
}

/// The numbers and the class that Explorer keeps for a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedView {
    pub mode: u32,
    pub logical_mode: u32,
    pub icon_size: u32,
    pub class: &'static str,
}

impl View {
    pub fn to_saved(self) -> SavedView {
        const ICONS: &str = "{0057D0E0-3573-11CF-AE69-08002B2E1262}";
        let (mode, logical_mode, icon_size, class) = match self {
            View::ExtraLargeIcons => (1, 3, 256, ICONS),
            View::LargeIcons => (1, 3, 96, ICONS),
            View::MediumIcons => (1, 3, 48, ICONS),
            View::SmallIcons => (2, 3, 16, "{089000C0-3573-11CF-AE69-08002B2E1262}"),
            View::List => (3, 4, 16, "{0E1FA5E0-3573-11CF-AE69-08002B2E1262}"),
            View::Details => (4, 1, 16, "{137E7700-3573-11CF-AE69-08002B2E1262}"),
            View::Tiles => (6, 2, 48, "{65F125E5-7BE1-4810-BA9D-D271C8432CE3}"),
            View::Content => (8, 5, 32, "{30C2C434-0889-4C8D-985D-A9F71830B0A9}"),
        };
        SavedView {
            mode,
            logical_mode,
            icon_size,
            class,
        }
    }

    /// The view closest to what Explorer saved, where icons can have any size: Ctrl and the mouse
    /// wheel change it in small steps.
    pub fn from_saved(mode: u32, icon_size: Option<u32>) -> Option<View> {
        Some(match (mode, icon_size.unwrap_or(48)) {
            (1, 176..) => View::ExtraLargeIcons,
            (1, 72..) => View::LargeIcons,
            (1, 33..) => View::MediumIcons,
            (1 | 2, _) => View::SmallIcons,
            (3, _) => View::List,
            (4, _) => View::Details,
            (6, _) => View::Tiles,
            (8, _) => View::Content,
            _ => return None,
        })
    }
}

/// What tells one of Windows' properties from the others, as it is in the registry: a GUID and a
/// number.
type PropertyKey = [u8; 20];

/// How a GUID is written, such as "{B725F130-47EF-101A-A5F1-02608C9EEBAC}", to its bytes.
fn guid_bytes(text: &str) -> Option<[u8; 16]> {
    let digits = text.strip_prefix('{')?.strip_suffix('}')?.replace('-', "");
    let number = u128::from_str_radix(&digits, 16).ok()?;
    let mut bytes = number.to_be_bytes();
    // The first three parts are numbers, kept with the lowest byte first.
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    (digits.len() == 32).then_some(bytes)
}

impl Column {
    /// The property that Explorer shows in the column. None for those that only the app's lists
    /// of drives and results have.
    pub fn property(self) -> Option<(&'static str, u32)> {
        const STORAGE: &str = "{B725F130-47EF-101A-A5F1-02608C9EEBAC}";
        Some(match self {
            Column::Name => (STORAGE, 10),
            Column::Modified => (STORAGE, 14),
            Column::Type => (STORAGE, 4),
            Column::Size => (STORAGE, 12),
            Column::Created => (STORAGE, 15),
            Column::Accessed => (STORAGE, 16),
            Column::Attributes => (STORAGE, 13),
            Column::Extension => ("{E4F10A3C-49E6-405D-8288-A23BD4EEAA6C}", 100),
            Column::Status => ("{E77E90DF-6271-4F5B-834F-2DD1F245DDA4}", 2),
            _ => return None,
        })
    }

    fn property_key(self) -> Option<PropertyKey> {
        let (guid, number) = self.property()?;
        let mut key = [0; 20];
        key[..16].copy_from_slice(&guid_bytes(guid)?);
        key[16..].copy_from_slice(&number.to_le_bytes());
        Some(key)
    }

    fn from_property_key(key: &[u8]) -> Option<Column> {
        let same = |column: &Column| column.property_key().is_some_and(|own| own == key);
        Column::ALL.into_iter().find(same)
    }

    /// The column that a folder is grouped by, from what Explorer saved.
    pub fn from_property(guid: &str, number: u32) -> Option<Column> {
        let same = |column: &Column| {
            (column.property()).is_some_and(|(g, n)| n == number && g.eq_ignore_ascii_case(guid))
        };
        Column::ALL.into_iter().find(same).filter(|c| c.can_sort())
    }
}

/// A number in what Explorer saved.
fn saved_number(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// What Explorer saves for a folder's sorting: how many columns it is sorted by, and of each the
/// property and 1, or -1 if it is descending. The app sorts by the first.
pub fn sort_to_saved((column, ascending): (Column, bool)) -> Option<Vec<u8>> {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.extend(column.property_key()?);
    let direction: i32 = if ascending { 1 } else { -1 };
    bytes.extend(direction.to_le_bytes());
    Some(bytes)
}

/// None if it makes no sense, or the app doesn't have the column.
pub fn sort_from_saved(bytes: &[u8]) -> Option<(Column, bool)> {
    if saved_number(bytes, 0)? == 0 {
        return None;
    }
    let direction = saved_number(bytes, 24)? as i32;
    let column = Column::from_property_key(&bytes[4..24])?;
    column.can_sort().then_some((column, direction >= 0))
}

/// What Explorer calls the values that tell how a folder is shown.
pub mod saved {
    pub const MODE: &str = "Mode";
    pub const LOGICAL_MODE: &str = "LogicalViewMode";
    pub const ICON_SIZE: &str = "IconSize";
    pub const VIEW_CLASS: &str = "Vid";
    pub const FLAGS: &str = "FFlags";
    pub const SORT: &str = "Sort";
    pub const COLUMNS: &str = "ColInfo";
    pub const GROUP: &str = "GroupView";
    pub const GROUP_GUID: &str = "GroupByKey:FMTID";
    pub const GROUP_NUMBER: &str = "GroupByKey:PID";
    pub const GROUP_DIRECTION: &str = "GroupByDirection";
    /// -1.
    pub const DESCENDING: u32 = u32::MAX;
}

/// Where such values are: a folder's bag, or `SavedDefaults`.
pub trait SavedValues {
    fn number(&self, name: &str) -> Option<u32>;
    fn text(&self, name: &str) -> Option<String>;
    fn bytes(&self, name: &str) -> Option<Vec<u8>>;

    /// How they say that a folder is shown. None if they don't. What is missing, or the app doesn't
    /// have, is as in `usual`.
    fn look(&self, usual: FolderLook) -> Option<FolderLook> {
        let view = View::from_saved(self.number(saved::MODE)?, self.number(saved::ICON_SIZE));
        let sort = self.bytes(saved::SORT);
        let sort = sort.and_then(|bytes| sort_from_saved(&bytes));
        let columns = self.bytes(saved::COLUMNS);
        let columns = columns.and_then(|bytes| columns_from_saved(&bytes, usual.widths));
        let (columns, widths) = columns.unwrap_or((usual.columns, usual.widths));
        let group_by = self.text(saved::GROUP_GUID);
        let group_by = match group_by.zip(self.number(saved::GROUP_NUMBER)) {
            Some((guid, number)) => Column::from_property(&guid, number).map(|column| {
                let direction = self.number(saved::GROUP_DIRECTION);
                (column, direction != Some(saved::DESCENDING))
            }),
            None => usual.group_by,
        };
        Some(FolderLook {
            view: view.unwrap_or(usual.view),
            sort: sort.unwrap_or(usual.sort),
            group_by,
            columns,
            widths,
        })
    }
}

/// How folders of one type are shown after Apply to Folders in Explorer, which keeps all the values
/// in one: a header, and a list of properties as Windows writes them. Each has the name, the kind
/// and the bytes of a value.
pub struct SavedDefaults(Vec<(String, u32, Vec<u8>)>);

impl SavedDefaults {
    pub fn new(bytes: &[u8]) -> Option<SavedDefaults> {
        // The mark of a list, and the GUID of one whose properties have names.
        const START: &[u8] =
            b"1SPS\x05\xD5\xCD\xD5\x9C\x2E\x1B\x10\x93\x97\x08\x00\x2B\x2C\xF9\xAE";
        let start = bytes.windows(START.len()).position(|part| part == START)?;
        let mut rest = &bytes[start + START.len()..];
        let mut values = Vec::new();
        // The list ends with a length of 0.
        while let Some(length @ 1..) = saved_number(rest, 0) {
            let value = rest.get(4..length as usize)?;
            let name_end = 5 + saved_number(value, 0)? as usize;
            let name = saved_text(value.get(5..name_end)?);
            let kind = saved_number(value, name_end)?;
            values.push((name, kind, value[name_end + 4..].to_vec()));
            rest = &rest[length as usize..];
        }
        Some(SavedDefaults(values))
    }

    fn value(&self, name: &str, kind: u32) -> Option<&[u8]> {
        let mut values = self.0.iter();
        let value = values.find(|value| value.0 == name && value.1 == kind)?;
        Some(&value.2)
    }
}

/// Text in what Explorer saved, up to its end or the first 0.
fn saved_text(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks()
        .0
        .iter()
        .map(|two| u16::from_le_bytes(*two));
    let units: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
    String::from_utf16_lossy(&units)
}

/// What starts with its length, and where it ends.
fn saved_part(bytes: &[u8]) -> Option<(&[u8], usize)> {
    let end = 4 + saved_number(bytes, 0)? as usize;
    Some((bytes.get(4..end)?, end))
}

// The kinds are Windows' VT_UI4, VT_BSTR and VT_STREAM.
impl SavedValues for SavedDefaults {
    fn number(&self, name: &str) -> Option<u32> {
        saved_number(self.value(name, 19)?, 0)
    }

    fn text(&self, name: &str) -> Option<String> {
        Some(saved_text(saved_part(self.value(name, 8)?)?.0))
    }

    /// The bytes come after a name of their own, which is filled up to a multiple of four.
    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        let value = self.value(name, 66)?;
        let start = saved_part(value)?.1.next_multiple_of(4);
        Some(saved_part(value.get(start..)?)?.0.to_vec())
    }
}

/// What Explorer would probably take a folder for, which it finds out when it is first there: the
/// name of a type of folder, from those that the files in it belong in, if they are known.
pub fn likely_folder_type(files: &[Option<&'static str>]) -> &'static str {
    let most = |name: &&str| {
        let count = files.iter().filter(|file| **file == Some(*name)).count();
        count * 2 > files.len()
    };
    let types = ["Documents", "Pictures", "Music", "Videos"];
    types.into_iter().find(most).unwrap_or("Generic")
}

/// What Explorer's list of a folder's columns starts with: a mark, its version, how many columns
/// there are and how long each is. Then follow the property and width of each.
const COLUMNS_MARK: u32 = 0xFDDF_DFFD;
const COLUMNS_VERSION: u32 = 0x10;
const COLUMNS_START: usize = 24;
const COLUMN_LENGTH: usize = 24;

/// The columns in Explorer's list, each as it is saved. None if it isn't such a list.
fn saved_columns(bytes: &[u8]) -> Option<&[[u8; COLUMN_LENGTH]]> {
    let is_list = saved_number(bytes, 0)? == COLUMNS_MARK
        && saved_number(bytes, 4)? == COLUMNS_VERSION
        && saved_number(bytes, 20)? == COLUMN_LENGTH as u32;
    let count = saved_number(bytes, 16)? as usize;
    let columns = bytes.get(COLUMNS_START..)?.as_chunks().0;
    is_list.then(|| columns.get(..count)).flatten()
}

/// The columns that Explorer saved for a folder, without those the app doesn't have. The columns
/// that aren't there keep the width they have in `widths`.
pub fn columns_from_saved(bytes: &[u8], mut widths: Widths) -> Option<(Columns, Widths)> {
    let mut columns = Vec::new();
    for saved in saved_columns(bytes)? {
        let Some(column) = Column::from_property_key(&saved[..20]) else {
            continue;
        };
        if !columns.contains(&column) {
            columns.push(column);
            let width = saved_number(saved, 20)?.min(u16::MAX.into());
            widths.set_pixels(column, width as i32, 1.0);
        }
    }
    if !columns.contains(&Column::Name) {
        columns.insert(0, Column::Name);
    }
    Some((Columns::new(columns), widths))
}

/// The columns as Explorer saves them. Those in `old`, what was saved before, that the app doesn't
/// have are kept, each after the column that it came after.
pub fn columns_to_saved(old: &[u8], columns: Columns, widths: Widths) -> Vec<u8> {
    let mut list: Vec<[u8; COLUMN_LENGTH]> = Vec::new();
    for column in columns.left_to_right() {
        if let Some(key) = column.property_key() {
            let mut saved = [0; COLUMN_LENGTH];
            saved[..20].copy_from_slice(&key);
            saved[20..].copy_from_slice(&u32::from(widths.0[column as usize]).to_le_bytes());
            list.push(saved);
        }
    }
    let old = saved_columns(old).unwrap_or_default();
    for (index, saved) in old.iter().enumerate() {
        if Column::from_property_key(&saved[..20]).is_some() {
            continue;
        }
        // The one before it may be gone, but then the one before that will do.
        let place = old[..index].iter().rev().find_map(|before| {
            let same = |now: &[u8; COLUMN_LENGTH]| now[..20] == before[..20];
            Some(list.iter().position(same)? + 1)
        });
        list.insert(place.unwrap_or(0), *saved);
    }
    let start = [
        COLUMNS_MARK,
        COLUMNS_VERSION,
        0,
        0,
        list.len() as u32,
        COLUMN_LENGTH as u32,
    ];
    let mut bytes: Vec<u8> = start.into_iter().flat_map(u32::to_le_bytes).collect();
    bytes.extend(list.as_flattened());
    bytes
}

/// The letters Explorer shows for an item's Windows file attributes, e.g. "RHA".
pub fn attribute_letters(attributes: u32) -> String {
    const LETTERS: [(u32, char); 14] = [
        (0x1, 'R'),      // read-only
        (0x2, 'H'),      // hidden
        (0x4, 'S'),      // system
        (0x10, 'D'),     // folder
        (0x20, 'A'),     // ready for archiving
        (0x80, 'N'),     // none of the others
        (0x100, 'T'),    // temporary
        (0x400, 'L'),    // link, or a cloud file's placeholder
        (0x800, 'C'),    // compressed
        (0x1000, 'O'),   // offline
        (0x2000, 'I'),   // left out of the search index
        (0x4000, 'E'),   // encrypted
        (0x80000, 'P'),  // always kept on this device
        (0x100000, 'U'), // online only
    ];
    LETTERS
        .iter()
        .filter(|(bit, _)| attributes & bit != 0)
        .map(|&(_, letter)| letter)
        .collect()
}

/// How an item in OneDrive, or another cloud that works with Windows as it does, is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudStatus {
    /// Downloaded when it is opened.
    OnlineOnly,
    /// Downloaded, until space is freed up.
    Available,
    /// To be kept on this device.
    AlwaysAvailable,
    /// Being uploaded or downloaded, or waiting to be.
    Syncing,
    Error,
    Warning,
    /// Left out of the cloud.
    Excluded,
}

/// The file attribute of what is always kept on this device.
pub const PINNED: u32 = 0x80000;
/// That of what is to be online only.
pub const UNPINNED: u32 = 0x100000;
/// That of a file whose contents, or part of them, aren't on this device.
const RECALL_ON_DATA_ACCESS: u32 = 0x400000;

/// Whether reading a file would first download it. Only folders are read otherwise.
pub fn is_online_only(attributes: u32) -> bool {
    attributes & RECALL_ON_DATA_ACCESS != 0
}

/// Whether a folder may have an icon of its own. Windows only looks for one in folders that are
/// read-only or system, which otherwise means nothing for a folder.
pub fn may_have_own_icon(folder: u32) -> bool {
    const READ_ONLY: u32 = 0x1;
    const SYSTEM: u32 = 0x4;
    folder & (READ_ONLY | SYSTEM) != 0
}

impl CloudStatus {
    /// From Windows' own System.StorageProviderState property.
    pub fn from_state(state: u32) -> Option<CloudStatus> {
        Some(match state {
            1 => CloudStatus::OnlineOnly,
            2 => CloudStatus::Available,
            3 => CloudStatus::AlwaysAvailable,
            4..=6 | 10 => CloudStatus::Syncing,
            7 => CloudStatus::Error,
            8 => CloudStatus::Warning,
            9 => CloudStatus::Excluded,
            _ => return None,
        })
    }

    /// What the file attributes say for certain. They don't tell whether a file has been
    /// uploaded yet, nor whether what is in a folder is on this device.
    pub fn from_attributes(attributes: u32) -> Option<CloudStatus> {
        if is_online_only(attributes) || attributes & UNPINNED != 0 {
            Some(CloudStatus::OnlineOnly)
        } else {
            (attributes & PINNED != 0).then_some(CloudStatus::AlwaysAvailable)
        }
    }

    /// What to show until the shell has been asked, or if it has no answer. A file that is on this
    /// device has most likely been uploaded too. There is no telling for a folder, unless it is
    /// set to be kept or not.
    pub fn likely(is_dir: bool, attributes: u32) -> Option<CloudStatus> {
        CloudStatus::from_attributes(attributes)
            .or_else(|| (!is_dir).then_some(CloudStatus::Available))
    }

    /// In Explorer's words.
    pub fn text(self) -> &'static str {
        match self {
            CloudStatus::OnlineOnly => "Available when online",
            CloudStatus::Available => "Available on this device",
            CloudStatus::AlwaysAvailable => "Always available on this device",
            CloudStatus::Syncing => "Sync pending",
            CloudStatus::Error => "Sync error",
            CloudStatus::Warning => "Sync warning",
            CloudStatus::Excluded => "Excluded from sync",
        }
    }
}

/// What the right-click menu offers for items in the cloud, given their attributes: whether all
/// are always kept on this device already, and whether there may be space to free up.
pub fn cloud_choices(attributes: &[u32]) -> (bool, bool) {
    let all_kept = attributes.iter().all(|a| a & PINNED != 0);
    // One to be kept can be waiting to be downloaded, which this calls off.
    let any_here =
        (attributes.iter()).any(|&a| a & UNPINNED == 0 && (!is_online_only(a) || a & PINNED != 0));
    (all_kept, any_here)
}

/// Whether a folder is where Windows shows the files of a phone that is linked to this computer,
/// `C:\Users\<user>\CrossDevice\<phone>`. Windows adds that to Explorer as if it were a cloud, but
/// it stays empty until the phone allows access, which only Explorer asks for.
pub fn is_phone_folder(path: &str) -> bool {
    let above = path.trim_end_matches('\\').rsplit('\\').nth(1);
    above.is_some_and(|name| name.eq_ignore_ascii_case("CrossDevice"))
}

/// The names that lead from `folder` to `path`, if it is that folder or in it. Upper and lower
/// case are the same.
pub fn names_under(path: &Path, folder: &Path) -> Option<Vec<String>> {
    let mut names = path.components();
    for wanted in folder.components() {
        let name = names.next()?;
        let same = cmp_ignore_case(
            &name.as_os_str().to_string_lossy(),
            &wanted.as_os_str().to_string_lossy(),
        );
        if same.is_ne() {
            return None;
        }
    }
    let name = |name: std::path::Component| name.as_os_str().to_string_lossy().into_owned();
    Some(names.map(name).collect())
}

/// The folder whose list of folders is out of date after the shell told of a change to `path`: the
/// one that holds it, or if anything in it can have changed (`whole`), that folder itself.
pub fn changed_folder(path: PathBuf, whole: bool) -> Option<PathBuf> {
    match whole {
        true => Some(path),
        false => path.parent().map(Path::to_path_buf),
    }
}

/// Whether a cloud's folder is one of OneDrive's, which are always called "OneDrive" or, for work
/// accounts, "OneDrive - Contoso". In the navigation pane they can have other names.
pub fn is_onedrive(folder: &Path) -> bool {
    let name = folder.file_name().map(|name| name.to_string_lossy());
    name.is_some_and(|name| name == "OneDrive" || name.starts_with("OneDrive - "))
}

/// The address bar's parts for a cloud's folder and those that lead from it to the one being
/// shown (see `names_under`), as in Explorer: "OneDrive", "Ann - Personal", "Papers". "OneDrive",
/// which stands for all its accounts, has the path of this one, and is left out if the name says
/// it already.
pub fn cloud_crumbs(cloud: &str, folder: &Path, names: Vec<String>) -> Vec<(String, PathBuf)> {
    let mut crumbs = Vec::new();
    if is_onedrive(folder) && !cloud.starts_with("OneDrive") {
        crumbs.push(("OneDrive".to_owned(), folder.to_path_buf()));
    }
    let mut path = folder.to_path_buf();
    crumbs.push((cloud.to_owned(), path.clone()));
    for name in names {
        path.push(&name);
        crumbs.push((name, path.clone()));
    }
    crumbs
}

pub fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    // Most names are plain letters, which are much faster to compare as bytes. The rest, from
    // the first character that isn't, goes the long way.
    let ascii = |(x, y): &(u8, u8)| x.is_ascii() && y.is_ascii();
    let mut plain = 0;
    for (x, y) in a.bytes().zip(b.bytes()).take_while(ascii) {
        match x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()) {
            Ordering::Equal => plain += 1,
            order => return order,
        }
    }
    let (a, b) = (&a[plain..], &b[plain..]);
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// Sorts a folder's items by a column. Folders always stay above files, as in Explorer;
/// items that tie on the column are kept in name order.
pub fn sort_entries<'k>(
    entries: &mut [Entry],
    by: Column,
    ascending: bool,
    // Not `impl Fn`, which would put the code that sorts in the program once for each caller.
    type_name: &dyn Fn(&Entry) -> &'k str,
    drives: &[Drive],
) {
    let drive = |entry: &Entry| Drive::of(entry, drives);
    let space = |entry: &Entry| drive(entry).and_then(|drive| drive.space);
    let text = |entry: &Entry| drive(entry).map_or("", |drive| drive.text(by));
    entries.sort_by(|a, b| {
        let column = match by {
            Column::Name => cmp_ignore_case(a.file_name(), b.file_name()),
            Column::Modified => a.modified.cmp(&b.modified),
            Column::Type => cmp_ignore_case(type_name(a), type_name(b)),
            Column::Size => a.size.cmp(&b.size),
            Column::Created => a.created.cmp(&b.created),
            Column::Accessed => a.accessed.cmp(&b.accessed),
            Column::Extension => cmp_ignore_case(a.extension_as_named(), b.extension_as_named()),
            Column::Attributes => {
                attribute_letters(a.attributes).cmp(&attribute_letters(b.attributes))
            }
            Column::Folder => cmp_ignore_case(a.folder(), b.folder()),
            Column::Status => Ordering::Equal,
            Column::TotalSize => space(a).map(|s| s.total).cmp(&space(b).map(|s| s.total)),
            Column::FreeSpace => space(a).map(|s| s.free).cmp(&space(b).map(|s| s.free)),
            Column::PercentFull => {
                let used = |entry: &Entry| space(entry).map(|s| s.used_of(PARTS));
                used(a).cmp(&used(b))
            }
            Column::Comments
            | Column::FileSystem
            | Column::NetworkLocation
            | Column::DriveStatus
            | Column::Workgroup => cmp_ignore_case(text(a), text(b)),
        };
        let column = if ascending { column } else { column.reverse() };
        b.is_dir
            .cmp(&a.is_dir)
            .then(column)
            .then_with(|| cmp_ignore_case(a.file_name(), b.file_name()))
    });
}

/// How finely `sort_entries` tells drives apart by how full they are.
const PARTS: u64 = 1 << 32;

/// How big a drive is, and how much of that is free, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

impl Space {
    /// How much of `whole` is used, if the drive is as big as that: a bar's length, or 100.
    pub fn used_of(self, whole: u64) -> u64 {
        let used = u128::from(self.total.saturating_sub(self.free));
        let total = u128::from(self.total.max(1));
        ((used * u128::from(whole) + total / 2) / total) as u64
    }

    /// Whether to show it in red, as Explorer does when less than a tenth is free.
    pub fn is_nearly_full(self) -> bool {
        self.free < self.total / 10
    }

    /// "25.8 GB free of 149 GB"
    pub fn text(self) -> String {
        format!(
            "{} free of {}",
            format_bytes(self.free),
            format_bytes(self.total)
        )
    }
}

/// What This PC shows of a drive, beyond its name and type. The texts are also those of what is
/// in Network, by the names of the entries there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drive {
    /// "C:\\", as its entry is named.
    pub root: String,
    pub is_network: bool,
    /// None if it isn't known yet, or if there is no disk in it.
    pub space: Option<Space>,
    pub file_system: String,
    pub network_location: String,
    pub comments: String,
    pub status: String,
    pub workgroup: String,
}

impl Drive {
    /// The drive that an entry stands for, if it is one.
    pub fn of<'d>(entry: &Entry, drives: &'d [Drive]) -> Option<&'d Drive> {
        drives.iter().find(|drive| drive.root == entry.name)
    }

    /// What it has in a column that holds a text.
    fn text(&self, column: Column) -> &str {
        match column {
            Column::Comments => &self.comments,
            Column::FileSystem => &self.file_system,
            Column::NetworkLocation => &self.network_location,
            Column::DriveStatus => &self.status,
            Column::Workgroup => &self.workgroup,
            _ => "",
        }
    }

    /// What it has in any of the columns that only This PC has.
    pub fn cell(&self, column: Column) -> String {
        match (column, self.space) {
            (Column::TotalSize, Some(space)) => format_bytes(space.total),
            (Column::FreeSpace, Some(space)) => format_bytes(space.free),
            (Column::PercentFull, Some(space)) => format!("{}%", space.used_of(100)),
            _ => self.text(column).to_owned(),
        }
    }

    /// The choice in a column's filter that it belongs to.
    fn group(&self, column: Column) -> Group {
        match (column, self.space) {
            (Column::TotalSize, Some(space)) => total_size_group(space.total),
            (Column::FreeSpace, Some(space)) => free_space_group(space.free),
            (Column::PercentFull, Some(space)) => match space.used_of(100) as u8 {
                100.. => Group::new(10, "100%"),
                percent => {
                    let tens = percent / 10;
                    Group::new(tens, format!("{}% - {}%", tens * 10, tens * 10 + 9))
                }
            },
            _ => match self.text(column) {
                "" => Group::unspecified(),
                text => Group::new(0, text),
            },
        }
    }
}

/// A choice in a column's filter: the items that share a value, such as a type, or fall in
/// the same range, such as "Last week". The names and ranges are Explorer's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Group {
    /// Where it comes in the list of choices. Those with the same rank go by label.
    rank: u8,
    pub label: String,
}

impl Group {
    fn new(rank: u8, label: impl Into<String>) -> Group {
        let label = label.into();
        Group { rank, label }
    }

    /// Puts groups of a column's items in order. Those with no value come first, and dates
    /// go from old to new.
    fn cmp_in(&self, other: &Group, column: Column) -> Ordering {
        let place = |group: &Group| match group.rank {
            u8::MAX => 0,
            // Listed from new to old in the filters.
            rank if column.is_date() => u8::MAX - rank,
            rank => rank + 1,
        };
        place(self)
            .cmp(&place(other))
            .then_with(|| cmp_ignore_case(&self.label, &other.label))
            .then_with(|| self.label.cmp(&other.label))
    }

    /// For items that have no value in the column, such as a folder's size.
    fn unspecified() -> Group {
        Group::new(u8::MAX, "Unspecified")
    }
}

/// Items next to each other in the contents pane that are in the same group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRun {
    pub label: String,
    /// The index of the first.
    pub start: usize,
    pub count: usize,
}

impl GroupRun {
    /// The index after the last.
    pub fn end(&self) -> usize {
        self.start + self.count
    }
}

/// The sizes that groups in columns are laid out by, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSizes {
    /// How wide an item is, and the space before it in its column.
    pub item: i32,
    pub indent: i32,
    /// From the top of one item to the next.
    pub row: i32,
    /// Between columns of the same group, and between groups.
    pub column_gap: i32,
    pub group_gap: i32,
    /// Before the first group.
    pub left: i32,
    /// How far down the first item of a group is, below the heading.
    pub top: i32,
    /// The size of the pane, and how much of its height a scroll bar takes if one is needed.
    pub width: i32,
    pub height: i32,
    pub scroll_bar: i32,
}

/// Groups side by side, each with its items in columns under its heading, as the list view
/// has them. Places are from the top left of the contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupColumns {
    sizes: ColumnSizes,
    /// How many items a column holds.
    rows: usize,
    /// The first item of each group, and the group's left and right.
    groups: Vec<(usize, i32, i32)>,
    /// The left of the items in the last column of all, and how much further than their end
    /// their group goes, if its heading is wider.
    last_column: (i32, i32),
}

impl GroupColumns {
    /// Lays out groups. `headings` is how wide the heading of each has to be.
    pub fn new(runs: &[GroupRun], headings: &[i32], sizes: ColumnSizes) -> GroupColumns {
        let fit = |height: i32| {
            let rows = ((height - sizes.top) / sizes.row.max(1)).max(1) as usize;
            let mut left = sizes.left;
            let mut groups = Vec::with_capacity(runs.len());
            let mut last_column = (0, 0);
            for (run, &heading) in runs.iter().zip(headings) {
                let columns = run.count.div_ceil(rows).max(1) as i32;
                let column = sizes.indent + sizes.item + sizes.column_gap;
                let items = columns * column - sizes.column_gap;
                let right = left + items.max(heading);
                groups.push((run.start, left, right));
                let end = left + items;
                last_column = (end - sizes.item, right - end);
                left = right + sizes.group_gap;
            }
            GroupColumns {
                sizes,
                rows,
                groups,
                last_column,
            }
        };
        let whole = fit(sizes.height);
        match whole.groups.last() {
            Some(&(_, _, right)) if right > sizes.width => fit(sizes.height - sizes.scroll_bar),
            _ => whole,
        }
    }

    /// The left and top of an item.
    pub fn place(&self, index: usize) -> (i32, i32) {
        let after = self.groups.partition_point(|&(start, ..)| start <= index);
        let Some(&(start, left, _)) = after.checked_sub(1).and_then(|i| self.groups.get(i)) else {
            return (0, 0);
        };
        let ColumnSizes {
            item, indent, row, ..
        } = self.sizes;
        let place = |n: usize| ((n - start) / self.rows, (n - start) % self.rows);
        let (across, down) = place(index);
        (
            left + indent + across as i32 * (indent + item + self.sizes.column_gap),
            self.sizes.top + down as i32 * row,
        )
    }

    /// The left and top of an item if there were no headings, nor space before the first
    /// group. The last still end where the last group does.
    pub fn place_without_headings(&self, index: usize) -> (i32, i32) {
        let (x, y) = self.place(index);
        let (last, extra) = self.last_column;
        let x = if x == self.sizes.left + self.sizes.indent {
            0
        } else if x == last {
            x + extra
        } else {
            x
        };
        (x, y - self.sizes.top)
    }

    /// The left of the column an item is in, with the space before it.
    pub fn column_left(&self, index: usize) -> i32 {
        let left = self.place(index).0 - self.sizes.indent;
        if left == self.sizes.left { 0 } else { left }
    }

    /// How far down the first items are.
    pub fn top(&self) -> i32 {
        self.sizes.top
    }

    /// The left and right of each group.
    pub fn spans(&self) -> impl Iterator<Item = (i32, i32)> {
        self.groups.iter().map(|&(_, left, right)| (left, right))
    }

    /// The group whose heading is at a point.
    pub fn heading_at(&self, x: i32, y: i32) -> Option<usize> {
        let mut spans = self.spans();
        let group = spans.position(|(left, right)| (left..right).contains(&x))?;
        (0..self.sizes.top).contains(&y).then_some(group)
    }
}

/// The first and last of the days picked in a date column's calendar, counted from
/// 1 January 1601.
pub type Days = (i64, i64);

/// What it takes to put items in groups, beyond the items themselves.
pub struct Grouping<'d, T, D> {
    /// What is known of the drives, for This PC.
    pub drives: &'d [Drive],
    /// An item's type name.
    pub type_name: T,
    /// The local day a FILETIME falls on, counted from 1 January 1601, a Monday.
    pub local_day: D,
    pub today: i64,
    /// The day the user's weeks start on, where 0 is Monday.
    pub first_weekday: i64,
}

impl<'k, T: Fn(&Entry) -> &'k str, D: Fn(u64) -> Option<i64>> Grouping<'_, T, D> {
    /// The choice in a column's filter that an item belongs to.
    pub fn group(&self, entry: &Entry, column: Column) -> Group {
        match column {
            Column::Name => name_group(entry.file_name()),
            Column::Modified | Column::Created | Column::Accessed => self.date_group(entry, column),
            Column::Type => Group::new(0, (self.type_name)(entry)),
            Column::Size if entry.is_dir => Group::unspecified(),
            Column::Size => size_group(entry.size),
            Column::Extension => match entry.extension() {
                extension if extension.is_empty() => Group::unspecified(),
                extension => Group::new(0, format!(".{extension}")),
            },
            Column::Attributes => match attribute_letters(entry.attributes) {
                letters if letters.is_empty() => Group::unspecified(),
                letters => Group::new(0, letters),
            },
            Column::Folder => Group::new(0, entry.folder()),
            Column::Status => Group::unspecified(),
            Column::TotalSize
            | Column::FreeSpace
            | Column::Comments
            | Column::FileSystem
            | Column::NetworkLocation
            | Column::PercentFull
            | Column::DriveStatus
            | Column::Workgroup => {
                let drive = Drive::of(entry, self.drives);
                drive.map_or_else(Group::unspecified, |drive| drive.group(column))
            }
        }
    }

    /// The group that an item is under when the contents pane is grouped by a column. It is that
    /// of the filter, except that drives are not grouped by their exact type, as in Explorer.
    fn heading(&self, entry: &Entry, column: Column) -> Group {
        match Drive::of(entry, self.drives) {
            Some(drive) if column == Column::Type && is_drive_root(&drive.root) => {
                match drive.is_network {
                    false => Group::new(0, "Devices and drives"),
                    true => Group::new(1, "Network locations"),
                }
            }
            _ => self.group(entry, column),
        }
    }

    /// The day of an item's date in a column, if it has one there.
    fn day(&self, entry: &Entry, column: Column) -> Option<i64> {
        let time = match column {
            Column::Modified => entry.modified,
            Column::Created => entry.created,
            Column::Accessed => entry.accessed,
            _ => 0,
        };
        (time != 0).then(|| (self.local_day)(time)).flatten()
    }

    fn date_group(&self, entry: &Entry, column: Column) -> Group {
        let Some(day) = self.day(entry, column) else {
            return Group::unspecified();
        };
        let today = self.today;
        let week = today - (today - self.first_weekday).rem_euclid(7);
        let months_ago = month_number(today) - month_number(day);
        let (rank, label) = if day > today {
            (0, "In the future")
        } else if day == today {
            (1, "Today")
        } else if day == today - 1 {
            (2, "Yesterday")
        } else if day >= week {
            (3, "Earlier this week")
        } else if day >= week - 7 {
            (4, "Last week")
        } else if months_ago == 0 {
            (5, "Earlier this month")
        } else if months_ago == 1 {
            (6, "Last month")
        } else if month_number(day) / 12 == month_number(today) / 12 {
            (7, "Earlier this year")
        } else {
            (8, "A long time ago")
        };
        Group::new(rank, label)
    }

    /// Brings items that are already sorted together by their groups in a column. Within a
    /// group they stay in the order they were in.
    pub fn sort_groups(&self, entries: &mut Vec<Entry>, column: Column, ascending: bool) {
        let mut members: HashMap<Group, Vec<Entry>> = HashMap::new();
        for entry in entries.drain(..) {
            let group = self.heading(&entry, column);
            members.entry(group).or_default().push(entry);
        }
        let mut groups: Vec<Group> = members.keys().cloned().collect();
        sort_group_list(&mut groups, &|a, b| {
            let order = a.cmp_in(b, column);
            if ascending { order } else { order.reverse() }
        });
        for group in groups {
            entries.extend(members.remove(&group).into_iter().flatten());
        }
    }

    /// Where the groups are in items sorted by `sort_groups`.
    pub fn runs(&self, entries: &[Entry], column: Column) -> Vec<GroupRun> {
        let mut runs: Vec<GroupRun> = Vec::new();
        for (start, entry) in entries.iter().enumerate() {
            let label = self.heading(entry, column).label;
            match runs.last_mut() {
                Some(run) if run.label == label => run.count += 1,
                _ => runs.push(GroupRun {
                    label,
                    start,
                    count: 1,
                }),
            }
        }
        runs
    }

    /// The choices to list in a column's filter: the groups that `entries` fall in, and
    /// those already ticked, so that they can be unticked even if their items are gone.
    pub fn choices<'e>(
        &self,
        entries: impl Iterator<Item = &'e Entry>,
        column: Column,
        filters: &Filters,
    ) -> Vec<Group> {
        let mut groups: HashSet<Group> = entries.map(|e| self.group(e, column)).collect();
        groups.extend(filters.ticked(column).iter().cloned());
        let mut groups: Vec<Group> = groups.into_iter().collect();
        sort_group_list(&mut groups, &|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| cmp_ignore_case(&a.label, &b.label))
        });
        groups
    }
}

/// One function for both orders, so that the code that sorts is in the program only once.
fn sort_group_list(groups: &mut [Group], order: &dyn Fn(&Group, &Group) -> Ordering) {
    groups.sort_by(order);
}

fn name_group(name: &str) -> Group {
    let first = name.chars().next().unwrap_or_default().to_ascii_uppercase();
    let (rank, label) = match first {
        '0'..='9' => (0, "0 - 9"),
        'A'..='H' => (1, "A - H"),
        'I'..='P' => (2, "I - P"),
        'Q'..='Z' => (3, "Q - Z"),
        _ => (4, "Other"),
    };
    Group::new(rank, label)
}

fn size_group(bytes: u64) -> Group {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    let (rank, label) = match bytes {
        0 => (0, "Empty (0 KB)"),
        _ if bytes <= 16 * KB => (1, "Tiny (0 - 16 KB)"),
        _ if bytes <= MB => (2, "Small (16 KB - 1 MB)"),
        _ if bytes <= 128 * MB => (3, "Medium (1 - 128 MB)"),
        _ if bytes <= GB => (4, "Large (128 MB - 1 GB)"),
        _ if bytes <= 4 * GB => (5, "Huge (1 - 4 GB)"),
        _ => (6, "Gigantic (> 4 GB)"),
    };
    Group::new(rank, label)
}

/// Explorer's groups for the Total Size column, with its names for them.
fn total_size_group(bytes: u64) -> Group {
    const GB: u64 = 1 << 30;
    let (rank, label) = match bytes {
        0 => (0, "0 GB"),
        _ if bytes <= 16 * GB => (1, "0 - 16 GB"),
        _ if bytes <= 80 * GB => (2, "16 - 80 GB"),
        _ if bytes <= 250 * GB => (3, "80 - 250 GB"),
        _ if bytes <= 500 * GB => (4, "250 - 500 GB"),
        _ if bytes <= 1024 * GB => (5, "500 GB - 1 TB"),
        _ => (6, "> 1 TB"),
    };
    Group::new(rank, label)
}

/// Explorer's groups for the Free Space column. Explorer calls the last limit 120 GB, but it is 128.
fn free_space_group(bytes: u64) -> Group {
    const GB: u64 = 1 << 30;
    let (rank, label) = match bytes {
        0 => (0, "Full"),
        _ if bytes <= 2 * GB => (1, "Tiny (0 - 2 GB)"),
        _ if bytes <= 10 * GB => (2, "Small (2 - 10 GB)"),
        _ if bytes <= 40 * GB => (3, "Medium (10 - 40 GB)"),
        _ if bytes <= 80 * GB => (4, "Large (40 - 80 GB)"),
        _ if bytes <= 128 * GB => (5, "Huge (80 - 128 GB)"),
        _ => (6, "Gigantic (> 128 GB)"),
    };
    Group::new(rank, label)
}

/// The month a day (counted from 1 January 1601) is in, counted from January of year 0.
fn month_number(day: i64) -> i64 {
    // Counts in years that start in March, so that a leap day comes last, and in the
    // 400-year cycles that the calendar repeats in. 1 March 1600 was 306 days earlier.
    let day = day + 306;
    let cycle = day.div_euclid(146_097);
    let day = day.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let months_from_march = (5 * day + 2) / 153;
    (1600 + 400 * cycle + year) * 12 + 2 + months_from_march
}

/// What is picked in the columns' filters: choices that are ticked, and days in a date
/// column's calendar. An item is shown if, in every column that has any picked, it belongs
/// to one of the choices or was dated on one of the days.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters([(Vec<Group>, Option<Days>); Column::ALL.len()]);

impl Filters {
    pub fn ticked(&self, column: Column) -> &[Group] {
        &self.0[column as usize].0
    }

    pub fn days(&self, column: Column) -> Option<Days> {
        self.0[column as usize].1
    }

    /// Picks days in a date column's calendar, or none. Returns false if they already were.
    pub fn set_days(&mut self, column: Column, days: Option<Days>) -> bool {
        std::mem::replace(&mut self.0[column as usize].1, days) != days
    }

    /// Drops the days picked in every column. Returns whether there were any.
    pub fn clear_days(&mut self) -> bool {
        let mut cleared = false;
        for (_, days) in &mut self.0 {
            cleared |= days.take().is_some();
        }
        cleared
    }

    /// Whether a column is filtered.
    pub fn has(&self, column: Column) -> bool {
        !self.ticked(column).is_empty() || self.days(column).is_some()
    }

    pub fn is_empty(&self) -> bool {
        !Column::ALL.into_iter().any(|column| self.has(column))
    }

    /// Ticks or unticks a choice. Returns false if it already was.
    pub fn set(&mut self, column: Column, group: &Group, ticked: bool) -> bool {
        let groups = &mut self.0[column as usize].0;
        if groups.contains(group) == ticked {
            return false;
        }
        if ticked {
            groups.push(group.clone());
        } else {
            groups.retain(|g| g != group);
        }
        true
    }

    /// Drops the filters of columns that aren't shown. Returns whether there were any.
    pub fn keep_only(&mut self, columns: Columns) -> bool {
        let mut dropped = false;
        for column in Column::ALL {
            if !columns.contains(column) && self.has(column) {
                self.0[column as usize] = Default::default();
                dropped = true;
            }
        }
        dropped
    }

    /// Whether to show an item.
    pub fn allow<'k, T: Fn(&Entry) -> &'k str, D: Fn(u64) -> Option<i64>>(
        &self,
        entry: &Entry,
        grouping: &Grouping<'_, T, D>,
    ) -> bool {
        Column::ALL.into_iter().all(|column| {
            if !self.has(column) {
                return true;
            }
            let picked = self.days(column).is_some_and(|(first, last)| {
                let day = grouping.day(entry, column);
                day.is_some_and(|day| (first..=last).contains(&day))
            });
            picked || self.ticked(column).contains(&grouping.group(entry, column))
        })
    }
}

/// Where each item of `old` is in `new`, a later reading of the same folder, by name.
/// `None` for items that are gone.
pub fn new_positions(old: &[Entry], new: &[Entry]) -> Vec<Option<usize>> {
    let places: HashMap<&str, usize> = new
        .iter()
        .enumerate()
        .map(|(i, e)| (e.name.as_str(), i))
        .collect();
    old.iter()
        .map(|e| places.get(e.name.as_str()).copied())
        .collect()
}

/// Where the item that was at `index` is now, given `new_positions`. If it is gone, the first one
/// after it that isn't, or else the last one before it.
pub fn nearest_left(new_places: &[Option<usize>], index: usize) -> Option<usize> {
    let (before, after) = new_places.split_at_checked(index)?;
    let mut left = after.iter().chain(before.iter().rev()).flatten();
    left.next().copied()
}

#[cfg(windows)]
fn attributes(meta: &fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes()
}

#[cfg(not(windows))]
fn attributes(_meta: &fs::Metadata) -> u32 {
    0
}

/// Which hidden items to list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HiddenItems {
    None,
    /// All but Windows' own "protected operating system files", which are marked both hidden
    /// and system: desktop.ini, the Recycle Bin's folder, the page file.
    Ordinary,
    All,
}

impl HiddenItems {
    /// From File Explorer's two settings. As there, the second only matters with the first.
    pub fn from_settings(show_hidden: bool, hide_protected: bool) -> HiddenItems {
        match (show_hidden, hide_protected) {
            (false, _) => HiddenItems::None,
            (true, true) => HiddenItems::Ordinary,
            (true, false) => HiddenItems::All,
        }
    }
}

/// The ticks to show for settings when other values take the place of those they started from.
/// Those that were changed stay as picked. Each setting is a bit.
pub fn switch_ticks(picked: isize, from: isize, to: isize) -> isize {
    let changed = picked ^ from;
    (to & !changed) | (picked & changed)
}

/// The number of a class that is written as in the registry, such as
/// `{018D5C66-4533-4307-9B53-224DE2ED1FE6}`.
pub fn class_number(text: &str) -> Option<u128> {
    let text = text.strip_prefix('{')?.strip_suffix('}')?;
    let mut digits = 0;
    let mut number = 0;
    for letter in text.chars().filter(|&letter| letter != '-') {
        number = number << 4 | u128::from(letter.to_digit(16)?);
        digits += 1;
    }
    (digits == 32).then_some(number)
}

/// The place of what the app opens to in the list that the options have for it: Home, This PC
/// and then the clouds, which are told by the numbers of their classes. While the one that was
/// picked isn't set up, it is one of the first two.
pub fn start_choice(home: bool, picked: Option<u128>, clouds: &[u128]) -> usize {
    match clouds.iter().position(|&cloud| Some(cloud) == picked) {
        Some(index) => 2 + index,
        None => usize::from(!home),
    }
}

/// Whether an item with these Windows file attributes is hidden, and whether to list it.
fn visibility(attributes: u32, hidden_items: HiddenItems) -> (bool, bool) {
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    let hidden = attributes & HIDDEN != 0;
    let listed = match hidden_items {
        HiddenItems::None => !hidden,
        HiddenItems::Ordinary => !hidden || attributes & SYSTEM == 0,
        HiddenItems::All => true,
    };
    (hidden, listed)
}

/// When an item was modified, created and last accessed, as FILETIMEs (0 if unknown).
#[cfg(windows)]
fn filetimes(meta: &fs::Metadata) -> [u64; 3] {
    use std::os::windows::fs::MetadataExt;
    [
        meta.last_write_time(),
        meta.creation_time(),
        meta.last_access_time(),
    ]
}

#[cfg(not(windows))]
fn filetimes(meta: &fs::Metadata) -> [u64; 3] {
    // Convert Unix time to FILETIME so the rest of the code sees one format.
    [meta.modified(), meta.created(), meta.accessed()].map(|time| {
        time.ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
            .unwrap_or(0)
    })
}

/// When an item was last accessed, as a FILETIME, or 0.
#[cfg(windows)]
pub fn accessed(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| filetimes(&meta)[2])
}

/// Makes the entry of an item from what the disk says of it, or None if it isn't to be listed.
fn read_entry(
    name: String,
    mut meta: fs::Metadata,
    path: impl FnOnce() -> PathBuf,
    hidden_items: HiddenItems,
) -> Option<Entry> {
    // A link's own attributes count, not its target's: Windows hides the old folder
    // names it keeps as links, such as "Documents and Settings", but not their targets.
    let attributes = attributes(&meta);
    let (hidden, visible) = visibility(attributes, hidden_items);
    if !visible {
        return None;
    }
    if meta.file_type().is_symlink() {
        // Follow links and junctions so a link to a folder behaves like a folder.
        let path = path();
        match fs::metadata(&path) {
            Ok(target) => meta = target,
            // Windows can't follow every link that Linux can. The link is still there.
            Err(_) if linux_path(&path).is_some() => {}
            Err(_) => return None,
        }
    }
    let [modified, created, accessed] = filetimes(&meta);
    Some(Entry {
        name,
        is_dir: meta.is_dir(),
        hidden,
        in_archive: false,
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified,
        created,
        accessed,
        attributes,
        kind: 0,
    })
}

/// Reads an item that a search found, from its full path. None if it is gone or isn't to be
/// listed.
pub fn read_found(path: &Path, hidden_items: HiddenItems) -> Option<Entry> {
    let meta = fs::symlink_metadata(path).ok()?;
    let name = path.to_string_lossy().into_owned();
    read_entry(name, meta, || path.to_path_buf(), hidden_items)
}

/// The ZIP file, or other file that the shell shows as a folder, that a path goes through. None
/// if it doesn't, or if the file is gone. In one that is inside another, it is the outer one.
pub fn archive_of(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|above| above.is_file())
}

/// The line by which the process that searches tells of an item in an archive, which can't be
/// read from the disk. Of others it only gives the path, which can't have a `|` in it.
pub fn archived_line(path: &str, is_dir: bool, size: u64, modified: u64) -> String {
    format!("{path}|{}|{size}|{modified}", u8::from(is_dir))
}

/// Reads an item from the line that the process that searches gave. None if it is gone or
/// isn't to be listed.
pub fn read_found_line(line: &str, hidden_items: HiddenItems) -> Option<Entry> {
    let mut parts = line.rsplitn(4, '|');
    let (modified, size, is_dir) = (parts.next(), parts.next(), parts.next());
    let Some(path) = parts.next() else {
        return read_found(Path::new(line), hidden_items);
    };
    Some(Entry {
        name: path.to_owned(),
        is_dir: is_dir == Some("1"),
        in_archive: true,
        size: size?.parse().ok()?,
        modified: modified?.parse().ok()?,
        ..Entry::default()
    })
}

/// What is in a folder, by lowercase name.
type Names = HashMap<String, fs::Metadata>;

/// Reads what is in a folder: nothing if it is gone, or None if it can't be read.
fn read_names(folder: &Path) -> Option<Names> {
    let items = match fs::read_dir(folder) {
        Ok(items) => items,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(Names::new()),
        Err(_) => return None,
    };
    let read = |item: fs::DirEntry| {
        let name = item.file_name().to_string_lossy().to_lowercase();
        Some((name, item.metadata().ok()?))
    };
    Some(items.filter_map(Result::ok).filter_map(read).collect())
}

/// Brings search results up to date with the disk. `shown` are the results there were and
/// `gone` those that had been deleted or moved; returns the same two. Only
/// looks at what a change in the `changed` folders can have affected, and reads each of them
/// once instead of asking about its items one by one.
pub fn reread_found(
    shown: Vec<Entry>,
    gone: Vec<Entry>,
    changed: &[PathBuf],
    hidden_items: HiddenItems,
) -> (Vec<Entry>, Vec<Entry>) {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    // The changed folders, by lowercase path, and what is in them once that was needed.
    let mut folders: HashMap<PathBuf, (&Path, Option<Option<Names>>)> = HashMap::new();
    for folder in changed {
        folders.insert(lower(folder), (folder, None));
    }
    let mut reread = |entry: &Entry, was_shown: bool| -> Option<Entry> {
        let path = Path::new(&entry.name);
        let key = lower(path);
        // A changed folder has a new date itself.
        let mut look = folders.contains_key(&key);
        let mut inside = false;
        for item in key.ancestors() {
            let Some((folder, names)) = item.parent().and_then(|above| folders.get_mut(above))
            else {
                continue;
            };
            inside = true;
            let Some(names) = names.get_or_insert_with(|| read_names(folder)) else {
                look = true;
                continue;
            };
            let name = item.file_name().unwrap_or_default().to_string_lossy();
            // Without this item, nothing in it is there either.
            let meta = names.get(name.as_ref())?;
            if item == key && !look {
                let name = entry.name.clone();
                return read_entry(name, meta.clone(), || path.to_path_buf(), hidden_items);
            }
        }
        if entry.in_archive {
            // It is there as long as the archive is.
            let look = look || inside;
            let there = if look {
                archive_of(path).is_some()
            } else {
                was_shown
            };
            there.then(|| entry.clone())
        } else if look || (inside && !was_shown) {
            read_found(path, hidden_items)
        } else {
            was_shown.then(|| entry.clone())
        }
    };
    let (mut found, mut lost) = (Vec::new(), Vec::new());
    let shown = shown.into_iter().map(|entry| (entry, true));
    for (entry, was_shown) in shown.chain(gone.into_iter().map(|entry| (entry, false))) {
        match reread(&entry, was_shown) {
            Some(entry) => found.push(entry),
            None => lost.push(entry),
        }
    }
    (found, lost)
}

/// Reads a folder. Hidden items are left out unless `hidden_items` says otherwise.
/// Folders come first, then everything is sorted by name, ignoring case.
/// With `folders_only`, files are left out (used by the tree).
pub fn read_folder(
    path: &Path,
    folders_only: bool,
    hidden_items: HiddenItems,
) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(path)?.filter_map(Result::ok) {
        // On Windows this metadata comes straight from the directory listing: no extra disk access.
        let Ok(meta) = item.metadata() else {
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        let entry = read_entry(name, meta, || item.path(), hidden_items);
        entries.extend(entry.filter(|entry| entry.is_dir || !folders_only));
    }
    sort_entries(&mut entries, Column::Name, true, &|_| "", &[]);
    entries.shrink_to_fit();
    Ok(entries)
}

/// An item that is copied or moved, for paste, drop and Redo.
pub struct Transfer {
    pub from: PathBuf,
    pub is_dir: bool,
    /// Where it is to go.
    pub to: PathBuf,
    /// Whether something was there before.
    pub taken: bool,
    /// The name it has in the folder that it went to. None if it was skipped or failed.
    pub landed: Option<String>,
}

impl Transfer {
    pub fn new(from: PathBuf, to: PathBuf, is_dir: bool) -> Transfer {
        // If it can't be told, better not to have Undo take what is there for ours.
        let taken = !matches!(fs::symlink_metadata(&to),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound);
        Transfer {
            from,
            is_dir,
            to,
            taken,
            landed: None,
        }
    }

    /// Notes that an item is in its place although Windows didn't say so, such as part of a
    /// folder when the user cancelled. Not if something was there before.
    pub fn look_for(&mut self) {
        if self.landed.is_none() && !self.taken && self.to.exists() {
            let name = self.to.file_name();
            self.landed = name.map(|name| name.to_string_lossy().into_owned());
        }
    }

    /// Where the item is now, if Undo can take it away from there without touching what was there
    /// before. A copy that replaced a file can't be undone, as the file isn't there to be put
    /// back, but one that was moved can go back to where it was. A folder that was there before
    /// has its own files among the new ones.
    pub fn can_undo(&self, cut: bool) -> Option<PathBuf> {
        // Has another name if the user chose to keep both files.
        let now = self.to.with_file_name(self.landed.as_ref()?);
        let is_new = !self.taken || !recycle::same_path(&now, &self.to);
        (is_new || (cut && !self.is_dir)).then_some(now)
    }
}

/// Where an item called `name` goes that is pasted or dropped into `folder`. A name that is taken
/// stays as it is, for Windows to ask what to do, except for a copy beside the original
/// (`beside`) or if another of the items has it: those get a free name. `claimed` has the names of
/// the others, in small letters, and this one's is added. There can be many thousands.
pub fn destination(
    folder: &Path,
    name: &str,
    is_dir: bool,
    beside: bool,
    claimed: &mut HashSet<String>,
) -> PathBuf {
    let key = |path: &Path| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().to_lowercase()
    };
    let is_claimed = |path: &Path| claimed.contains(&key(path));
    let mut to = folder.join(name);
    if beside || is_claimed(&to) {
        to = unique_destination(folder, name, is_dir, |p| p.exists() || is_claimed(p));
    }
    claimed.insert(key(&to));
    to
}

/// Where to paste an item called `name` into `folder` without overwriting anything:
/// `name` itself if free, else Explorer-style "name - Copy", "name - Copy (2)" and so on.
/// The " - Copy" goes before a file's extension. `taken` says whether a path is in use.
pub fn unique_destination(
    folder: &Path,
    name: &str,
    is_dir: bool,
    taken: impl Fn(&Path) -> bool,
) -> std::path::PathBuf {
    let first = folder.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = match (is_dir, name.rfind('.')) {
        (false, Some(dot)) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    (1..)
        .map(|n| {
            let suffix = if n == 1 {
                " - Copy".to_owned()
            } else {
                format!(" - Copy ({n})")
            };
            folder.join(format!("{stem}{suffix}{ext}"))
        })
        .find(|candidate| !taken(candidate))
        .expect("an unused name exists")
}

/// Checks a new name typed for a file or folder. Returns the name as Windows will store it
/// (trailing spaces and dots are dropped), or a message saying what's wrong.
pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim_start_matches(' ').trim_end_matches([' ', '.']);
    if name.is_empty() {
        return Err("You must type a name.".into());
    }
    const BAD: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
    if name.contains(BAD) || name.chars().any(|c| (c as u32) < 32) {
        return Err(
            "A file name can't contain any of these characters:\n\\ / : * ? \" < > |".into(),
        );
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        return Err(format!(
            "\"{name}\" is a name Windows reserves for devices."
        ));
    }
    Ok(name.to_owned())
}

/// The part of a file name before its extension, which Explorer selects when renaming.
/// Folders, and names like ".gitignore", have no extension.
pub fn name_stem_len(name: &str, is_dir: bool) -> usize {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !is_dir => name[..dot].encode_utf16().count(),
        _ => name.encode_utf16().count(),
    }
}

/// The name of a file as it is shown when its extension is hidden.
pub fn without_extension(entry: &Entry) -> &str {
    let name = entry.file_name();
    match entry.extension_as_named().len() {
        0 => name,
        extension => &name[..name.len() - extension - 1],
    }
}

/// The new name for a file whose extension is hidden, from what was typed in place of the
/// rest: the file keeps its extension, as in Explorer.
pub fn with_hidden_extension(typed: &str, entry: &Entry) -> String {
    let typed = typed.trim_matches(' ');
    match entry.extension_as_named() {
        // Nothing was typed, which `validate_name` is to say.
        _ if typed.is_empty() => String::new(),
        "" => typed.to_owned(),
        extension => format!("{typed}.{extension}"),
    }
}

/// Whether renaming a file from `old` to `new` changes its extension (ignoring case).
pub fn extension_changed(old: &str, new: &str) -> bool {
    let ext = |n: &str| match n.rfind('.') {
        Some(dot) if dot > 0 => n[dot + 1..].to_lowercase(),
        _ => String::new(),
    };
    ext(old) != ext(new)
}

/// Formats a size the way Explorer's status bar does: "512 bytes", "4.50 KB", "12.3 MB",
/// "456 GB", with three significant figures, cut off rather than rounded.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let units = ["KB", "MB", "GB", "TB", "PB"];
    let mut size = 1024;
    let mut unit = 0;
    while bytes / size >= 1000 && unit + 1 < units.len() {
        size *= 1024;
        unit += 1;
    }
    let (whole, rest, unit) = (bytes / size, bytes % size, units[unit]);
    // In whole numbers, as the code that writes fractions would add 12 KB to the program.
    match whole {
        0..10 => format!("{whole}.{:02} {unit}", rest * 100 / size),
        10..100 => format!("{whole}.{} {unit}", rest * 10 / size),
        _ => format!("{whole} {unit}"),
    }
}

/// The status bar's two texts: how many items the folder holds, and how many are selected
/// (with their total size when only files are selected), e.g. "24 items" and
/// "3 items selected  1.20 MB". The second is empty when nothing is selected.
pub fn status_texts(total: usize, selected: usize, selected_size: Option<u64>) -> (String, String) {
    let items = |n: usize| {
        if n == 1 {
            "1 item".to_owned()
        } else {
            format!("{n} items")
        }
    };
    let total = items(total);
    let selected = match (selected, selected_size) {
        (0, _) => String::new(),
        (n, Some(size)) => format!("{} selected  {}", items(n), format_bytes(size)),
        (n, None) => format!("{} selected", items(n)),
    };
    (total, selected)
}

/// What the details pane says of an item: names and values. `folder` is the one being shown, and
/// `date` puts a FILETIME into words.
pub fn detail_rows(
    entry: &Entry,
    type_name: &str,
    folder: &Path,
    drive: Option<&Drive>,
    date: &dyn Fn(u64) -> String,
) -> Vec<(String, String)> {
    let mut rows = vec![(Column::Type, type_name.to_owned())];
    if !entry.is_dir {
        rows.push((Column::Size, format_bytes(entry.size)));
    }
    if let Some(drive) = drive {
        // A device has no size.
        rows.truncate(1);
        let known = [
            Column::TotalSize,
            Column::FreeSpace,
            Column::FileSystem,
            Column::Workgroup,
            Column::NetworkLocation,
            Column::DriveStatus,
            Column::Comments,
        ];
        rows.extend(known.map(|column| (column, drive.cell(column))));
    } else {
        // That of a search result is in its name.
        let place = match entry.folder() {
            "" => folder.to_string_lossy().into_owned(),
            place => place.to_owned(),
        };
        rows.push((Column::Folder, place));
        rows.push((Column::Modified, date(entry.modified)));
        if !entry.is_dir {
            rows.push((Column::Created, date(entry.created)));
        }
    }
    let label = |column: Column| match column {
        Column::Folder => "File location",
        _ => column.title(),
    };
    rows.into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(column, value)| (label(column).to_owned(), value))
        .collect()
}

/// The heading of the details pane while nothing is selected: "Documents (6 items)".
pub fn place_and_count(name: &str, count: usize) -> String {
    format!("{name} ({})", status_texts(count, 0, None).0)
}

/// Whether the details pane shows a property that Windows has in its list for a file. Some are
/// there anyway, by `detail_rows`, and some say nothing about most files.
pub fn is_further_detail(property: &str) -> bool {
    !matches!(
        property.strip_prefix("System.").unwrap_or(property),
        "ItemNameDisplay"
            | "ItemTypeText"
            | "ItemType"
            | "ItemFolderPathDisplay"
            | "ItemFolderNameDisplay"
            | "ItemPathDisplay"
            | "Size"
            | "DateModified"
            | "DateCreated"
            | "FileAttributes"
            | "ComputerName"
            | "SharedWith"
            | "OfflineAvailability"
            | "OfflineStatus"
    )
}

/// A text without the marks that Windows puts in dates and sizes for languages that are written from
/// right to left. They can't be seen.
pub fn without_direction_marks(text: &str) -> String {
    let is_mark = |c| matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}');
    text.replace(is_mark, "").trim().to_owned()
}

/// The line by which the process that reads a file tells of one of its details: the name and the
/// text.
pub fn detail_line(label: &str, text: &str) -> String {
    let in_line = |text: &str| text.replace(char::is_control, " ");
    format!("{}\t{}", in_line(label), in_line(text))
}

/// The name and the text from such a line.
pub fn read_detail_line(line: &str) -> Option<(String, String)> {
    let (label, text) = line.split_once('\t')?;
    Some((label.to_owned(), text.to_owned()))
}

/// How wide the pane on the right can be, if the user made it `wanted` wide: at least `least`, and
/// leaving `others` of the room for the other panes if it can.
pub fn details_width(wanted: i32, least: i32, room: i32, others: i32) -> i32 {
    wanted.min(room - others).max(least)
}

/// Formats a size the way Explorer does: whole KB, rounded up, with thousands separators.
pub fn format_size(bytes: u64) -> String {
    let digits = bytes.div_ceil(1024).to_string();
    let mut out = String::with_capacity(digits.len() + 6);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out.push_str(" KB");
    out
}

/// What dropping dragged items on a folder does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAction {
    /// Not allowed here (the cursor shows a "no" sign).
    None,
    Copy,
    Move,
    /// Make shortcuts to the items.
    Link,
    /// Pin the folders to Quick access.
    Pin,
}

/// The keys held during a drag.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DropKeys {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What a drop with the right mouse button offers on its menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropChoices {
    pub copy: bool,
    pub cut: bool,
    pub link: bool,
}

/// Whether something that is dragged isn't a file or folder: a computer, or what only the shell knows.
pub fn has_no_files(path: &Path) -> bool {
    is_server(path) || path.to_string_lossy().starts_with(ID_LIST)
}

/// Whether a drop at `place` in a row of the navigation pane, from its top, is between the rows, and
/// not on the item. Of each row the outer quarters are, as in Explorer.
pub fn is_between_rows(place: i32, height: i32) -> bool {
    place < height / 4 || place >= height - height / 4
}

/// Those choices for a drop of `sources` on `folder`.
pub fn drop_choices(sources: &[PathBuf], folder: &Path) -> DropChoices {
    let can = |ctrl, shift, action| {
        let alt = false;
        drop_action(sources, folder, DropKeys { ctrl, shift, alt }) == action
    };
    DropChoices {
        copy: can(true, false, DropAction::Copy),
        cut: can(false, true, DropAction::Move),
        link: can(true, true, DropAction::Link),
    }
}

/// Explorer's rules for a drop of `sources` on `folder`: a move within one drive and a copy
/// between drives; holding Ctrl copies, Shift moves, and both, or Alt, makes shortcuts. Nothing can
/// be copied or moved into itself or one of its own subfolders, and moving items to the folder they
/// are already in does nothing. Folders shared by another computer get a shortcut unless Ctrl is
/// held, and what isn't a file or folder, such as a computer, can have nothing else.
pub fn drop_action(sources: &[PathBuf], folder: &Path, keys: DropKeys) -> DropAction {
    let DropKeys { ctrl, shift, alt } = keys;
    let folder = normalise(folder);
    if sources.is_empty() || !holds_files(Path::new(&folder)) {
        return DropAction::None;
    }
    if sources.iter().any(|source| has_no_files(source)) {
        return match ctrl == shift || alt {
            true => DropAction::Link,
            false => DropAction::None,
        };
    }
    if !ctrl && !shift && sources.iter().all(|source| is_share(source)) {
        return DropAction::Link;
    }
    let sources: Vec<String> = sources.iter().map(|s| normalise(s)).collect();
    let inside = |path: &str, ancestor: &str| {
        path == ancestor
            || path
                .strip_prefix(ancestor)
                .is_some_and(|rest| rest.starts_with('\\') || ancestor.ends_with('\\'))
    };
    if alt || (ctrl && shift) {
        // Only a folder dropped on itself, as after a small slip of the mouse, does nothing.
        return if sources.contains(&folder) {
            DropAction::None
        } else {
            DropAction::Link
        };
    }
    if sources.iter().any(|s| inside(&folder, s)) {
        return DropAction::None;
    }
    let moving = if ctrl {
        false
    } else if shift {
        true
    } else {
        sources.iter().all(|s| volume(s) == volume(&folder))
    };
    if !moving {
        return DropAction::Copy;
    }
    let parent = |path: &str| match path.rfind('\\') {
        // "c:\\x" has the parent "c:\\", kept with its backslash, as `normalise` keeps it.
        Some(i) if path[..i].ends_with(':') => path[..=i].to_owned(),
        Some(i) => path[..i].to_owned(),
        None => String::new(),
    };
    if sources.iter().all(|s| parent(s) == folder) {
        DropAction::None
    } else {
        DropAction::Move
    }
}

/// Lowercases a Windows path, uses backslashes only, and drops a trailing backslash (but
/// keeps a drive root's, "c:\\"), so paths can be compared as text.
fn normalise(path: &Path) -> String {
    let mut text = path.to_string_lossy().to_lowercase().replace('/', "\\");
    while text.ends_with('\\') && !text.ends_with(":\\") && text.len() > 1 {
        text.pop();
    }
    text
}

/// The drive ("c:") or network share ("\\\\server\\share") a normalised path is on.
fn volume(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("\\\\") {
        let end = rest
            .match_indices('\\')
            .nth(1)
            .map_or(rest.len(), |(i, _)| i);
        &path[..end + 2]
    } else {
        path.find(':').map_or("", |i| &path[..=i])
    }
}

/// Turns what was typed or pasted into the address bar into a full path, as Explorer
/// does: quotes and spaces around it are dropped, `/` works as `\`, "C:" means the drive's
/// root, `.` and `..` are followed, and a path that doesn't start with a drive or `\\` is
/// taken from `current`. Environment variables (%USERPROFILE%) must already be expanded.
/// None if nothing was typed or a relative path has no folder to start from.
pub fn parse_typed_path(text: &str, current: &Path) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"').trim().replace('/', "\\");
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let (root, rest) = if let Some(unc) = text.strip_prefix("\\\\") {
        // \\server\share: both parts belong to the root.
        let parts: Vec<&str> = unc.splitn(3, '\\').collect();
        if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
            // Linux, or another computer, whose shared folders can be listed.
            let server = PathBuf::from(format!("\\\\{}", parts[0]));
            return holds_only_roots(&server).then_some(server);
        }
        (
            format!("\\\\{}\\{}\\", parts[0], parts[1]),
            parts.get(2).copied().unwrap_or("").to_owned(),
        )
    } else if has_drive {
        let rest = text[2..].trim_start_matches('\\');
        (
            format!("{}:\\", text[..1].to_ascii_uppercase()),
            rest.to_owned(),
        )
    } else {
        let base = current.to_string_lossy().into_owned();
        if base.is_empty() {
            return None;
        }
        let rel = if let Some(rest) = text.strip_prefix('\\') {
            // "\Windows" is from the root of the current drive.
            // On a network share or in Linux it is from the root of that, so "/home" works.
            let root = volume(&base);
            if root.is_empty() {
                return None;
            }
            return parse_typed_path(&format!("{root}\\{rest}"), current);
        } else {
            text
        };
        return parse_typed_path(
            &format!("{}\\{}", base.trim_end_matches('\\'), rel),
            current,
        );
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    Some(PathBuf::from(format!("{root}{}", parts.join("\\"))))
}

/// Where an item is once `from` was renamed to `to`: None if it isn't in there, nor is it.
pub fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    // Joining an empty path would add a backslash.
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// A part of the Search options menu that narrows a search. As in Explorer, what is picked goes
/// into the text searched for, such as "size:tiny".
pub struct SearchFilter {
    pub title: &'static str,
    /// What the menu says for not using it.
    pub any: &'static str,
    /// What comes before the value in the text.
    prefix: &'static str,
    /// What the menu says, and the value for that.
    pub choices: &'static [(&'static str, &'static str)],
}

pub const SEARCH_FILTERS: [SearchFilter; 3] = [
    SearchFilter {
        title: "&Date modified",
        any: "Any date",
        prefix: "datemodified:",
        choices: &[
            ("Today", "today"),
            ("Yesterday", "yesterday"),
            ("This week", "this week"),
            ("Last week", "last week"),
            ("This month", "this month"),
            ("Last month", "last month"),
            ("This year", "this year"),
            ("Last year", "last year"),
        ],
    },
    SearchFilter {
        title: "&Kind",
        any: "Any kind",
        prefix: "kind:",
        choices: &[
            ("Calendar", "=calendar"),
            ("Communication", "=communication"),
            ("Contact", "=contact"),
            ("Document", "=document"),
            ("E-mail", "=email"),
            ("Feed", "=feed"),
            ("Folder", "=folder"),
            ("Game", "=game"),
            ("Instant message", "=instant message"),
            ("Journal", "=journal"),
            ("Link", "=link"),
            ("Movie", "=movie"),
            ("Music", "=music"),
            ("Note", "=note"),
            ("Picture", "=picture"),
            ("Playlist", "=playlist"),
            ("Program", "=program"),
            ("Recorded TV", "=recorded tv"),
            ("Saved search", "=saved search"),
            ("Task", "=task"),
            ("Video", "=video"),
            ("Web history", "=web history"),
            ("Unknown", "=unknown"),
        ],
    },
    SearchFilter {
        title: "&Size",
        any: "Any size",
        prefix: "size:",
        choices: &[
            ("Empty (0 KB)", "empty"),
            ("Tiny (0 - 16 KB)", "tiny"),
            ("Small (16 KB - 1 MB)", "small"),
            ("Medium (1 - 128 MB)", "medium"),
            ("Large (128 MB - 1 GB)", "large"),
            ("Huge (1 - 4 GB)", "huge"),
            ("Gigantic (> 4 GB)", "gigantic"),
        ],
    },
];

impl SearchFilter {
    /// Where the filter is in the text searched for, and which of the choices it is, if any.
    fn find(&self, text: &str) -> Option<(Range<usize>, Option<usize>)> {
        // The same length as the text, unlike with `to_lowercase`.
        let lower = text.to_ascii_lowercase();
        let starts = lower.match_indices(self.prefix).map(|(start, _)| start);
        // Not the end of another word, such as "filesize:".
        let start = starts
            .into_iter()
            .find(|&start| !lower[..start].ends_with(|c: char| c.is_alphanumeric() || c == '.'))?;
        let value = &lower[start + self.prefix.len()..];
        let is_choice = |choice: &str| {
            let rest = value.strip_prefix(choice);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ')']))
        };
        let choice = self.choices.iter().position(|(_, value)| is_choice(value));
        let length = match choice {
            Some(choice) => self.choices[choice].1.len(),
            // Something else that was typed: up to the end of the word, or of the quotes.
            None => {
                let quoted = value.find('"').filter(|&at| !value[..at].contains(' '));
                let closed = quoted.and_then(|at| Some(at + value[at + 1..].find('"')? + 2));
                closed.unwrap_or(value.find([' ', ')']).unwrap_or(value.len()))
            }
        };
        Some((start..start + self.prefix.len() + length, choice))
    }

    /// Which of the choices is in the text searched for.
    pub fn chosen(&self, text: &str) -> Option<usize> {
        self.find(text)?.1
    }

    /// The text with a choice in it, instead of the one there was.
    pub fn choose(&self, text: &str, choice: usize) -> String {
        let filter = format!("{}{}", self.prefix, self.choices[choice].1);
        match self.find(text) {
            Some((place, _)) => format!("{}{filter}{}", &text[..place.start], &text[place.end..]),
            None => format!("{} {filter}", text.trim_end()),
        }
    }

    /// The text without the filter.
    pub fn remove(&self, text: &str) -> String {
        let Some((place, _)) = self.find(text) else {
            return text.to_owned();
        };
        let (before, after) = (
            text[..place.start].trim_end(),
            text[place.end..].trim_start(),
        );
        let space = if before.is_empty() || after.is_empty() {
            ""
        } else {
            " "
        };
        format!("{before}{space}{after}")
    }
}

/// What was last picked from the Search options menu, which later searches start with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchOptions {
    pub subfolders: bool,
    /// Which choice of each of `SEARCH_FILTERS`, if any.
    pub choices: [Option<u8>; SEARCH_FILTERS.len()],
}

impl SearchOptions {
    /// As one number, for the registry: a byte for each filter, then one for the subfolders.
    pub fn to_bits(self) -> u32 {
        let [date, kind, size] = self
            .choices
            .map(|choice| choice.map_or(0, |choice| choice + 1));
        u32::from_le_bytes([date, kind, size, u8::from(!self.subfolders)])
    }

    /// Leaves out what this version doesn't have.
    pub fn from_bits(bits: u32) -> SearchOptions {
        let [date, kind, size, folder_only] = bits.to_le_bytes();
        let mut choices = [date, kind, size].map(|choice| choice.checked_sub(1));
        for (choice, filter) in choices.iter_mut().zip(&SEARCH_FILTERS) {
            *choice = choice.filter(|&choice| usize::from(choice) < filter.choices.len());
        }
        SearchOptions {
            subfolders: folder_only == 0,
            choices,
        }
    }

    /// The text to search for when `typed` was typed: with the filters picked before, except
    /// where it has one of its own. `last` is the text of the results being shown. If all that
    /// was done to that was to delete filters, they are forgotten.
    pub fn apply(&mut self, typed: &str, last: Option<&str>) -> String {
        let bare = |text: &str| {
            let text = SEARCH_FILTERS
                .iter()
                .fold(text.to_owned(), |text, filter| filter.remove(&text));
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let last = last.filter(|last| bare(last) == bare(typed));
        let mut text = typed.to_owned();
        for (filter, choice) in SEARCH_FILTERS.iter().zip(&mut self.choices) {
            let Some(picked) = *choice else {
                continue;
            };
            if filter.find(typed).is_some() {
                continue;
            }
            if last.is_some_and(|last| filter.find(last).is_some()) {
                *choice = None;
            } else {
                text = filter.choose(&text, picked.into());
            }
        }
        text
    }
}

/// A saved search (a .search-ms file) that finds everything in a folder, but nothing in its
/// subfolders.
pub fn folder_only_search(folder: &Path) -> String {
    let folder = folder.to_string_lossy();
    // The other characters that XML has a use for can't be in a Windows path.
    let folder = folder.replace('&', "&amp;");
    format!(
        "<?xml version=\"1.0\"?><persistedQuery version=\"1.0\">\
        <viewInfo viewMode=\"details\" iconSize=\"16\"/>\
        <query><kindList><kind name=\"item\"/></kindList>\
        <scope><include path=\"{folder}\" nonRecursive=\"true\"/></scope></query>\
        </persistedQuery>"
    )
}

/// Leaves out the paths that are inside others of them, and so go wherever those do. Search
/// results can have both.
pub fn without_nested(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let all: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let alone = |path: &&PathBuf| !path.ancestors().skip(1).any(|above| all.contains(above));
    paths.iter().filter(alone).cloned().collect()
}

/// Whether a folder is on a drive that isn't there, by the drives there are: a bit for each letter,
/// the lowest for A.
pub fn is_on_missing_drive(folder: &Path, drives: u32) -> bool {
    let folder = folder.to_string_lossy();
    match folder.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => {
            drives & (1 << (letter.to_ascii_uppercase() - b'A')) == 0
        }
        _ => false,
    }
}

/// The root of the drive that a path is on, such as "C:\\". None for a path without a letter.
pub fn drive_root(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let root = format!("{}\\", text.get(..2)?);
    is_drive_root(&root).then_some(root)
}

/// Whether a path is a drive's root, such as "C:\\".
pub fn is_drive_root(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'\\'] if letter.is_ascii_alphabetic())
}

/// What stands for the Home page where a folder's path is expected. No file can have this name.
pub const HOME: &str = "shell:Home";
/// What stands for "This PC" on the command line, as its path is empty.
pub const THIS_PC: &str = "shell:MyComputerFolder";

pub fn is_home(path: &Path) -> bool {
    path.as_os_str() == HOME
}

/// What stands for Network where a folder's path is expected. Windows knows it by this name too.
pub const NETWORK: &str = "shell:NetworkPlacesFolder";

pub fn is_network_root(path: &Path) -> bool {
    path.as_os_str().eq_ignore_ascii_case(NETWORK)
}

/// Splits a path on another computer, "\\\\server\\share\\folder", into its names, the computer's
/// first. None for other paths, also those of Linux, which Windows has as network paths.
pub fn network_path(path: &Path) -> Option<Vec<String>> {
    let text = path.to_string_lossy().replace('/', "\\");
    let names = text.strip_prefix("\\\\")?.split('\\');
    let names: Vec<String> = names
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    // "\\\\?\\C:\\folder" and "\\\\.\\device" are on this one.
    let server = names.first()?;
    (server != "?" && server != "." && linux_path(path).is_none()).then_some(names)
}

/// Whether a path is that of another computer itself, "\\\\server", which holds the folders that it
/// shares.
pub fn is_server(path: &Path) -> bool {
    network_path(path).is_some_and(|names| names.len() == 1)
}

/// Whether a path is that of a folder that a computer shares.
pub fn is_share(path: &Path) -> bool {
    network_path(path).is_some_and(|names| names.len() == 2)
}

/// The path of a computer in Network, from what the shell calls it if that isn't a path on a disk:
/// "::{...}" for Network comes before it if it was found there. None for anything else.
pub fn server_from_shell(name: &str) -> Option<&str> {
    let path = &name[name.rfind("\\\\")?..];
    is_server(Path::new(path)).then_some(path)
}

/// Whether a path is one that Windows can't list as a folder, but this app can: Linux, Network or a
/// computer in it. Files can't be put there, and what is there can't be renamed or deleted.
pub fn holds_only_roots(path: &Path) -> bool {
    is_linux_root(path) || is_network_root(path) || is_server(path)
}

/// Whether a path is that of a folder which files can be in. This PC's is empty.
pub fn holds_files(path: &Path) -> bool {
    !path.as_os_str().is_empty() && !is_home(path) && !holds_only_roots(path)
}

/// The path of what the tree or a menu has under a folder. A computer isn't in a folder as far as
/// its path goes.
pub fn child_path(folder: &Path, name: &str) -> PathBuf {
    match is_network_root(folder) {
        true => PathBuf::from(format!("\\\\{name}")),
        false => folder.join(name),
    }
}

/// The parts of the address bar for Network and what is in it: names and paths.
pub fn network_crumbs(path: &Path) -> Option<Vec<(String, PathBuf)>> {
    let names = match is_network_root(path) {
        true => Vec::new(),
        false => network_path(path)?,
    };
    let mut so_far = PathBuf::from(NETWORK);
    let mut crumbs = vec![("Network".to_owned(), so_far.clone())];
    for name in names {
        so_far = child_path(&so_far, &name);
        crumbs.push((name, so_far.clone()));
    }
    Some(crumbs)
}

/// Whether the address bar starts with the icon of Network, and not that of This PC. As in Explorer,
/// it does for Network, a computer there and a folder that it shares, but not for the folders in
/// that, however the user got there.
pub fn has_network_icon(path: &Path) -> bool {
    is_network_root(path) || network_path(path).is_some_and(|names| names.len() <= 2)
}

/// Whether Windows refused to open something on another computer in a way that a name and password
/// can help with: ERROR_ACCESS_DENIED, ERROR_INVALID_PASSWORD, ERROR_LOGON_FAILURE,
/// ERROR_ACCOUNT_RESTRICTION and ERROR_LOGON_TYPE_NOT_GRANTED. They are given for a computer or what
/// it shares. The first can also be about a folder in that, which this user just may not see.
pub fn wants_sign_in(path: &Path, error: i32) -> bool {
    network_path(path).is_some_and(|names| match error {
        5 => names.len() <= 2,
        86 | 1326 | 1327 | 1385 => true,
        _ => false,
    })
}

/// What to say of a folder that can't be opened, with Windows' error.
pub fn unreachable_text(path: &Path, error: i32) -> String {
    let place = path.display();
    let reason = std::io::Error::from_raw_os_error(error);
    match error {
        // The file or path isn't found.
        2 | 3 => format!(
            "Windows can't find '{place}'. It may have been moved, renamed or deleted.\n\n{reason}"
        ),
        // Access is denied, which has nothing to do with the name.
        5 => format!("{place} is not accessible.\n\n{reason}"),
        _ if network_path(path).is_some() => format!(
            "Windows can't access '{place}'. Check the spelling of the name. Otherwise, there might \
             be a problem with your network.\n\n{reason}"
        ),
        _ => format!("{place} is not accessible.\n\n{reason}"),
    }
}

/// A computer or device in Network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Neighbour {
    /// "\\\\server" for a computer. A device has the shell's path for it, with its name after that.
    pub path: String,
    /// "Computer", "Media Devices" and so on.
    pub category: String,
    pub workgroup: String,
    pub location: String,
    /// Where its icon is: a file, and the number in that.
    pub icon: (String, i32),
    /// What the shell itself calls a device, its item ID list, as `hex` has it. From the path
    /// alone, the shell would have to look for the device again, which takes many seconds.
    pub id_list: String,
    /// The address of a device's own web page, as the device gives it.
    pub page: String,
    /// Since when it hasn't been found, if it wasn't the last time.
    pub missed_since: Option<Instant>,
}

/// Takes out what isn't in Network any more, after it was looked through and `seen` was found there.
/// Windows sometimes misses one that is there, several times if it is asked again quickly, so without
/// the user asking, as `asked` says, it has to be missed for a while.
pub fn forget_missing(known: &mut Vec<Neighbour>, seen: &[String], asked: bool, now: Instant) {
    const LONGEST_MISSED: Duration = Duration::from_secs(180);
    known.retain_mut(|neighbour| {
        if seen.contains(&neighbour.path) {
            neighbour.missed_since = None;
            return true;
        }
        let since = *neighbour.missed_since.get_or_insert(now);
        !asked && now.duration_since(since) < LONGEST_MISSED
    });
}

impl Neighbour {
    /// A computer is a folder with what it shares. Only the shell can open a device.
    pub fn is_computer(&self) -> bool {
        is_server(Path::new(&self.path))
    }

    /// The line in which the process that looks for them tells of one. `name` is what the shell
    /// calls it, and `path` the shell's path.
    pub fn line(&self, name: &str) -> String {
        let clean = |text: &str| text.replace(['\t', '\r', '\n'], " ");
        let path = match self.is_computer() {
            true => clean(&self.path),
            // The name is found as that of a file in a folder would be, and two devices of the
            // same name are still told apart.
            false => format!("{}\\{}", clean(&self.path), clean(name).replace('\\', "/")),
        };
        let texts = [
            &self.category,
            &self.workgroup,
            &self.location,
            &self.icon.0,
        ];
        let texts = texts.map(|text| clean(text)).join("\t");
        let page = clean(&self.page);
        format!("{path}\t{texts}\t{}\t{}\t{page}", self.icon.1, self.id_list)
    }

    pub fn from_line(line: &str) -> Option<Neighbour> {
        let mut parts = line.split('\t').map(str::to_owned);
        let neighbour = Neighbour {
            path: parts.next().filter(|path| !path.is_empty())?,
            category: parts.next()?,
            workgroup: parts.next()?,
            location: parts.next()?,
            icon: (parts.next()?, parts.next()?.parse().ok()?),
            id_list: parts.next()?,
            page: parts.next()?,
            missed_since: None,
        };
        parts.next().is_none().then_some(neighbour)
    }

    /// The address of its web page, if it has one. Anything on the network can say that it is a
    /// device and give an address, so one that would open something else, such as a program, isn't
    /// taken.
    pub fn web_page(&self) -> Option<&str> {
        let (kind, rest) = self.page.split_once("://")?;
        let is_web = kind.eq_ignore_ascii_case("http") || kind.eq_ignore_ascii_case("https");
        let is_whole = !rest.is_empty() && !self.page.contains([' ', '"', '\\']);
        (is_web && is_whole).then_some(&self.page)
    }

    /// Its item in the contents pane.
    pub fn entry(&self) -> Entry {
        Entry {
            name: self.path.clone(),
            is_dir: self.is_computer(),
            ..Entry::default()
        }
    }

    /// What the columns have.
    pub fn details(&self) -> Drive {
        Drive {
            root: self.path.clone(),
            network_location: self.location.clone(),
            workgroup: self.workgroup.clone(),
            ..Drive::default()
        }
    }
}

/// What an item ID list has in place of a path, before `hex` of it. No path starts with it.
pub const ID_LIST: &str = "id-list:";

/// Bytes as text.
pub fn hex(bytes: &[u8]) -> String {
    let digit = |half: u8| char::from_digit(half as u32, 16).unwrap_or_default();
    (bytes.iter())
        .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)])
        .collect()
}

/// The bytes that `hex` made such text of.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u8>> = text
        .chars()
        .map(|digit| digit.to_digit(16).map(|half| half as u8))
        .collect();
    let digits = digits.filter(|digits| digits.len() % 2 == 0)?;
    Some(digits.chunks(2).map(|two| two[0] << 4 | two[1]).collect())
}

/// The shell's path of a device in Network, from the name of its entry. None for anything else.
pub fn device_path(name: &str) -> Option<&str> {
    name.starts_with("::")
        .then(|| name.rfind('\\'))?
        .map(|end| &name[..end])
}

/// How Windows is set up for seeing other computers, and for being seen by them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sharing {
    /// Whether this computer is on a network at all.
    pub connected: bool,
    pub discovery: bool,
    pub files: bool,
    /// Whether it is on a network that is public, where others aren't to be trusted.
    pub public: bool,
}

impl Sharing {
    /// The line in which that process tells of it. It can't be taken for one of `Neighbour::line`.
    pub fn line(self) -> String {
        let flags = [self.connected, self.discovery, self.files, self.public];
        flags
            .map(|on| if on { '1' } else { '0' })
            .into_iter()
            .collect()
    }

    pub fn from_line(line: &str) -> Option<Sharing> {
        let on = |digit: &u8| match digit {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        };
        let [connected, discovery, files, public] = line.as_bytes() else {
            return None;
        };
        Some(Sharing {
            connected: on(connected)?,
            discovery: on(discovery)?,
            files: on(files)?,
            public: on(public)?,
        })
    }

    /// What the bar above Network says, in Explorer's words. None if there is nothing to say.
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Sharing {
                connected: false, ..
            } => Some("This computer is not connected to a network. Click to connect\u{2026}"),
            Sharing {
                discovery: false,
                files: false,
                ..
            } => Some(
                "Network discovery and file sharing are turned off. Network computers and devices \
                 are not visible. Click to change\u{2026}",
            ),
            Sharing {
                discovery: false, ..
            } => Some(
                "Network discovery is turned off. Network computers and devices are not visible. \
                 Click to change\u{2026}",
            ),
            Sharing { files: false, .. } => Some(
                "File sharing is turned off. Some network computers and devices might not be \
                 visible. Click to change\u{2026}",
            ),
            _ => None,
        }
    }
}

/// Splits a path to the files of a Linux distribution (WSL), "\\\\wsl.localhost\\Ubuntu\\home",
/// into the root that holds the distributions, "\\\\wsl.localhost", and the names under it.
/// Windows has two names for the root. None for other paths.
///
/// Rust doesn't take the root alone for a network path, and so not for the parent of the others.
pub fn linux_path(path: &Path) -> Option<(PathBuf, Vec<String>)> {
    let text = path.to_string_lossy().replace('/', "\\");
    let mut parts = text.strip_prefix("\\\\")?.split('\\');
    let server = parts.next()?;
    let is_linux = ["wsl.localhost", "wsl$"]
        .iter()
        .any(|name| server.eq_ignore_ascii_case(name));
    is_linux.then(|| {
        let names = parts.filter(|name| !name.is_empty()).map(str::to_owned);
        (PathBuf::from(format!("\\\\{server}")), names.collect())
    })
}

/// Whether a path is the root that holds the Linux distributions.
pub fn is_linux_root(path: &Path) -> bool {
    linux_path(path).is_some_and(|(_, names)| names.is_empty())
}

/// Where Up goes from a folder. From a drive that is "This PC", whose path is empty, from a
/// Linux distribution "Linux", and from what a computer shares that computer, and then "Network". From
/// those, or from Home, there is nowhere to go.
pub fn up_from(folder: &Path) -> Option<PathBuf> {
    if is_home(folder) || is_network_root(folder) {
        return None;
    }
    if let Some(names) = network_path(folder)
        && names.len() <= 2
    {
        return Some(match names.len() {
            1 => PathBuf::from(NETWORK),
            _ => PathBuf::from(format!("\\\\{}", names[0])),
        });
    }
    if let Some((root, names)) = linux_path(folder)
        && names.len() < 2
    {
        return (!names.is_empty()).then_some(root);
    }
    if is_drive_root(&folder.to_string_lossy()) {
        return Some(PathBuf::new());
    }
    folder.parent().map(Path::to_path_buf)
}

/// Text, such as a path, as one command-line argument, quoted for Windows' rules (as Rust's own
/// argument parsing reads them): a quote gets a backslash before it, and backslashes before a
/// quote, or at the end as in "C:\\", are doubled so they don't escape it.
pub fn command_line_arg(text: &str) -> String {
    let mut arg = String::from("\"");
    let mut backslashes = 0;
    for c in text.chars() {
        if c == '"' {
            arg.push_str(&"\\".repeat(backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        arg.push(c);
    }
    arg.push_str(&"\\".repeat(backslashes));
    arg.push('"');
    arg
}

/// The text Explorer's "Copy as path" puts on the clipboard: each path in double quotes,
/// one per line.
pub fn copy_as_path_text(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| format!("\"{}\"", p.display()))
        .collect::<Vec<_>>()
        .join("\r\n")
}

// ---- Undo and redo ----

/// What has been done, for Undo, and what was undone, for Redo, each with the latest last.
/// An action is taken off its list to be reversed, and what really came of it is put on the
/// other one.
pub struct History<A> {
    done: Vec<A>,
    undone: Vec<A>,
}

impl<A> Default for History<A> {
    fn default() -> Self {
        History {
            done: Vec::new(),
            undone: Vec::new(),
        }
    }
}

impl<A> History<A> {
    /// Something new was done. What was undone before it can't be done again, as it may no
    /// longer make sense.
    pub fn did(&mut self, action: A) {
        self.done.push(action);
        self.undone.clear();
    }

    /// Something was done that can't be undone. Neither can what was done before it, as it may
    /// have been to the files that are gone now.
    pub fn did_for_good(&mut self) {
        self.done.clear();
        self.undone.clear();
    }

    /// An action from `take_done` was undone.
    pub fn undid(&mut self, action: A) {
        self.undone.push(action);
    }

    /// An action from `take_undone` was done again.
    pub fn redid(&mut self, action: A) {
        self.done.push(action);
    }

    pub fn take_done(&mut self) -> Option<A> {
        self.done.pop()
    }

    pub fn take_undone(&mut self) -> Option<A> {
        self.undone.pop()
    }

    pub fn last_done(&self) -> Option<&A> {
        self.done.last()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
}

// ---- Quick access ----

/// What the right-click menu offers to do with the folders, or the files, it is for.
#[derive(Debug, PartialEq)]
pub enum PinChoice {
    Pin(Vec<PathBuf>),
    Unpin(Vec<PathBuf>),
}

/// Offers to pin the items that aren't yet, or to unpin them all if they are. `items` are
/// (path, whether it is a folder). None if they aren't all `folders`, or all files if that is
/// false: as in Explorer, only folders and drives can be pinned to Quick access, and only files
/// can be favourites.
pub fn pin_choice(
    items: Vec<(PathBuf, bool)>,
    pinned: &[PathBuf],
    folders: bool,
) -> Option<PinChoice> {
    if items.is_empty() || items.iter().any(|&(_, is_dir)| is_dir != folders) {
        return None;
    }
    let (already, new): (Vec<_>, Vec<_>) = items
        .into_iter()
        .map(|(path, _)| path)
        .partition(|path| pinned.iter().any(|p| recycle::same_path(p, path)));
    Some(if new.is_empty() {
        PinChoice::Unpin(already)
    } else {
        PinChoice::Pin(new)
    })
}

/// What changed in Windows' own lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QuickChange {
    /// The recent files or the favourites, which are in one file. Every file opened in any program
    /// changes it.
    Files,
    /// The pinned folders and those used often, or possibly any of the lists.
    Folders,
}

/// Which list a path is of the file of, if it is one that Windows keeps them in. Their names are
/// hashes, the same on every computer. The path may be followed by nulls.
pub fn quick_access_file(path: &str) -> Option<QuickChange> {
    let path = path.split('\0').next().unwrap_or_default();
    let name = path.rsplit('\\').next().unwrap_or_default();
    let is = |file: &str| name.eq_ignore_ascii_case(file);
    if is("f01b4d95cf55d32a.automaticDestinations-ms") {
        Some(QuickChange::Folders)
    } else if is("5f7b5f1e01b83767.automaticDestinations-ms") {
        Some(QuickChange::Files)
    } else {
        None
    }
}

/// The two values that a pointer from Windows leads to, or None if it leads nowhere.
///
/// # Safety
/// Unless `first` is null, there must be two values there.
pub unsafe fn read_pair<T: Copy>(first: *const T) -> Option<[T; 2]> {
    unsafe { first.cast::<[T; 2]>().as_ref().copied() }
}

/// How many rows it takes to lay out `count` tiles in a space, at least one to a row.
pub fn tile_rows(count: usize, tile: i32, space: i32) -> i32 {
    let across = (space / tile.max(1)).max(1);
    (count as i32 + across - 1) / across
}

/// How far down to scroll a page that is scrolled to `now`, in a pane of this height, so that what
/// is between `top` and `bottom` on it can be seen. As little as is needed, and if it doesn't fit,
/// its top is what shows.
pub fn scroll_to_show(now: i32, height: i32, top: i32, bottom: i32) -> i32 {
    now.max(bottom - height).min(top)
}

/// How far one notch of the mouse wheel scrolls. `lines` is Windows' setting, whose largest number
/// stands for a whole pane.
pub fn wheel_step(lines: u32, row: i32, height: i32) -> i32 {
    let page = (height - row).max(row);
    i32::try_from(lines).map_or(page, |lines| lines.saturating_mul(row).min(page))
}

/// Where a menu `height` tall that is opened at `y` goes, on a screen that has room from `top` to
/// `bottom`: whether it is above that point, and whether its lower end is the nearer one.
pub fn menu_direction(y: i32, height: i32, top: i32, bottom: i32) -> (bool, bool) {
    if y + height <= bottom {
        (false, false)
    } else if y - height >= top {
        (true, true)
    } else {
        // It fits neither under nor above, so Windows moves it up as far as it has to.
        let start = (bottom - height).max(top);
        (false, bottom - y < y - start)
    }
}

// ---- The letters that pick the items of the right-click menu ----

/// The letter that picks a menu item with this text, which is the one after an "&", in upper case.
pub fn access_key(text: &str) -> Option<char> {
    let mut letters = text.split('\t').next()?.chars();
    while let Some(letter) = letters.next() {
        // Two stand for the character itself.
        if letter == '&'
            && let Some(key) = letters.next().filter(|&key| key != '&')
        {
            return key.to_uppercase().next();
        }
    }
    None
}

/// What the badges of items with these letters say. Those that share a letter are numbered.
pub fn key_badges(keys: &[char]) -> Vec<String> {
    let keys: Vec<char> = keys.iter().map(char::to_ascii_uppercase).collect();
    (keys.iter().enumerate())
        .map(|(index, key)| {
            let same = |keys: &[char]| keys.iter().filter(|&other| other == key).count();
            match same(&keys) {
                1 => key.to_string(),
                _ => format!("{key}{}", same(&keys[..=index])),
            }
        })
        .collect()
}

#[derive(Debug, PartialEq)]
pub enum TypedKey {
    /// Picks the item with this badge.
    Picks(usize),
    /// This is the start of more than one badge, whose number has to be typed.
    Starts(String),
    Nothing,
}

/// What typing a letter or number does, after `before`.
pub fn typed_key(badges: &[String], before: &str, typed: char) -> TypedKey {
    let typed: String = typed.to_uppercase().collect();
    let together = format!("{before}{typed}");
    if let Some(index) = badges.iter().position(|badge| *badge == together) {
        TypedKey::Picks(index)
    } else if badges.iter().any(|badge| badge.starts_with(&together)) {
        TypedKey::Starts(together)
    } else {
        TypedKey::Nothing
    }
}

// ---- Other programs' items on the right-click menu ----

/// One of an app's commands for the right-click menu, as the app's manifest declares it.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuExtension {
    /// The id, in its package, of the app that it belongs to.
    pub app: String,
    /// The file with that app's picture, in the package.
    pub logo: String,
    /// What it is for: "*" (files), ".txt", "Directory", "Directory\\Background" or "Drive".
    pub kinds: Vec<String>,
    /// The COM class that does it, without braces.
    pub class: String,
}

/// What a right-click menu is for, as far as these commands go.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuItemKind {
    /// With its extension, with the dot.
    File(String),
    Folder,
    Drive,
    /// The folder being shown, from its empty space.
    Background,
}

impl MenuExtension {
    /// Whether it is for all of these items.
    pub fn suits(&self, items: &[MenuItemKind]) -> bool {
        let has = |wanted: &str| self.kinds.iter().any(|k| k.eq_ignore_ascii_case(wanted));
        !items.is_empty()
            && items.iter().all(|item| match item {
                MenuItemKind::File(extension) => {
                    has("*") || !extension.is_empty() && has(extension)
                }
                MenuItemKind::Folder => has("Directory"),
                MenuItemKind::Drive => has("Drive"),
                MenuItemKind::Background => has("Directory\\Background"),
            })
    }
}

/// The commands for the right-click menu in a package's manifest, in its order.
///
/// Not a full XML reader: it goes through the tags by name, whatever their namespaces.
pub fn menu_extensions(manifest: &str) -> Vec<MenuExtension> {
    let mut found: Vec<MenuExtension> = Vec::new();
    let mut app = String::new();
    let mut logo = String::new();
    let mut kind = None;
    let mut rest = manifest;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let Some((tag, after)) = rest.split_once('>') else {
            break;
        };
        rest = after;
        let name = tag.split(|c: char| c.is_whitespace()).next();
        // The end of an item type sets `kind` back too, as it has no attributes. Other parts of a
        // manifest have verbs of another sort.
        let name = name.unwrap_or_default().trim_matches('/');
        match name.rsplit(':').next().unwrap_or_default() {
            "Application" => app = xml_attribute(tag, "Id").unwrap_or_default(),
            // Before the app's extensions. Its end tag has no attributes.
            "VisualElements" => {
                if let Some(file) = xml_attribute(tag, "Square44x44Logo") {
                    logo = file;
                }
            }
            "ItemType" => kind = xml_attribute(tag, "Type"),
            "Verb" => {
                let (Some(kind), Some(class)) = (&kind, xml_attribute(tag, "Clsid")) else {
                    continue;
                };
                let class = class.trim_matches(['{', '}']).to_ascii_uppercase();
                match (found.iter_mut()).find(|e| e.class == class && e.app == app) {
                    Some(extension) => extension.kinds.push(kind.clone()),
                    None => found.push(MenuExtension {
                        app: app.clone(),
                        logo: logo.clone(),
                        kinds: vec![kind.clone()],
                        class,
                    }),
                }
            }
            _ => {}
        }
    }
    found
}

/// The value of an attribute in an XML tag.
fn xml_attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        // The value before each quote that opens one ends in the name and "=".
        let start = rest.find(['"', '\''])?;
        let quote = &rest[start..=start];
        let (value, after) = rest[start + 1..].split_once(quote)?;
        let before = rest[..start].trim_end().strip_suffix('=')?.trim_end();
        if before.rsplit(char::is_whitespace).next() == Some(name) {
            return Some(value.to_owned());
        }
        rest = after;
    }
}

/// The family name of a package, which its apps' ids start with, from its full name:
/// "Name_1.0.0.0_x64__publisher" is of "Name_publisher".
pub fn package_family(full_name: &str) -> Option<String> {
    let (name, rest) = full_name.split_once('_')?;
    let (_, publisher) = rest.rsplit_once('_')?;
    Some(format!("{name}_{publisher}"))
}

/// Whether the process that showed "Show more options" can end after what was picked there, given
/// how long ago it last had a window or something on the clipboard, and how long ago an extension
/// last held on to it. It stays for a while after either, for extensions that go on working
/// without telling Windows, as they can in Explorer. But some never let go, and the program's file
/// can't be deleted or replaced while the process is there, so that only counts for a minute.
pub fn menu_process_is_done(last_used: Duration, last_held: Duration) -> bool {
    const LINGER: Duration = Duration::from_secs(10);
    const LONGEST_HELD: Duration = Duration::from_secs(60);
    last_used >= LINGER && (last_held >= LINGER || last_used >= LONGEST_HELD)
}

/// Whether Windows can share some items, given which of them are folders. As in Explorer, that is
/// only for files.
pub fn can_share(folders: &[bool]) -> bool {
    !folders.is_empty() && !folders.contains(&true)
}

/// Whether one of Windows' commands for a drive is on the first right-click menu too, as in
/// Explorer: those of BitLocker (such as "encrypt-bde-elev" and "manage-bde"), Format, Eject and,
/// for a network drive, Disconnect.
pub fn is_drive_command(verb: &str) -> bool {
    let verb = verb.to_ascii_lowercase();
    matches!(verb.as_str(), "format" | "eject" | "disconnectnetworkdrive")
        || verb.split('-').any(|part| part == "bde")
}

/// Whether Windows has put the commands of app packages on a menu, which it does some time after a
/// process first made one. `expected` are the classes of those that are for such items; `verbs` are
/// Windows' names for the commands on the menu, which for these are their classes. In a cloud's
/// folders some with a class are there at once, such as Manage devices, but none of the expected.
pub fn has_packaged(verbs: &[String], expected: &[String]) -> bool {
    expected.is_empty()
        || verbs.iter().any(|verb| {
            let class = verb.trim_matches(['{', '}']);
            expected
                .iter()
                .any(|known| known.eq_ignore_ascii_case(class))
        })
}

/// What `order_in_cloud` goes by for each item of a menu.
#[derive(Default)]
pub struct ClassicItem {
    /// Windows' name for it, if it has one.
    pub verb: String,
    pub is_line: bool,
    pub has_submenu: bool,
}

/// The places of the items that Explorer's navigation pane has right after the first one, for a
/// cloud and the folders in it: the other programs' commands, which Windows itself puts under those
/// of the cloud. Other submenus than those of app packages stay there. None if the second group
/// doesn't have the commands of a cloud.
pub fn order_in_cloud(items: &[ClassicItem]) -> Option<Vec<usize>> {
    let mut groups = items.split(|item| item.is_line);
    let (first, clouds) = (groups.next()?, groups.next()?);
    let is_clouds = |item: &ClassicItem| {
        let verbs = ["MakeAvailableOffline", "MakeAvailableOnline"];
        (verbs.iter()).any(|verb| item.verb.eq_ignore_ascii_case(verb))
    };
    if !clouds.iter().any(is_clouds) {
        return None;
    }
    let start = first.len() + clouds.len() + 2;
    let moved = (groups.next().unwrap_or_default().iter().enumerate())
        .filter(|(_, item)| !item.has_submenu || item.verb.starts_with('{'))
        .map(|(place, _)| start + place);
    Some(moved.collect())
}

/// Which items of a folder's own menu, the one of its empty space, are put on the menu of its item
/// in the navigation pane, as in Explorer. `known` is what is there already. Each item is its text
/// and Windows' name for it.
pub fn is_added_in_pane(text: &str, verb: &str, known: &[String]) -> bool {
    // Those are for what the item menu has, or for the pane with the files.
    let left_out = ["paste", "pastelink", "undo", "redo"];
    !left_out.iter().any(|left| left.eq_ignore_ascii_case(verb))
        && !known.contains(&text.replace('&', ""))
}

/// The name for the folder that a copy of a whole drive makes, from the drive's name, such as
/// "Dev (D:)". It can't have the colon.
pub fn drive_copy_name(shown: &str) -> String {
    let name: String = (shown.chars())
        .filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c))
        .collect();
    name.trim().to_owned()
}

/// How a drive that was renamed is shown, from how it was: "Dev (D:)" becomes "Work (D:)". None if
/// only Windows can tell, as for a drive that has no name any more.
pub fn renamed_drive(shown: &str, was: &str, name: &str) -> Option<String> {
    let known = !was.is_empty() && !name.is_empty() && shown.contains(was);
    known.then(|| shown.replacen(was, name, 1))
}

/// What the app does itself when it is picked from "Show more options", which has Windows' own
/// commands. It does them in its own window, can undo them, and shows what was cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShellCommand {
    Open,
    NewTab,
    NewWindow,
    Cut,
    Copy,
    CopyPath,
    Paste,
    /// Makes shortcuts to what was copied.
    PasteShortcut,
    CreateShortcut,
    Rename,
    Share,
    Delete,
    Undo,
}

/// Which of those the app can do with what the menu is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellCommands {
    /// It is one item that the app opens itself, such as a folder.
    pub open: bool,
    /// Cut and Delete. Not for a drive, say, or what is in a ZIP file.
    pub change: bool,
    /// For drives too.
    pub rename: bool,
    /// For OneDrive and the Quick access links too.
    pub copy: bool,
    pub paste: bool,
    /// What is on the clipboard was copied, not cut, and there is a folder for shortcuts to it.
    pub paste_shortcut: bool,
    /// Create shortcut. Not for what is in a ZIP file.
    pub link: bool,
    /// Only for files, and not for those in a ZIP file.
    pub share: bool,
}

impl ShellCommand {
    pub const ALL: [ShellCommand; 13] = [
        ShellCommand::Open,
        ShellCommand::NewTab,
        ShellCommand::NewWindow,
        ShellCommand::Cut,
        ShellCommand::Copy,
        ShellCommand::CopyPath,
        ShellCommand::Paste,
        ShellCommand::PasteShortcut,
        ShellCommand::CreateShortcut,
        ShellCommand::Rename,
        ShellCommand::Share,
        ShellCommand::Delete,
        ShellCommand::Undo,
    ];

    /// The command with one of Windows' own names for them. None for what is left to Windows and
    /// to other programs.
    pub fn from_verb(verb: &str, can: ShellCommands) -> Option<ShellCommand> {
        Some(match verb.to_ascii_lowercase().as_str() {
            "open" | "explore" if can.open => ShellCommand::Open,
            "opennewtab" if can.open => ShellCommand::NewTab,
            "opennewwindow" | "opennewprocess" if can.open => ShellCommand::NewWindow,
            "cut" if can.change => ShellCommand::Cut,
            "copy" if can.copy => ShellCommand::Copy,
            "copyaspath" => ShellCommand::CopyPath,
            "paste" if can.paste => ShellCommand::Paste,
            "pastelink" if can.paste_shortcut => ShellCommand::PasteShortcut,
            "link" if can.link => ShellCommand::CreateShortcut,
            "rename" if can.rename => ShellCommand::Rename,
            // Its window has to be over one of the same process.
            "windows.modernshare" if can.share => ShellCommand::Share,
            "delete" if can.change => ShellCommand::Delete,
            "undo" => ShellCommand::Undo,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_have_numbers() {
        let number = Some(0x018D5C66_4533_4307_9B53_224DE2ED1FE6);
        let text = "{018D5C66-4533-4307-9B53-224DE2ED1FE6}";
        assert_eq!(class_number(text), number);
        assert_eq!(class_number(&text.to_lowercase()), number);
        for wrong in ["", "{}", "Dropbox", "018D5C66-4533-4307-9B53-224DE2ED1FE6"] {
            assert_eq!(class_number(wrong), None);
        }
        assert_eq!(
            class_number("{018D5C66-4533-4307-9B53-224DE2ED1FE6A}"),
            None
        );
        assert_eq!(class_number("{018D5C66-4533-4307-9B53-224DE2ED1FEX}"), None);
    }

    #[test]
    fn the_app_opens_to_what_was_picked() {
        assert_eq!(start_choice(true, None, &[7, 8]), 0);
        assert_eq!(start_choice(false, None, &[7, 8]), 1);
        assert_eq!(start_choice(true, Some(7), &[7, 8]), 2);
        assert_eq!(start_choice(true, Some(8), &[7, 8]), 3);
        // The same one when others come or go.
        assert_eq!(start_choice(true, Some(8), &[8]), 2);
        // Signed out.
        assert_eq!(start_choice(true, Some(8), &[7]), 0);
        assert_eq!(start_choice(true, Some(8), &[]), 0);
    }

    #[test]
    fn details_come_back_from_their_lines() {
        let read = |label, text| read_detail_line(&detail_line(label, text));
        let both = |label: &str, text: &str| Some((label.to_owned(), text.to_owned()));
        assert_eq!(
            read("Dimensions", "300 x 200"),
            both("Dimensions", "300 x 200")
        );
        // Each has to stay on one line, and in its own part of it.
        assert_eq!(
            read("Com\tments", "One\ntwo\tthree"),
            both("Com ments", "One two three")
        );
        assert_eq!(read_detail_line("nothing"), None);
    }

    #[test]
    fn large_icons_shrink_unless_they_are_small_ones_in_a_corner() {
        // Half see-through white, which shrinks to the same, premultiplied.
        let full = vec![0x80FF_FFFF; 64];
        assert_eq!(
            shrink_large_icon(full.clone(), 8, 2, 4),
            Some(vec![0x8080_8080; 16])
        );
        assert_eq!(shrink_large_icon(full, 8, 2, 8).map(|p| p.len()), Some(64));
        let corner = (0..64).map(|i| if i % 8 < 2 && i / 8 < 2 { u32::MAX } else { 0 });
        assert_eq!(shrink_large_icon(corner.collect(), 8, 2, 4), None);
    }

    #[test]
    fn pictures_fill_their_space_in_one_direction() {
        let space = (300, 220);
        assert_eq!(fit_picture((1200, 800), space), (300, 200));
        assert_eq!(fit_picture((800, 1200), space), (147, 220));
        // As in Explorer, small ones are made larger.
        assert_eq!(fit_picture((40, 30), space), (293, 220));
        assert_eq!(fit_picture((300, 220), space), space);
        assert_eq!(fit_picture((10_000, 1), space), (300, 1));
        assert_eq!(fit_picture((0, 0), (0, 0)), (1, 1));
    }

    #[test]
    fn scrolls_only_as_far_as_needed() {
        // In sight already.
        assert_eq!(scroll_to_show(100, 300, 150, 180), 100);
        // Above and below what is in sight.
        assert_eq!(scroll_to_show(100, 300, 40, 70), 40);
        assert_eq!(scroll_to_show(100, 300, 390, 420), 120);
        // Too tall to fit.
        assert_eq!(scroll_to_show(0, 300, 200, 900), 200);
    }

    #[test]
    fn the_wheel_scrolls_by_lines_or_a_pane() {
        assert_eq!(wheel_step(3, 24, 500), 72);
        assert_eq!(wheel_step(0, 24, 500), 0);
        assert_eq!(wheel_step(100, 24, 500), 476);
        assert_eq!(wheel_step(u32::MAX, 24, 500), 476);
    }

    #[test]
    fn details_of_files_folders_and_drives() {
        let folder = Path::new(r"C:\Users");
        let date = |ticks: u64| match ticks {
            0 => String::new(),
            ticks => format!("day {ticks}"),
        };
        let rows = |entry: &Entry, folder: &Path, drive: Option<&Drive>| {
            detail_rows(entry, "Kind", folder, drive, &date)
                .into_iter()
                .map(|(label, value)| format!("{label}: {value}"))
                .collect::<Vec<_>>()
        };
        let mut entry = Entry {
            name: "a.txt".into(),
            size: 2048,
            modified: 3,
            created: 2,
            ..Entry::default()
        };
        let all = [
            "Type: Kind",
            "Size: 2.00 KB",
            r"File location: C:\Users",
            "Date modified: day 3",
            "Date created: day 2",
        ];
        assert_eq!(rows(&entry, folder, None), all);
        // What isn't known is left out.
        entry.created = 0;
        assert_eq!(rows(&entry, folder, None), all[..4]);
        // A search result says itself where it is.
        entry.name = r"C:\Users\Me\a.txt".into();
        assert_eq!(rows(&entry, folder, None)[2], r"File location: C:\Users\Me");
        entry.is_dir = true;
        entry.name = "Me".into();
        assert_eq!(rows(&entry, folder, None), [all[0], all[2], all[3]]);

        let drive = Drive {
            space: Some(Space {
                total: 4 << 30,
                free: 1 << 30,
            }),
            file_system: "NTFS".into(),
            ..Drive::default()
        };
        entry.name = r"C:\".into();
        assert_eq!(
            rows(&entry, Path::new(""), Some(&drive)),
            [
                "Type: Kind",
                "Total Size: 4.00 GB",
                "Free Space: 1.00 GB",
                "File System: NTFS"
            ]
        );
    }

    #[test]
    fn details_from_windows_are_not_repeated() {
        assert!(is_further_detail("System.Image.Dimensions"));
        assert!(is_further_detail("System.Media.Duration"));
        assert!(!is_further_detail("System.Size"));
        assert!(!is_further_detail("System.DateModified"));
        assert_eq!(
            without_direction_marks("\u{202A}300 x 200\u{202C}"),
            "300 x 200"
        );
        assert_eq!(place_and_count("Music", 1), "Music (1 item)");
        assert_eq!(place_and_count("Music", 6), "Music (6 items)");
    }

    #[test]
    fn the_details_pane_leaves_room_for_the_others() {
        assert_eq!(details_width(300, 230, 1000, 450), 300);
        assert_eq!(details_width(900, 230, 1000, 450), 550);
        assert_eq!(details_width(100, 230, 1000, 450), 230);
        // There isn't enough for all.
        assert_eq!(details_width(300, 230, 500, 450), 230);
    }

    #[test]
    fn names_compare_without_case() {
        assert_eq!(cmp_ignore_case("Readme", "rEADME"), Ordering::Equal);
        assert_eq!(cmp_ignore_case("a", "B"), Ordering::Less);
        assert_eq!(cmp_ignore_case("_", "A"), Ordering::Less);
        assert_eq!(cmp_ignore_case("file", "File 2"), Ordering::Less);
        assert_eq!(cmp_ignore_case("CAFÉ 2", "café 1"), Ordering::Greater);
        assert_eq!(cmp_ignore_case("cafz", "café"), Ordering::Less);
        assert_eq!(cmp_ignore_case("É", "e"), Ordering::Greater);
    }

    #[test]
    fn search_results_go_by_their_paths() {
        let entry = |name: &str| Entry {
            name: name.into(),
            ..Entry::default()
        };
        for (name, file_name, folder) in [
            ("a.txt", "a.txt", ""),
            ("C:\\", "C:\\", ""),
            ("C:\\a.txt", "a.txt", "C:\\"),
            ("C:\\Work.old\\Plans", "Plans", "C:\\Work.old"),
            ("\\\\pc\\share\\a.txt", "a.txt", "\\\\pc\\share"),
        ] {
            let entry = entry(name);
            assert_eq!((entry.file_name(), entry.folder()), (file_name, folder));
        }
        assert_eq!(entry("C:\\Work.old\\Plans").extension(), "");

        // By name whatever folder they are in, or by folder.
        let mut found = ["C:\\b\\1.txt", "C:\\a\\3.txt", "C:\\a\\2.txt"].map(entry);
        let mut sorted = |by| {
            sort_entries(&mut found, by, true, &|_| "", &[]);
            found.each_ref().map(|e| e.file_name().to_owned()).concat()
        };
        assert_eq!(sorted(Column::Name), "1.txt2.txt3.txt");
        assert_eq!(sorted(Column::Folder), "2.txt3.txt1.txt");
    }

    #[test]
    fn a_search_adds_the_folder_column() {
        use Column::*;
        let shown = |columns: Columns| columns.left_to_right().collect::<Vec<_>>();
        let columns = Columns::new([Size, Name, Type]);
        let searching = columns.for_page(true, false);
        assert_eq!(shown(searching), [Size, Name, Folder, Type]);
        assert_eq!(searching.for_page(false, false), columns);
        // It stays where it was dragged to.
        let dragged = Columns::new([Folder, Name]);
        assert_eq!(dragged.for_page(true, false), dragged);
        assert_eq!(shown(dragged.for_page(false, false)), [Name]);
        assert!(!Column::choices(false).contains(&Folder));
        assert!(Column::choices(true).contains(&Folder));
    }

    #[test]
    fn found_items_are_read_from_their_paths() {
        let folder = std::env::temp_dir().join(format!("rsfe-found-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.txt");
        fs::write(&file, "four").unwrap();
        let found = read_found(&file, HiddenItems::None).unwrap();
        assert_eq!(Path::new(&found.name), file);
        assert_eq!((found.is_dir, found.size), (false, 4));
        assert!(read_found(&folder, HiddenItems::None).unwrap().is_dir);
        assert_eq!(
            read_found(&folder.join("gone.txt"), HiddenItems::None),
            None
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn found_items_are_read_again_where_something_changed() {
        let root = std::env::temp_dir().join(format!("rsfe-reread-{}", std::process::id()));
        let inner = root.join("Sub").join("Inner");
        fs::create_dir_all(&inner).unwrap();
        let (top, deep) = (root.join("Top.txt"), inner.join("Deep.txt"));
        fs::write(&top, "1").unwrap();
        fs::write(&deep, "1").unwrap();
        let read = |path: &PathBuf| read_found(path, HiddenItems::None).unwrap();
        let shown = vec![read(&top), read(&deep)];
        let sizes = |entries: &[Entry]| entries.iter().map(|e| e.size).collect::<Vec<_>>();
        let reread = |shown: &[Entry], gone: &[Entry], changed: &[PathBuf]| {
            reread_found(shown.to_vec(), gone.to_vec(), changed, HiddenItems::None)
        };

        // Only what is in the changed folder itself is looked at.
        fs::write(&top, "22").unwrap();
        fs::write(&deep, "22").unwrap();
        let at_root = [root.clone()];
        let (found, gone) = reread(&shown, &[], &at_root);
        assert_eq!((sizes(&found), gone.len()), (vec![2, 1], 0));
        let (found, _) = reread(&shown, &[], &[inner.clone(), root.clone()]);
        assert_eq!(sizes(&found), [2, 2]);

        // What was in a folder that is gone goes with it, and comes back with it.
        let away = root.join("Away");
        fs::rename(root.join("Sub"), &away).unwrap();
        let (found, gone) = reread(&shown, &[], &at_root);
        assert_eq!((found.len(), gone.len()), (1, 1));
        assert_eq!(Path::new(&gone[0].name), deep);
        fs::rename(&away, root.join("Sub")).unwrap();
        // Not looked for after a change somewhere else.
        let elsewhere = [std::env::temp_dir().join("rsfe-elsewhere")];
        assert_eq!(reread(&found, &gone, &elsewhere).1.len(), 1);
        let (found, gone) = reread(&found, &gone, &at_root);
        assert_eq!((sizes(&found), gone.len()), (vec![2, 2], 0));

        // The changed folder is gone itself.
        fs::remove_dir_all(&root).unwrap();
        let (found, gone) = reread(&found, &gone, &[inner]);
        assert_eq!((found.len(), gone.len()), (1, 1));
    }

    #[test]
    fn items_in_archives_are_read_from_their_lines() {
        let line = archived_line("C:\\a.zip\\In\\b.txt", false, 12, 34);
        let entry = read_found_line(&line, HiddenItems::None).unwrap();
        assert_eq!(entry.name, "C:\\a.zip\\In\\b.txt");
        assert_eq!(
            (entry.file_name(), entry.folder()),
            ("b.txt", "C:\\a.zip\\In")
        );
        assert_eq!((entry.size, entry.modified), (12, 34));
        assert!(entry.in_archive && !entry.is_dir);
        let line = archived_line("C:\\a.zip\\In", true, 0, 0);
        let entry = read_found_line(&line, HiddenItems::None).unwrap();
        assert!(entry.is_dir && !entry.is_real_folder());

        let folder = std::env::temp_dir().join(format!("rsfe-line-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let line = folder.to_string_lossy();
        let entry = read_found_line(&line, HiddenItems::None).unwrap();
        assert!(entry.is_real_folder() && !entry.in_archive);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(read_found_line(&line, HiddenItems::None), None);
    }

    #[test]
    fn items_in_archives_go_and_come_back_with_them() {
        let root = std::env::temp_dir().join(format!("rsfe-archive-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let zip = root.join("Pack.zip");
        fs::write(&zip, "").unwrap();
        let inside = zip.join("In").join("b.txt");
        assert_eq!(archive_of(&inside), Some(zip.as_path()));
        assert_eq!(archive_of(&zip), None);
        let line = archived_line(&inside.to_string_lossy(), false, 1, 2);
        let shown = [read_found_line(&line, HiddenItems::None).unwrap()];
        let changed = [root.clone()];
        let reread = |shown: &[Entry], gone: &[Entry]| {
            reread_found(shown.to_vec(), gone.to_vec(), &changed, HiddenItems::None)
        };
        assert_eq!(reread(&shown, &[]), (shown.to_vec(), vec![]));
        fs::remove_file(&zip).unwrap();
        assert_eq!(reread(&shown, &[]), (vec![], shown.to_vec()));
        fs::write(&zip, "").unwrap();
        assert_eq!(reread(&[], &shown), (shown.to_vec(), vec![]));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn search_filters_go_into_the_text() {
        let [date, kind, size] = &SEARCH_FILTERS;
        let text = date.choose("report", 3);
        assert_eq!(text, "report datemodified:last week");
        let text = size.choose(&text, 1);
        assert_eq!(text, "report datemodified:last week size:tiny");
        assert_eq!((date.chosen(&text), kind.chosen(&text)), (Some(3), None));
        // In the place of the one before it.
        let text = date.choose(&text, 0);
        assert_eq!(text, "report datemodified:today size:tiny");
        assert_eq!(size.chosen(&text), Some(1));
        assert_eq!(kind.choose("KIND:=Picture é", 0), "kind:=calendar é");
        assert_eq!(kind.chosen("Kind:=Picture"), Some(14));
        // What was typed can be something the menu doesn't have.
        assert_eq!(size.chosen("size:>10MB a"), None);
        assert_eq!(size.choose("size:>10MB a", 0), "size:empty a");
        assert_eq!(
            kind.choose("(kind:=\"web history\") b", 6),
            "(kind:=folder) b"
        );
        // Other words that end the same.
        assert_eq!(size.choose("filesize:1", 0), "filesize:1 size:empty");
        for filter in &SEARCH_FILTERS {
            for choice in 0..filter.choices.len() {
                assert_eq!(filter.chosen(&filter.choose("a", choice)), Some(choice));
            }
        }
    }

    #[test]
    fn search_filters_come_out_of_the_text() {
        let [date, kind, size] = &SEARCH_FILTERS;
        let text = "a datemodified:last week size:tiny";
        assert_eq!(date.remove(text), "a size:tiny");
        assert_eq!(size.remove(text), "a datemodified:last week");
        assert_eq!(kind.remove(text), text);
        assert_eq!(kind.remove("kind:=folder b"), "b");
        assert_eq!(kind.remove("kind:=folder"), "");
    }

    #[test]
    fn search_options_are_kept_for_later_searches() {
        let start = SearchOptions::from_bits(0);
        assert_eq!((start.subfolders, start.choices), (true, [None; 3]));
        let picked = SearchOptions {
            subfolders: false,
            choices: [None, Some(14), Some(1)],
        };
        assert_eq!(SearchOptions::from_bits(picked.to_bits()), picked);
        assert_eq!(SearchOptions::from_bits(0xFF_FFFF), start);

        let mut options = picked;
        assert_eq!(options.apply("a", None), "a kind:=picture size:tiny");
        // Another search, with a size of its own.
        let last = Some("a kind:=picture size:tiny");
        assert_eq!(
            options.apply("b size:huge", last),
            "b size:huge kind:=picture"
        );
        assert_eq!(options, picked);
        // The same search, with one of them deleted.
        assert_eq!(options.apply("a size:tiny", last), "a size:tiny");
        assert_eq!(options.choices, [None, None, Some(1)]);
        assert_eq!(options.apply("c", Some("a size:tiny")), "c size:tiny");
    }

    #[test]
    fn a_saved_search_can_hold_any_path() {
        let search = folder_only_search(Path::new(r"C:\Q&A\Café's"));
        assert!(search.contains(r#"<include path="C:\Q&amp;A\Café's" nonRecursive="true"/>"#));
    }

    #[test]
    fn paths_follow_a_renamed_folder() {
        let moved = |path: &str| moved_path(Path::new(path), Path::new("/a/b"), Path::new("/a/c"));
        // As text, as a path is the same with a slash at its end.
        let text = moved("/a/b").unwrap().to_string_lossy().into_owned();
        assert_eq!(text, "/a/c");
        assert_eq!(moved("/a/b/d.txt"), Some("/a/c/d.txt".into()));
        assert_eq!(moved("/a/bb"), None);
    }

    #[test]
    fn items_in_other_items_are_left_out() {
        let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            without_nested(paths(&["/a/b/c.txt", "/a/b", "/a/bb", "/d"])),
            paths(&["/a/b", "/a/bb", "/d"])
        );
    }

    #[test]
    fn only_read_only_and_system_folders_have_own_icons() {
        const FOLDER: u32 = 0x10;
        assert!(may_have_own_icon(FOLDER | 0x1));
        assert!(may_have_own_icon(FOLDER | 0x4 | 0x2));
        assert!(!may_have_own_icon(FOLDER));
        assert!(!may_have_own_icon(FOLDER | 0x2 | 0x20));
    }

    #[test]
    fn icons_shrink_without_dark_edges() {
        // A white pixel among see-through black ones stays white, only fainter.
        assert_eq!(
            shrink_icon(&[0xFFFF_FFFF, 0, 0, 0], 2, 1),
            Some(vec![0x40FF_FFFF])
        );
        assert_eq!(shrink_icon(&[0; 4], 2, 1), Some(vec![0]));
        assert_eq!(shrink_icon(&[0; 4], 2, 2), None);
    }

    #[test]
    fn windows_fit_the_screen() {
        // Left alone, moved, and shrunk.
        assert_eq!(fit_between(100, 500, 0, 1000), (100, 500));
        assert_eq!(fit_between(700, 500, 0, 1000), (500, 500));
        assert_eq!(fit_between(-1900, 2200, -1920, 0), (-1920, 1920));
    }

    const PLACE: WindowPlace = WindowPlace {
        left: -1500,
        top: 40,
        width: 900,
        height: 600,
        dpi: 96,
        maximized: true,
    };

    #[test]
    fn a_window_place_is_saved_whole() {
        assert_eq!(WindowPlace::from_bytes(&PLACE.to_bytes()), Some(PLACE));
        // What is shorter is read with zeros after it.
        assert_eq!(WindowPlace::from_bytes(&[0; WindowPlace::BYTES]), None);
        assert_eq!(WindowPlace::from_bytes(&[0xFF; WindowPlace::BYTES]), None);
        let huge = WindowPlace {
            width: i32::MAX,
            ..PLACE
        };
        assert_eq!(WindowPlace::from_bytes(&huge.to_bytes()), None);
    }

    #[test]
    fn a_window_looks_as_large_at_another_scaling() {
        let larger = PLACE.at_dpi(144);
        assert_eq!((larger.width, larger.height, larger.dpi), (1350, 900, 144));
        assert_eq!(larger.at_dpi(96), PLACE);
    }

    #[test]
    fn a_window_does_not_open_over_another() {
        let corner = |place: WindowPlace| (place.left, place.top);
        assert_eq!(PLACE.beside(&[(0, 0)], 26), PLACE);
        let taken = [(-1474, 66), (-1500, 40)];
        assert_eq!(corner(PLACE.beside(&taken, 26)), (-1448, 92));
    }

    #[test]
    fn a_window_opens_in_sight() {
        // Two monitors, the second lower than the first, with a taskbar on the first.
        let on_screen = |x: i32, y: i32| {
            (0..1920).contains(&x) && (0..1080).contains(&y)
                || (1920..3200).contains(&x) && (200..1224).contains(&y)
        };
        let work = [0, 0, 1920, 1040];
        let at = |left, top, width, height| WindowPlace {
            left,
            top,
            width,
            height,
            ..PLACE
        };
        let opens = |place: WindowPlace| place.in_sight(8, work, &on_screen);
        let same = [
            at(100, 100, 900, 600),
            // Snapped to the left half.
            at(-7, 0, 974, 1047),
            // On both monitors.
            at(1500, 300, 900, 600),
        ];
        for place in same {
            assert_eq!(opens(place), place);
        }
        // From a monitor that is gone, larger than the screen, and with its tabs beside the
        // second monitor.
        assert_eq!(opens(at(-1500, 40, 900, 600)), at(-8, 40, 900, 600));
        assert_eq!(opens(at(4000, 2000, 4000, 2000)), at(-8, 0, 1936, 1048));
        assert_eq!(opens(at(1500, 50, 900, 600)), at(1028, 50, 900, 600));
    }

    #[test]
    fn pictures_are_premultiplied_once() {
        let mut straight = [0x80FF_0000, 0xFF10_2030, 0x00FF_FFFF];
        assert!(premultiply(&mut straight));
        assert_eq!(straight, [0x8080_0000, 0xFF10_2030, 0]);
        let before = straight;
        assert!(premultiply(&mut straight));
        assert_eq!(straight, before);
        // Fully transparent, and an alpha that was never filled in.
        assert!(premultiply(&mut [0, 0]));
        let mut unfilled = [0x0012_3456, 0];
        assert!(!premultiply(&mut unfilled));
        assert_eq!(unfilled, [0x0012_3456, 0]);
    }

    #[test]
    fn pictures_shrink_to_fit() {
        assert_eq!(shrink(&[1; 6], 3, 3), None);
        assert_eq!(shrink(&[], 0, 3), None);
        // Each pair of pixels becomes their average, transparent ones included.
        let wide = [0xFF00_0000, 0xFF00_00FE, 0, 0x8080_0000];
        let small = vec![0xFF00_007F, 0x4040_0000];
        assert_eq!(shrink(&wide, 4, 2), Some((small, 2, 1)));
        // The proportions are kept.
        let (pixels, width, height) = shrink(&[7; 300 * 150], 300, 96).unwrap();
        assert_eq!((width, height), (96, 48));
        assert!(pixels.len() == 96 * 48 && pixels.iter().all(|&pixel| pixel == 7));
    }

    #[test]
    fn views_are_saved_by_number_and_zoom_in_order() {
        for (i, view) in View::ALL.into_iter().enumerate() {
            assert_eq!(view as usize, i + 1);
            assert_eq!(View::from_number(view as u64), Some(view));
        }
        assert_eq!(View::from_number(0), None);
        assert_eq!(View::from_number(9), None);
        assert_eq!(View::Details.zoomed(true), View::List);
        assert_eq!(View::Details.zoomed(false), View::Tiles);
        assert_eq!(View::ExtraLargeIcons.zoomed(true), View::ExtraLargeIcons);
        assert_eq!(View::Content.zoomed(false), View::Content);
    }

    #[test]
    fn pictures_grow_with_the_scaling_except_the_largest() {
        // As measured in File Explorer.
        for (scale, large, medium) in [(1.0, 96, 48), (1.25, 120, 60), (1.5, 144, 72)] {
            assert_eq!(View::ExtraLargeIcons.picture_pixels(scale), Some(256));
            assert_eq!(View::LargeIcons.picture_pixels(scale), Some(large));
            assert_eq!(View::MediumIcons.picture_pixels(scale), Some(medium));
        }
        assert_eq!(View::Details.picture_pixels(1.5), None);
    }

    #[test]
    fn up_from_a_drive_is_this_pc() {
        assert!(is_drive_root("C:\\") && is_drive_root("z:\\"));
        for path in ["", "C:", "C:\\Work", "\\\\server\\share\\", "1:\\"] {
            assert!(!is_drive_root(path), "{path}");
        }
        assert_eq!(up_from(Path::new("C:\\")), Some(PathBuf::new()));
        assert_eq!(up_from(Path::new("")), None);
        assert_eq!(up_from(Path::new(HOME)), None);
        let folder = Path::new("C:\\").join("Work");
        assert_eq!(up_from(&folder.join("Plans")), Some(folder));
    }

    #[test]
    fn linux_paths_are_told_from_other_network_paths() {
        let split = |path: &str| {
            linux_path(Path::new(path)).map(|(root, names)| {
                let root = root.to_string_lossy().into_owned();
                (root, names.join(">"))
            })
        };
        let is = |root: &str, names: &str| Some((root.to_owned(), names.to_owned()));
        assert_eq!(split("\\\\wsl.localhost"), is("\\\\wsl.localhost", ""));
        assert_eq!(split("\\\\WSL$\\Ubuntu\\"), is("\\\\WSL$", "Ubuntu"));
        assert_eq!(
            split("\\\\wsl.localhost\\Ubuntu\\home\\me"),
            is("\\\\wsl.localhost", "Ubuntu>home>me")
        );
        for path in [
            "",
            "C:\\wsl$",
            "\\\\wsl.localhost2\\Ubuntu",
            "\\\\server\\wsl$",
        ] {
            assert_eq!(split(path), None, "{path}");
        }
    }

    #[test]
    fn drives_of_paths() {
        let root = |path: &str| drive_root(Path::new(path));
        for path in ["S:\\", "S:\\Films\\Old", "S:"] {
            assert_eq!(root(path).as_deref(), Some("S:\\"), "{path}");
        }
        for path in ["", "\\\\NAS\\Films", "\\\\?\\S:\\x", HOME, NETWORK, "é:\\"] {
            assert_eq!(root(path), None, "{path}");
        }
    }

    #[test]
    fn why_a_folder_cannot_be_opened() {
        let text = |path: &str, error| unreachable_text(Path::new(path), error);
        assert!(text("C:\\Gone", 3).starts_with("Windows can't find 'C:\\Gone'."));
        assert!(text("C:\\Private", 5).starts_with("C:\\Private is not accessible."));
        assert!(text("D:\\", 21).starts_with("D:\\ is not accessible."));
        // The network path was not found.
        let off = text("\\\\NAS\\Films", 53);
        assert!(off.starts_with("Windows can't access '\\\\NAS\\Films'."));
        assert!(off.contains("your network"));
        // The spelling isn't the matter.
        assert!(!text("\\\\NAS\\Films", 5).contains("spelling"));
    }

    #[test]
    fn network_paths_are_told_from_others() {
        let names = |path: &str| network_path(Path::new(path));
        let some = |names: &[&str]| Some(names.iter().map(|&name| name.to_owned()).collect());
        assert_eq!(names("\\\\NAS"), some(&["NAS"]));
        assert_eq!(names("//NAS/"), some(&["NAS"]));
        assert_eq!(names("\\\\NAS\\Films\\Old"), some(&["NAS", "Films", "Old"]));
        for path in [
            "\\\\wsl.localhost\\Ubuntu",
            "\\\\?\\C:\\x",
            "\\\\.\\COM1",
            "\\\\",
            "C:\\x",
            "",
            NETWORK,
            HOME,
        ] {
            assert_eq!(names(path), None, "{path}");
        }
        for (path, roots, files) in [
            (NETWORK, true, false),
            ("\\\\NAS", true, false),
            ("\\\\wsl$", true, false),
            ("\\\\NAS\\Films", false, true),
            ("C:\\", false, true),
            (HOME, false, false),
            ("", false, false),
        ] {
            let path = Path::new(path);
            assert_eq!((holds_only_roots(path), holds_files(path)), (roots, files));
        }
    }

    #[test]
    fn up_from_the_network_goes_by_the_computer() {
        let up = |path: &str| up_from(Path::new(path));
        assert_eq!(up("\\\\NAS\\Films"), Some("\\\\NAS".into()));
        assert_eq!(up("\\\\NAS\\Films\\"), Some("\\\\NAS".into()));
        assert_eq!(up("\\\\NAS"), Some(NETWORK.into()));
        assert_eq!(up(NETWORK), None);
    }

    #[test]
    fn the_address_bar_starts_at_network() {
        let crumbs = |path: &str| {
            let crumbs = network_crumbs(Path::new(path))?.into_iter();
            let crumb = |(name, path): (String, PathBuf)| format!("{name}={}", path.display());
            Some(crumbs.map(crumb).collect::<Vec<_>>())
        };
        let root = format!("Network={NETWORK}");
        assert_eq!(crumbs(NETWORK), Some(vec![root.clone()]));
        let found = crumbs("\\\\NAS\\Films").unwrap();
        assert_eq!(found[..2], [root, "NAS=\\\\NAS".to_owned()]);
        // Joined with this system's separator.
        assert!(found[2].starts_with("Films=\\\\NAS") && found[2].ends_with("Films"));
        assert_eq!(crumbs("C:\\x"), None);
    }

    #[test]
    fn neighbours_are_read_from_their_lines() {
        let computer = Neighbour {
            path: "\\\\NAS".into(),
            category: "Computer".into(),
            workgroup: "WORKGROUP".into(),
            location: "Network".into(),
            icon: ("C:\\imageres.dll".into(), -104),
            ..Neighbour::default()
        };
        let line = computer.line("NAS");
        assert_eq!(Neighbour::from_line(&line).as_ref(), Some(&computer));
        assert!(computer.entry().is_real_folder());
        assert_eq!(computer.entry().file_name(), "NAS");
        assert_eq!(computer.details().cell(Column::Workgroup), "WORKGROUP");

        let device = Neighbour {
            path: "::{F0}\\Provider\\uuid:1".into(),
            category: "Media\tDevices".into(),
            id_list: hex(&[0, 10, 255]),
            page: "http://10.0.0.2/".into(),
            ..Neighbour::default()
        };
        let read = Neighbour::from_line(&device.line("TV 1\\2")).unwrap();
        assert_eq!(read.id_list, "000aff");
        assert_eq!(read.web_page(), Some("http://10.0.0.2/"));
        assert_eq!(from_hex(&read.id_list), Some(vec![0, 10, 255]));
        assert_eq!((from_hex("0"), from_hex("0g")), (None, None));
        assert_eq!(read.category, "Media Devices");
        let entry = read.entry();
        assert_eq!((entry.file_name(), entry.is_dir), ("TV 1/2", false));
        assert_eq!(device_path(&entry.name), Some("::{F0}\\Provider\\uuid:1"));
        assert_eq!(device_path("\\\\NAS"), None);
        assert_eq!(Neighbour::from_line("1111"), None);
        assert_eq!(Neighbour::from_line(""), None);
    }

    #[test]
    fn pinned_computers_are_told_from_other_things_without_a_path() {
        let network = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
        for name in ["\\\\NAS".to_owned(), format!("{network}\\\\\\NAS")] {
            assert_eq!(server_from_shell(&name), Some("\\\\NAS"), "{name}");
        }
        for name in [
            network.to_owned(),
            format!("{network}\\\\\\NAS\\Films"),
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\\\\?\\usb#phone".to_owned(),
            String::new(),
        ] {
            assert_eq!(server_from_shell(&name), None, "{name}");
        }
    }

    #[test]
    fn network_has_its_icon_down_to_the_shared_folders() {
        for path in [NETWORK, "\\\\NAS", "\\\\NAS\\Films", "\\\\NAS\\Films\\"] {
            assert!(has_network_icon(Path::new(path)), "{path}");
        }
        for path in [
            "\\\\NAS\\Films\\Old",
            "",
            HOME,
            "Y:\\",
            "\\\\wsl.localhost\\Ubuntu",
        ] {
            assert!(!has_network_icon(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_computer_that_is_missed_for_a_moment_stays_in_network() {
        let nas = Neighbour {
            path: "\\\\NAS".to_owned(),
            ..Neighbour::default()
        };
        let seen = [nas.path.clone()];
        let mut known = vec![nas];
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        // However often it is missed in that time. Once found, it has as long again.
        for (time, seen) in [
            (0, &[][..]),
            (1, &[]),
            (2, &[]),
            (179, &[]),
            (200, &seen),
            (210, &[]),
            (380, &[]),
        ] {
            forget_missing(&mut known, seen, false, at(time));
            assert_eq!(known.len(), 1, "after {time} seconds");
        }
        forget_missing(&mut known, &[], false, at(390));
        assert!(known.is_empty());

        known.push(Neighbour::default());
        forget_missing(&mut known, &[], true, start);
        assert!(known.is_empty(), "after Refresh");
    }

    #[test]
    fn only_web_pages_of_devices_are_opened() {
        let device = |page: &str| Neighbour {
            page: page.into(),
            ..Neighbour::default()
        };
        for page in ["http://192.168.1.1", "HTTPS://tv.local:8443/setup?a=1"] {
            assert_eq!(device(page).web_page(), Some(page));
        }
        for page in [
            "",
            "calc.exe",
            "http://",
            "file://server/share/run.exe",
            "ms-settings://about",
            "\\\\server\\share\\run.exe",
            "http://tv\\..\\run.exe",
            "http://tv/ --option",
        ] {
            assert_eq!(device(page).web_page(), None, "{page}");
        }
    }

    #[test]
    fn what_is_in_network_is_grouped_by_category() {
        let neighbour = |path: &str| Neighbour {
            path: path.into(),
            ..Neighbour::default()
        };
        let all = [neighbour("\\\\NAS"), neighbour("::{F0}\\1\\TV")];
        let details: Vec<Drive> = all.iter().map(Neighbour::details).collect();
        let mut entries: Vec<Entry> = all.iter().map(Neighbour::entry).collect();
        let grouping = Grouping {
            drives: &details,
            type_name: |entry: &Entry| match entry.is_dir {
                true => "Computer",
                false => "Audio Devices",
            },
            local_day: |_| None,
            today: 0,
            first_weekday: 0,
        };
        grouping.sort_groups(&mut entries, Column::Type, true);
        let runs = grouping.runs(&entries, Column::Type);
        let labels: Vec<&str> = runs.iter().map(|run| run.label.as_str()).collect();
        assert_eq!(labels, ["Audio Devices", "Computer"]);
    }

    #[test]
    fn the_bar_above_network_says_what_is_off() {
        let all = Sharing {
            connected: true,
            discovery: true,
            files: true,
            public: false,
        };
        assert_eq!(all.notice(), None);
        assert_eq!(all.line(), "1110");
        let says = |line: &str| {
            Sharing::from_line(line)
                .unwrap()
                .notice()
                .unwrap_or_default()
        };
        assert!(says("1000").starts_with("Network discovery and file sharing are"));
        assert!(says("1011").starts_with("Network discovery is"));
        assert!(says("1100").starts_with("File sharing is"));
        assert!(says("0110").starts_with("This computer is not connected"));
        for line in ["", "111", "11111", "1x11"] {
            assert_eq!(Sharing::from_line(line), None);
        }
        assert_eq!(Sharing::from_line(&all.line()), Some(all));
    }

    #[test]
    fn a_name_and_password_are_asked_for_computers_and_shares() {
        let wants = |path: &str, error| wants_sign_in(Path::new(path), error);
        assert!(wants("\\\\NAS", 5));
        assert!(wants("\\\\NAS\\Films", 1326));
        assert!(wants("\\\\NAS\\Films\\Old", 1326));
        // Not found, a folder of someone else, and a folder here.
        assert!(!wants("\\\\NAS\\Films", 53));
        assert!(!wants("\\\\NAS\\Films\\Private", 5));
        assert!(!wants("C:\\Private", 5));
    }

    #[test]
    fn nothing_can_be_dropped_beside_shared_folders() {
        let files = [PathBuf::from("C:\\a.txt")];
        let on = |folder: &str| drop_action(&files, Path::new(folder), DropKeys::default());
        assert_eq!(on(NETWORK), DropAction::None);
        assert_eq!(on("\\\\NAS"), DropAction::None);
        assert_eq!(on("\\\\NAS\\Films"), DropAction::Copy);
    }

    #[test]
    fn up_from_a_linux_distribution_is_linux() {
        let root = PathBuf::from("\\\\wsl.localhost");
        for path in ["\\\\wsl.localhost\\Ubuntu", "\\\\wsl.localhost\\Ubuntu\\"] {
            assert_eq!(up_from(Path::new(path)), Some(root.clone()));
        }
        assert_eq!(up_from(&root), None);
    }

    #[test]
    fn nothing_can_be_dropped_beside_the_linux_distributions() {
        let files = [PathBuf::from("C:\\a.txt")];
        let drop = |folder: &str| drop_action(&files, Path::new(folder), DropKeys::default());
        assert_eq!(drop("\\\\wsl.localhost"), DropAction::None);
        assert_eq!(drop("\\\\wsl.localhost\\Ubuntu"), DropAction::Copy);
    }

    #[test]
    fn typed_paths_work_in_linux() {
        let typed = |text: &str, current: &str| {
            parse_typed_path(text, Path::new(current)).map(|p| p.to_string_lossy().into_owned())
        };
        let home = "\\\\wsl.localhost\\Ubuntu\\home";
        let is = |path: &str| Some(path.to_owned());
        assert_eq!(typed("\\\\wsl.localhost\\", ""), is("\\\\wsl.localhost"));
        assert_eq!(typed("//wsl$", "C:\\"), is("\\\\wsl$"));
        assert_eq!(
            typed("/etc/apt", home),
            is("\\\\wsl.localhost\\Ubuntu\\etc\\apt")
        );
        assert_eq!(typed("me", home), is("\\\\wsl.localhost\\Ubuntu\\home\\me"));
        assert_eq!(
            typed("Ubuntu", "\\\\wsl.localhost"),
            is("\\\\wsl.localhost\\Ubuntu\\")
        );
        assert_eq!(
            typed("\\b", "\\\\server\\share\\a"),
            is("\\\\server\\share\\b")
        );
    }

    #[test]
    fn pinning_is_offered_until_every_folder_is_pinned() {
        let folder = |p: &str| (PathBuf::from(p), true);
        let file = |p: &str| (PathBuf::from(p), false);
        let pinned = [PathBuf::from("C:\\Work")];
        let choice = |items: &[(PathBuf, bool)]| pin_choice(items.to_vec(), &pinned, true);

        // Paths match whatever their case.
        assert_eq!(
            choice(&[folder("c:\\work")]),
            Some(PinChoice::Unpin(vec!["c:\\work".into()]))
        );
        // Those already pinned are left alone while there are others to pin.
        assert_eq!(
            choice(&[folder("C:\\Work"), folder("C:\\New")]),
            Some(PinChoice::Pin(vec!["C:\\New".into()]))
        );
        // Files can't be pinned.
        assert_eq!(choice(&[file("C:\\b")]), None);
        assert_eq!(choice(&[folder("C:\\New"), file("C:\\b")]), None);
        assert_eq!(choice(&[]), None);
        // Files can be favourites, and folders can't.
        let favourites = [PathBuf::from("C:\\a.txt")];
        let choice = |items: &[(PathBuf, bool)]| pin_choice(items.to_vec(), &favourites, false);
        assert_eq!(
            choice(&[file("c:\\A.txt")]),
            Some(PinChoice::Unpin(vec!["c:\\A.txt".into()]))
        );
        assert_eq!(
            choice(&[file("C:\\a.txt"), file("C:\\b.txt")]),
            Some(PinChoice::Pin(vec!["C:\\b.txt".into()]))
        );
        assert_eq!(choice(&[file("C:\\b.txt"), folder("C:\\New")]), None);
    }

    #[test]
    fn a_pair_is_only_read_if_there_is_one() {
        assert_eq!(unsafe { read_pair([1, 2].as_ptr()) }, Some([1, 2]));
        assert_eq!(unsafe { read_pair(std::ptr::null::<i32>()) }, None);
    }

    #[test]
    fn the_quick_access_files_are_known_by_name() {
        let folder = "C:\\Users\\me\\AppData\\Roaming\\Microsoft\\Windows\\Recent";
        let ours = "F01B4D95CF55D32A.automaticDestinations-ms";
        let folders = Some(QuickChange::Folders);
        assert_eq!(quick_access_file(&format!("{folder}\\{ours}")), folders);
        assert_eq!(quick_access_file(&format!("{folder}\\{ours}\0\0")), folders);
        let recent = format!("{folder}\\5f7b5f1e01b83767.automaticDestinations-ms");
        assert_eq!(quick_access_file(&recent), Some(QuickChange::Files));
        let other = format!("{folder}\\9b9cdc69c1c24e2b.automaticDestinations-ms");
        assert_eq!(quick_access_file(&other), None);
        assert_eq!(quick_access_file(""), None);
    }

    #[test]
    fn tiles_fill_their_rows() {
        assert_eq!(tile_rows(6, 280, 600), 3);
        assert_eq!(tile_rows(7, 280, 600), 4);
        assert_eq!(tile_rows(6, 280, 100), 6);
        assert_eq!(tile_rows(0, 280, 600), 0);
    }

    #[test]
    fn items_are_found_again_after_a_change() {
        let read = |names: &[&str]| -> Vec<Entry> {
            names
                .iter()
                .map(|name| Entry {
                    name: name.to_string(),
                    ..Default::default()
                })
                .collect()
        };
        let old = read(&["b.txt", "c.txt", "d.txt"]);
        // "a.txt" was added and "c.txt" deleted.
        let new = read(&["a.txt", "b.txt", "d.txt"]);
        assert_eq!(new_positions(&old, &new), [Some(1), None, Some(2)]);
        assert_eq!(new_positions(&old, &old), [Some(0), Some(1), Some(2)]);
        let places = [Some(0), None, None, Some(1), None];
        assert_eq!(nearest_left(&places, 0), Some(0));
        assert_eq!(nearest_left(&places, 1), Some(1));
        assert_eq!(nearest_left(&places, 4), Some(1));
        assert_eq!(nearest_left(&[None], 0), None);
        assert_eq!(nearest_left(&places, 9), None);
    }

    #[test]
    fn paste_names_avoid_existing_items() {
        let dir = Path::new("D");
        let taken = |used: &'static [&'static str]| {
            move |p: &Path| used.iter().any(|u| p == Path::new("D").join(u))
        };
        assert_eq!(
            unique_destination(dir, "a.txt", false, taken(&[])),
            dir.join("a.txt")
        );
        assert_eq!(
            unique_destination(dir, "a.txt", false, taken(&["a.txt"])),
            dir.join("a - Copy.txt")
        );
        assert_eq!(
            unique_destination(dir, "a.txt", false, taken(&["a.txt", "a - Copy.txt"])),
            dir.join("a - Copy (2).txt")
        );
        assert_eq!(
            unique_destination(dir, "v1.2", true, taken(&["v1.2"])),
            dir.join("v1.2 - Copy")
        );
        assert_eq!(
            unique_destination(dir, ".gitignore", false, taken(&[".gitignore"])),
            dir.join(".gitignore - Copy")
        );
    }

    #[test]
    fn only_copies_beside_the_original_or_each_other_get_new_names() {
        let root = std::env::temp_dir().join(format!("rsfe-destination-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "").unwrap();
        let mut others = HashSet::new();
        // Windows asks about this one.
        let to = destination(&root, "a.txt", false, false, &mut others);
        assert_eq!(to, root.join("a.txt"));
        let mut first = Transfer::new("x/a.txt".into(), to, false);
        assert!(first.taken);
        assert_eq!(
            destination(&root, "A.txt", false, false, &mut others),
            root.join("A - Copy.txt")
        );
        // And that name isn't free any more either.
        assert_eq!(
            destination(&root, "a.TXT", false, false, &mut others),
            root.join("a - Copy (2).TXT")
        );
        assert_eq!(
            destination(&root, "a.txt", false, true, &mut HashSet::new()),
            root.join("a - Copy.txt")
        );
        let free = destination(&root, "b.txt", false, false, &mut others);
        assert_eq!(free, root.join("b.txt"));
        let mut new = Transfer::new("x/b.txt".into(), free, false);
        assert!(!new.taken);
        // What is there afterwards is only ours if nothing was before.
        new.look_for();
        assert_eq!(new.landed, None);
        fs::write(root.join("b.txt"), "").unwrap();
        new.look_for();
        assert_eq!(new.landed.as_deref(), Some("b.txt"));
        first.look_for();
        assert_eq!(first.landed, None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_names_of_very_many_items_are_soon_decided() {
        let start = Instant::now();
        let mut claimed = HashSet::new();
        for number in 0..20_000 {
            let name = format!("IMG_{number:05}.jpg");
            let to = destination(Path::new("nowhere"), &name, false, false, &mut claimed);
            assert_eq!(to, Path::new("nowhere").join(name));
        }
        // It takes a fraction of a second, but took minutes when each was compared with the others.
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn undo_leaves_alone_what_was_there_before() {
        // Joined, as the app does it: a "/" isn't the "\" that Windows puts before another name.
        let there = |name: &str| Path::new("D").join(name);
        let after = |taken, is_dir, landed: Option<&str>, cut| {
            let item = Transfer {
                from: "X/a".into(),
                is_dir,
                to: there("a"),
                taken,
                landed: landed.map(str::to_owned),
            };
            item.can_undo(cut)
        };
        let at = |name: &str| Some(there(name));
        for cut in [false, true] {
            // Nothing was there.
            assert_eq!(after(false, false, Some("a"), cut), at("a"));
            assert_eq!(after(false, true, Some("a"), cut), at("a"));
            // Skipped or cancelled.
            assert_eq!(after(true, false, None, cut), None);
            assert_eq!(after(false, false, None, cut), None);
            // Both files kept.
            assert_eq!(after(true, false, Some("a (2)"), cut), at("a (2)"));
            // Added to a folder that was there.
            assert_eq!(after(true, true, Some("A"), cut), None);
        }
        // Replaced.
        assert_eq!(after(true, false, Some("A"), false), None);
        assert_eq!(after(true, false, Some("a"), true), at("a"));
    }

    #[test]
    fn checks_new_names() {
        assert_eq!(validate_name("  report.txt  ").unwrap(), "report.txt");
        assert_eq!(validate_name("notes...").unwrap(), "notes");
        assert!(validate_name("   ").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("what?").is_err());
        assert!(validate_name("con").is_err());
        assert!(validate_name("Com1.txt").is_err());
        assert!(validate_name("com0").is_ok());
        assert!(validate_name("console").is_ok());
        assert_eq!(name_stem_len("photo.jpeg", false), 5);
        assert_eq!(name_stem_len("photo.jpeg", true), 10);
        assert_eq!(name_stem_len(".gitignore", false), 10);
        assert!(extension_changed("a.txt", "a.md"));
        assert!(!extension_changed("a.TXT", "b.txt"));
        assert!(extension_changed("a", "a.txt"));
    }

    #[test]
    fn status_bar_texts() {
        assert_eq!(format_bytes(0), "0 bytes");
        assert_eq!(format_bytes(1023), "1023 bytes");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(4607), "4.49 KB");
        assert_eq!(format_bytes(12_900_000), "12.3 MB");
        assert_eq!(format_bytes(1_000 * 1024), "0.97 MB");
        assert_eq!(format_bytes(500 * 1024 * 1024 * 1024), "500 GB");
        assert_eq!(format_bytes(10 * 1024 * 1024 + 50 * 1024), "10.0 MB");
        assert_eq!(format_bytes(u64::MAX), "16383 PB");
        assert_eq!(
            status_texts(1, 0, None),
            ("1 item".to_owned(), String::new())
        );
        assert_eq!(
            status_texts(24, 3, Some(1_258_291)),
            (
                "24 items".to_owned(),
                "3 items selected  1.19 MB".to_owned()
            )
        );
        assert_eq!(status_texts(5, 1, None).1, "1 item selected");
    }

    #[test]
    fn sizes_round_up_to_kb() {
        assert_eq!(format_size(0), "0 KB");
        assert_eq!(format_size(1), "1 KB");
        assert_eq!(format_size(1024), "1 KB");
        assert_eq!(format_size(1025), "2 KB");
        assert_eq!(format_size(1024 * 1_234_567), "1,234,567 KB");
    }

    fn entry(name: &str, is_dir: bool, size: u64, modified: u64) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
            size,
            modified,
            ..Default::default()
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn sorts_by_each_column_with_folders_first() {
        let mut items = vec![
            entry("b.txt", false, 300, 2),
            entry("Zed", true, 0, 1),
            entry("a.png", false, 100, 3),
            entry("apps", true, 0, 5),
            entry("C.txt", false, 200, 1),
        ];
        let type_of = |e: &Entry| {
            if e.is_dir {
                "File folder"
            } else if e.name.ends_with("txt") {
                "Text"
            } else {
                "PNG"
            }
        };

        sort_entries(&mut items, Column::Name, true, &type_of, &[]);
        assert_eq!(names(&items), ["apps", "Zed", "a.png", "b.txt", "C.txt"]);
        sort_entries(&mut items, Column::Name, false, &type_of, &[]);
        assert_eq!(names(&items), ["Zed", "apps", "C.txt", "b.txt", "a.png"]);
        sort_entries(&mut items, Column::Size, true, &type_of, &[]);
        assert_eq!(names(&items), ["apps", "Zed", "a.png", "C.txt", "b.txt"]);
        sort_entries(&mut items, Column::Modified, false, &type_of, &[]);
        assert_eq!(names(&items), ["apps", "Zed", "a.png", "b.txt", "C.txt"]);
        sort_entries(&mut items, Column::Type, true, &type_of, &[]);
        assert_eq!(names(&items), ["apps", "Zed", "a.png", "b.txt", "C.txt"]);
        sort_entries(&mut items, Column::Type, false, &type_of, &[]);
        assert_eq!(names(&items), ["apps", "Zed", "b.txt", "C.txt", "a.png"]);
    }

    #[test]
    fn sorts_by_the_optional_columns() {
        let mut items = vec![
            entry("b.TXT", false, 0, 0),
            entry("a.zip", false, 0, 0),
            entry("c.png", false, 0, 0),
        ];
        for (item, (created, accessed, attributes)) in
            items
                .iter_mut()
                .zip([(3, 1, 0x20), (1, 2, 0x21), (2, 3, 0x22)])
        {
            item.created = created;
            item.accessed = accessed;
            item.attributes = attributes;
        }
        let mut sorted = |by| {
            sort_entries(&mut items, by, true, &|_| "", &[]);
            names(&items).join(" ")
        };
        assert_eq!(sorted(Column::Created), "a.zip c.png b.TXT");
        assert_eq!(sorted(Column::Accessed), "b.TXT a.zip c.png");
        assert_eq!(sorted(Column::Extension), "c.png b.TXT a.zip");
        // "A", "HA", "RA".
        assert_eq!(sorted(Column::Attributes), "b.TXT c.png a.zip");
    }

    #[test]
    fn columns_are_chosen_and_saved() {
        use Column::*;
        let shown = |c: Columns| c.left_to_right().collect::<Vec<_>>();
        let default = Columns::default();
        assert_eq!(shown(default), [Name, Modified, Type, Size]);

        // A column that is turned on goes on the right.
        let some = default
            .toggled(Modified)
            .toggled(Attributes)
            .toggled(Created);
        assert_eq!(shown(some), [Name, Type, Size, Attributes, Created]);
        assert_eq!(Columns::from_bits(some.bits()), some);

        // Name can't be turned off, and nonsense is dropped.
        assert_eq!(default.toggled(Name), default);
        assert_eq!(shown(Columns::from_bits(0)), [Name]);
        assert_eq!(shown(Columns::from_bits(0x3F33)), [Name, Type]);
        assert_eq!(shown(Columns::from_bits(u64::MAX)), [Name]);
        // Every column fits.
        assert_eq!(shown(Columns::from_bits(0xA9_8765_4321)), Column::ALL[..10]);
    }

    #[test]
    fn folders_in_the_cloud_have_a_status_column() {
        use Column::*;
        let shown = |c: Columns| c.left_to_right().collect::<Vec<_>>();
        let columns = Columns::default();
        let cloud = columns.for_page(false, true);
        assert_eq!(shown(cloud), [Name, Status, Modified, Type, Size]);
        assert_eq!(cloud.for_page(false, false), columns);
        // Dragged to the front of all, it stays there.
        let dragged = Columns::new([Status, Name]);
        assert_eq!(dragged.for_page(false, true), dragged);
        // A search has the folders instead.
        assert_eq!(shown(dragged.for_page(true, true)), [Name, Folder]);
        // It isn't a choice in the menus.
        assert!(!Column::choices(false).contains(&Status));
        assert!(!Column::choices(true).contains(&Status));
        assert_eq!(Column::choices(true).last(), Some(&Folder));
        assert_eq!(Column::choices(false).last(), Some(&Attributes));
    }

    #[test]
    fn phones_are_not_clouds() {
        assert!(is_phone_folder(r"C:\Users\Ann\CrossDevice\Pixel 11 Pro"));
        assert!(is_phone_folder(r"C:\Users\Ann\crossdevice\Phone\"));
        assert!(!is_phone_folder(r"C:\Users\Ann\OneDrive"));
        assert!(!is_phone_folder(r"C:\Users\Ann\CrossDevice"));
        assert!(!is_phone_folder(""));
    }

    #[test]
    fn cloud_items_are_told_by_their_attributes() {
        const FOLDER: u32 = 0x10;
        const ONLINE: u32 = 0x501620;
        const HERE: u32 = 0x420;
        const KEPT: u32 = HERE | PINNED;
        let status = CloudStatus::from_attributes;
        assert_eq!(status(ONLINE), Some(CloudStatus::OnlineOnly));
        // Not yet freed up, or not asked to be.
        assert_eq!(status(HERE | UNPINNED), Some(CloudStatus::OnlineOnly));
        assert_eq!(status(0x401620), Some(CloudStatus::OnlineOnly));
        assert_eq!(status(KEPT), Some(CloudStatus::AlwaysAvailable));
        // To be kept, but not downloaded yet.
        assert_eq!(
            status(ONLINE & !UNPINNED | PINNED),
            Some(CloudStatus::OnlineOnly)
        );
        assert_eq!(status(HERE), None);
        assert_eq!(status(FOLDER), None);

        assert_eq!(cloud_choices(&[KEPT, KEPT]), (true, true));
        assert_eq!(cloud_choices(&[KEPT, ONLINE]), (false, true));
        assert_eq!(cloud_choices(&[ONLINE]), (false, false));
        assert_eq!(cloud_choices(&[ONLINE & !UNPINNED]), (false, false));
        assert_eq!(cloud_choices(&[ONLINE & !UNPINNED | PINNED]), (true, true));
        assert_eq!(cloud_choices(&[FOLDER]), (false, true));
        // Until the shell has been asked.
        let likely = CloudStatus::likely;
        assert_eq!(likely(false, 0x20), Some(CloudStatus::Available));
        assert_eq!(likely(true, 0x10), None);
        assert_eq!(likely(true, PINNED), Some(CloudStatus::AlwaysAvailable));
        assert_eq!(likely(false, UNPINNED), Some(CloudStatus::OnlineOnly));
    }

    #[test]
    fn address_starts_at_the_cloud() {
        let crumbs = |cloud, folder, names: &[&str]| {
            let names = names.iter().map(|name| name.to_string()).collect();
            cloud_crumbs(cloud, Path::new(folder), names)
        };
        let part = |label: &str, path: &str| (label.to_owned(), PathBuf::from(path));
        assert_eq!(
            crumbs("Ann - Personal", "/Ann/OneDrive", &["Papers", "Old"]),
            [
                part("OneDrive", "/Ann/OneDrive"),
                part("Ann - Personal", "/Ann/OneDrive"),
                part("Papers", "/Ann/OneDrive/Papers"),
                part("Old", "/Ann/OneDrive/Papers/Old"),
            ]
        );
        // Not "OneDrive" twice.
        let work = "/Ann/OneDrive - Contoso";
        assert_eq!(
            crumbs("OneDrive - Contoso", work, &[]),
            [part("OneDrive - Contoso", work)]
        );
        // Another cloud.
        assert_eq!(
            crumbs("Dropbox", "/Ann/Dropbox", &[]),
            [part("Dropbox", "/Ann/Dropbox")]
        );
    }

    #[test]
    fn finds_the_folder_that_changed() {
        let path = || PathBuf::from("/Photos/Trips");
        assert_eq!(changed_folder(path(), false), Some("/Photos".into()));
        assert_eq!(changed_folder(path(), true), Some(path()));
        assert_eq!(changed_folder("/".into(), false), None);
    }

    #[test]
    fn paths_are_found_in_the_cloud() {
        let names = |path| names_under(Path::new(path), Path::new("/Users/Zoë/OneDrive"));
        assert_eq!(names("/Users/Zoë/OneDrive"), Some(vec![]));
        assert_eq!(
            names("/users/ZOË/onedrive/Notes/2024/"),
            Some(vec!["Notes".into(), "2024".into()])
        );
        assert_eq!(names("/Users/Zoë/OneDrive - Contoso"), None);
        assert_eq!(names("/Users/Zoë"), None);
        assert_eq!(names(""), None);
    }

    #[test]
    fn columns_are_reordered() {
        use Column::*;
        let shown = |c: Columns| c.left_to_right().collect::<Vec<_>>();
        let default = Columns::default();
        assert_eq!(default.order(), [0, 1, 2, 3]);

        // Size dragged to the front. The control's indexes stay as they were.
        let moved = default.reordered(&[3, 0, 1, 2]);
        assert_eq!(shown(moved), [Size, Name, Modified, Type]);
        assert_eq!(moved.at(0), Some(Name));
        assert_eq!(moved.at(3), Some(Size));
        assert_eq!(moved.at(4), None);
        assert_eq!(moved.at(-1), None);
        assert_eq!(moved.order(), [3, 0, 1, 2]);
        assert_eq!(Columns::from_bits(moved.bits()), moved);

        // Hiding a column keeps the order of the others.
        let fewer = moved.toggled(Modified);
        assert_eq!(shown(fewer), [Size, Name, Type]);
        assert_eq!(fewer.order(), [2, 0, 1]);

        // An order that isn't of these columns changes nothing.
        assert_eq!(default.reordered(&[0, 1]), default);
        assert_eq!(default.reordered(&[0, 1, 1, 2, 3]), default);
        assert_eq!(default.reordered(&[0, 1, 1, 2]), default);
    }

    #[test]
    fn column_widths_are_kept_at_any_scale() {
        use Column::*;
        let mut widths = Widths::default();
        assert_eq!(widths.pixels(Name, 1.0), 320);
        assert_eq!(widths.pixels(Size, 1.5), 150);

        widths.set_pixels(Name, 451, 1.5);
        widths.set_pixels(Size, 0, 1.5);
        assert_eq!(widths.pixels(Name, 1.0), 301);
        assert_eq!(widths.pixels(Size, 1.0), 100);
        assert_eq!(Widths::from_bytes(widths.to_bytes()), widths);

        // Reading back what was shown changes nothing.
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for pixels in 1..2000 {
                widths.set_pixels(Name, pixels, scale);
                let mut again = widths;
                again.set_pixels(Name, widths.pixels(Name, scale), scale);
                assert_eq!(again, widths);
            }
        }
    }

    #[test]
    fn attributes_show_as_letters() {
        assert_eq!(attribute_letters(0), "");
        assert_eq!(attribute_letters(0x20), "A");
        assert_eq!(attribute_letters(0x10 | 0x4 | 0x2), "HSD");
        assert_eq!(attribute_letters(0x20 | 0x1 | 0x400), "RAL");
    }

    #[test]
    fn folders_sort_first_and_files_can_be_left_out() {
        let dir = std::env::temp_dir().join(format!("rsfe-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("b_folder")).unwrap();
        fs::write(dir.join("A_file.TXT"), "hi").unwrap();
        fs::write(dir.join("c_file"), "").unwrap();

        let all = read_folder(&dir, false, HiddenItems::None).unwrap();
        let names: Vec<_> = all.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["b_folder", "A_file.TXT", "c_file"]);
        assert!(all[0].is_dir);
        assert_eq!(all[1].size, 2);
        assert_eq!(all[1].extension(), "txt");
        assert_eq!(all[2].extension(), "");
        assert!(all[1].modified > 116_444_736_000_000_000);

        let folders = read_folder(&dir, true, HiddenItems::None).unwrap();
        assert_eq!(folders.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hidden_items_follow_the_option() {
        const NORMAL: u32 = 0x20;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        use HiddenItems::*;
        // Listed with none, the ordinary and all of the hidden items.
        for (attributes, hidden, listed) in [
            (NORMAL, false, [true, true, true]),
            (HIDDEN, true, [false, true, true]),
            // System files are ordinary unless they are hidden too.
            (SYSTEM, false, [true, true, true]),
            (HIDDEN | SYSTEM, true, [false, false, true]),
        ] {
            let found = [None, Ordinary, All].map(|items| visibility(attributes, items));
            assert_eq!(found, listed.map(|listed| (hidden, listed)));
        }
        // Protected files stay hidden while hidden ones are.
        assert_eq!(HiddenItems::from_settings(false, false), None);
        assert_eq!(HiddenItems::from_settings(true, true), Ordinary);
        assert_eq!(HiddenItems::from_settings(true, false), All);
    }

    #[test]
    fn hidden_extensions_are_kept_in_a_rename() {
        let shown = |name| without_extension(&entry(name, false, 0, 0)).to_owned();
        assert_eq!(shown("one.txt"), "one");
        assert_eq!(shown("archive.tar.GZ"), "archive.tar");
        assert_eq!(shown("README"), "README");
        assert_eq!(shown(".gitignore"), ".gitignore");
        // A search result has its whole path.
        assert_eq!(shown("C:\\a.b\\one.txt"), "one");
        assert_eq!(without_extension(&entry("v1.2", true, 0, 0)), "v1.2");

        let named = |typed, old| with_hidden_extension(typed, &entry(old, false, 0, 0));
        assert_eq!(named("two", "one.TXT"), "two.TXT");
        assert_eq!(named(" two ", "one.txt"), "two.txt");
        assert_eq!(named("two.md", "one.txt"), "two.md.txt");
        assert_eq!(named("two", "README"), "two");
        // Not a file called ".txt".
        assert!(validate_name(&named(" ", "one.txt")).is_err());
    }

    #[test]
    fn switching_settings_keeps_what_was_picked() {
        // Nothing picked: the other values as they are.
        assert_eq!(switch_ticks(0b0011, 0b0011, 0b0101), 0b0101);
        // The first turned off and the last turned on, whatever the other values are.
        assert_eq!(switch_ticks(0b1010, 0b0011, 0b0101), 0b1100);
        assert_eq!(switch_ticks(0b1010, 0b0011, 0b1100), 0b1100);
    }

    #[test]
    fn drop_rules_follow_explorer() {
        use DropAction::*;
        let drop_action = |sources: &[PathBuf], folder: &Path, ctrl, shift| {
            let alt = false;
            drop_action(sources, folder, DropKeys { ctrl, shift, alt })
        };
        let p = |s: &str| PathBuf::from(s);
        let files = [p("C:\\Users\\me\\a.txt"), p("C:\\Users\\me\\b.txt")];
        // Same drive moves, another drive copies; Ctrl and Shift override.
        assert_eq!(drop_action(&files, &p("C:\\Temp"), false, false), Move);
        assert_eq!(drop_action(&files, &p("D:\\Backup"), false, false), Copy);
        assert_eq!(drop_action(&files, &p("C:\\Temp"), true, false), Copy);
        assert_eq!(drop_action(&files, &p("D:\\Backup"), false, true), Move);
        assert_eq!(drop_action(&files, &p("C:\\Temp"), true, true), Link);
        // Drive letters and case don't matter.
        assert_eq!(drop_action(&files, &p("c:\\temp"), false, false), Move);
        // Moving into the folder the items are already in does nothing; copying makes copies.
        assert_eq!(drop_action(&files, &p("c:\\users\\ME"), false, false), None);
        assert_eq!(drop_action(&files, &p("C:\\Users\\me"), true, false), Copy);
        // A folder can't go into itself or its own subfolders, but can go next to itself.
        let folder = [p("C:\\Work")];
        assert_eq!(drop_action(&folder, &p("C:\\Work"), true, false), None);
        assert_eq!(
            drop_action(&folder, &p("C:\\Work\\Old"), false, false),
            None
        );
        assert_eq!(drop_action(&folder, &p("C:\\Workshop"), false, false), Move);
        // Items at a drive's root.
        assert_eq!(
            drop_action(&[p("C:\\x.txt")], &p("C:\\"), false, false),
            None
        );
        assert_eq!(
            drop_action(&[p("C:\\Work\\x.txt")], &p("C:\\"), false, false),
            Move
        );
        // Network shares are volumes of their own.
        let share = [p("\\\\server\\share\\doc.txt")];
        assert_eq!(
            drop_action(&share, &p("\\\\server\\share\\in"), false, false),
            Move
        );
        assert_eq!(
            drop_action(&share, &p("\\\\server\\other"), false, false),
            Copy
        );
        assert_eq!(drop_action(&share, &p("C:\\Temp"), false, false), Copy);
        // What a computer shares gets a shortcut, unless a copy is asked for.
        let shared = [p("\\\\server\\share")];
        assert_eq!(drop_action(&shared, &p("C:\\Temp"), false, false), Link);
        assert_eq!(drop_action(&shared, &p("C:\\Temp"), true, false), Copy);
        // Nothing to drop, or nowhere to drop it.
        assert_eq!(drop_action(&[], &p("C:\\Temp"), false, false), None);
        assert_eq!(drop_action(&files, &p(""), false, false), None);
    }

    #[test]
    fn computers_and_devices_can_only_have_shortcuts() {
        let p = |s: &str| PathBuf::from(s);
        let device = PathBuf::from(format!("{ID_LIST}14001f50"));
        for source in [p("\\\\NAS"), device] {
            let on = |folder, ctrl, shift| {
                let alt = false;
                let keys = DropKeys { ctrl, shift, alt };
                drop_action(std::slice::from_ref(&source), &p(folder), keys)
            };
            assert_eq!(on("C:\\Temp", false, false), DropAction::Link);
            assert_eq!(on("C:\\Temp", true, true), DropAction::Link);
            assert_eq!(on("C:\\Temp", true, false), DropAction::None);
            assert_eq!(on("C:\\Temp", false, true), DropAction::None);
            assert_eq!(on("\\\\NAS\\Films", false, false), DropAction::Link);
            assert_eq!(on(NETWORK, false, false), DropAction::None);
            assert_eq!(on("\\\\other", false, false), DropAction::None);
            assert_eq!(on("", false, false), DropAction::None);
        }
    }

    #[test]
    fn drops_between_rows_are_told_from_those_on_one() {
        let between = [0, 7, 8, 16, 23, 24, 31].map(|place| is_between_rows(place, 32));
        assert_eq!(between, [true, true, false, false, false, true, true]);
    }

    #[test]
    fn drops_that_make_shortcuts() {
        let p = |s: &str| PathBuf::from(s);
        let alt = DropKeys {
            alt: true,
            ..DropKeys::default()
        };
        let file = [p("C:\\Users\\me\\a.txt")];
        let drop = |sources: &[PathBuf], folder| drop_action(sources, &p(folder), alt);
        assert_eq!(drop(&file, "D:\\Backup"), DropAction::Link);
        // Also next to the item, and for a folder in one of its own.
        assert_eq!(drop(&file, "C:\\Users\\me"), DropAction::Link);
        let folder = [p("C:\\Work")];
        assert_eq!(drop(&folder, "C:\\Work\\Old"), DropAction::Link);
        assert_eq!(drop(&folder, "c:\\work"), DropAction::None);
        // This PC holds no files.
        assert_eq!(drop(&file, ""), DropAction::None);

        let choices = |sources: &[PathBuf], folder| {
            let found = drop_choices(sources, &p(folder));
            (found.copy, found.cut, found.link)
        };
        assert_eq!(choices(&file, "C:\\Temp"), (true, true, true));
        // Where it is already, it can't be moved to.
        assert_eq!(choices(&file, "C:\\Users\\me"), (true, false, true));
        assert_eq!(choices(&folder, "C:\\Work\\Old"), (false, false, true));
        assert_eq!(choices(&folder, "C:\\Work"), (false, false, false));
        assert_eq!(choices(&file, ""), (false, false, false));
    }

    #[test]
    fn typed_paths_become_full_paths() {
        let here = Path::new("C:\\Users\\me");
        let parse =
            |text: &str| parse_typed_path(text, here).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(
            parse("C:\\Windows\\System32").as_deref(),
            Some("C:\\Windows\\System32")
        );
        // Quotes, spaces, forward slashes and trailing separators.
        assert_eq!(
            parse("  \"c:/Program Files/\"  ").as_deref(),
            Some("C:\\Program Files")
        );
        // A drive on its own means its root.
        assert_eq!(parse("d:").as_deref(), Some("D:\\"));
        assert_eq!(parse("D:\\").as_deref(), Some("D:\\"));
        // Relative to the folder being shown, with . and .. followed.
        assert_eq!(
            parse("Documents").as_deref(),
            Some("C:\\Users\\me\\Documents")
        );
        assert_eq!(parse("..").as_deref(), Some("C:\\Users"));
        assert_eq!(parse("..\\..\\..\\..").as_deref(), Some("C:\\"));
        assert_eq!(parse(".\\a\\.\\b").as_deref(), Some("C:\\Users\\me\\a\\b"));
        assert_eq!(parse("\\Windows").as_deref(), Some("C:\\Windows"));
        // Network shares.
        assert_eq!(
            parse("\\\\server\\share\\docs").as_deref(),
            Some("\\\\server\\share\\docs")
        );
        assert_eq!(
            parse("\\\\server\\share").as_deref(),
            Some("\\\\server\\share\\")
        );
        for text in ["\\\\server", "\\\\server\\", "//server"] {
            assert_eq!(parse(text).as_deref(), Some("\\\\server"));
        }
        assert_eq!(parse("\\\\"), None);
        assert_eq!(parse("\\\\?"), None);
        // Nothing typed, or nowhere for a relative path to start.
        assert_eq!(parse("   "), None);
        assert_eq!(parse_typed_path("Documents", Path::new("")), None);
    }

    #[test]
    fn paths_are_quoted_for_the_command_line() {
        assert_eq!(command_line_arg("C:\\My Files"), "\"C:\\My Files\"");
        // "C:\" would end in \" and swallow the quote, so the backslash is doubled.
        assert_eq!(command_line_arg("C:\\"), "\"C:\\\\\"");
        // Quotes can be typed in a search.
        assert_eq!(command_line_arg(r#""a b" c"#), r#""\"a b\" c""#);
        assert_eq!(command_line_arg(r#"a\"b\c"#), r#""a\\\"b\c""#);
        assert_eq!(command_line_arg(""), "\"\"");
    }

    #[test]
    fn copy_as_path_quotes_each_path_on_its_own_line() {
        assert_eq!(copy_as_path_text(&[]), "");
        assert_eq!(
            copy_as_path_text(&[PathBuf::from("C:\\My Files\\a.txt")]),
            "\"C:\\My Files\\a.txt\""
        );
        assert_eq!(
            copy_as_path_text(&[PathBuf::from("C:\\a"), PathBuf::from("C:\\b")]),
            "\"C:\\a\"\r\n\"C:\\b\""
        );
    }

    /// Groups on Wednesday 16 July 2025, with "local time" the same as UTC.
    fn grouping() -> Grouping<'static, impl Fn(&Entry) -> &'static str, impl Fn(u64) -> Option<i64>>
    {
        Grouping {
            drives: &[],
            type_name: |e: &Entry| if e.is_dir { "File folder" } else { "Text" },
            local_day: |ticks| Some((ticks / 864_000_000_000) as i64),
            today: day(20_285),
            first_weekday: 0,
        }
    }

    /// A day counted from 1 January 1970, as one counted from 1 January 1601.
    fn day(unix_day: i64) -> i64 {
        unix_day + 134_774
    }

    #[test]
    fn months_are_worked_out_from_days() {
        let month = |unix_day| {
            let number = month_number(day(unix_day));
            (number / 12, number % 12 + 1)
        };
        assert_eq!(month(0), (1970, 1));
        assert_eq!(month(-1), (1969, 12));
        assert_eq!(month(11_015), (2000, 2)); // 28 February
        assert_eq!(month(11_016), (2000, 2)); // 29 February
        assert_eq!(month(11_017), (2000, 3));
        assert_eq!(month(20_285), (2025, 7));
        assert_eq!(month_number(0), 1601 * 12);
    }

    #[test]
    fn dates_are_grouped_as_in_explorer() {
        let mut groups = grouping();
        let label = |groups: &Grouping<_, _>, days_ago: i64| {
            let time = (groups.today - days_ago) as u64 * 864_000_000_000 + 1;
            let item = entry("a", false, 0, time);
            groups.group(&item, Column::Modified).label
        };
        for (days_ago, expected) in [
            (-1, "In the future"),
            (0, "Today"),
            (1, "Yesterday"),
            (2, "Earlier this week"), // Monday the 14th
            (3, "Last week"),
            (9, "Last week"), // Monday the 7th
            (10, "Earlier this month"),
            (15, "Earlier this month"), // the 1st
            (16, "Last month"),
            (45, "Last month"), // 1 June
            (46, "Earlier this year"),
            (196, "Earlier this year"), // 1 January
            (197, "A long time ago"),
        ] {
            assert_eq!(label(&groups, days_ago), expected, "{days_ago} days ago");
        }
        // With weeks from Sunday, the 13th is in this one.
        groups.first_weekday = 6;
        assert_eq!(label(&groups, 3), "Earlier this week");
        let unknown = entry("a", false, 0, 0);
        assert_eq!(
            groups.group(&unknown, Column::Modified).label,
            "Unspecified"
        );
    }

    #[test]
    fn filter_choices_are_what_the_folder_holds_in_order() {
        let items = [
            entry("zoo.txt", false, 5 << 20, 0),
            entry("b.TXT", false, 1, 0),
            entry("1.md", false, 0, 0),
            entry("\u{e9}t\u{e9}", false, 16 * 1024, 0),
            entry("Apps", true, 0, 0),
        ];
        let labels = |column, filters: &Filters| -> Vec<String> {
            let choices = grouping().choices(items.iter(), column, filters);
            choices.into_iter().map(|g| g.label).collect()
        };
        let none = Filters::default();
        assert_eq!(
            labels(Column::Name, &none),
            ["0 - 9", "A - H", "Q - Z", "Other"]
        );
        assert_eq!(
            labels(Column::Size, &none),
            [
                "Empty (0 KB)",
                "Tiny (0 - 16 KB)",
                "Medium (1 - 128 MB)",
                "Unspecified"
            ]
        );
        assert_eq!(
            labels(Column::Extension, &none),
            [".md", ".txt", "Unspecified"]
        );
        assert_eq!(labels(Column::Type, &none), ["File folder", "Text"]);
        // One that is ticked stays, even if nothing is in it any more.
        let mut filters = Filters::default();
        filters.set(Column::Extension, &Group::new(0, ".log"), true);
        assert_eq!(
            labels(Column::Extension, &filters),
            [".log", ".md", ".txt", "Unspecified"]
        );
    }

    #[test]
    fn groups_are_laid_out_in_columns() {
        let run = |start, count| GroupRun {
            label: String::new(),
            start,
            count,
        };
        let runs = [run(0, 5), run(5, 1), run(6, 2)];
        let sizes = ColumnSizes {
            item: 100,
            row: 20,
            column_gap: 10,
            group_gap: 1,
            indent: 0,
            left: 0,
            top: 30,
            width: 500,
            height: 95,
            scroll_bar: 17,
        };
        // Three rows fit. The second group is as wide as its heading.
        let layout = GroupColumns::new(&runs, &[50, 120, 50], sizes);
        let spans: Vec<_> = layout.spans().collect();
        assert_eq!(spans, [(0, 210), (211, 331), (332, 432)]);
        let places: Vec<_> = (0..8).map(|index| layout.place(index)).collect();
        assert_eq!(places[..4], [(0, 30), (0, 50), (0, 70), (110, 30)]);
        assert_eq!(places[4..], [(110, 50), (211, 30), (332, 30), (332, 50)]);
        assert_eq!(layout.heading_at(209, 29), Some(0));
        assert_eq!(layout.heading_at(210, 29), None);
        assert_eq!(layout.heading_at(332, 0), Some(2));
        assert_eq!(layout.heading_at(332, 30), None);

        // A scroll bar takes the room of the third row.
        let narrow = ColumnSizes {
            width: 431,
            ..sizes
        };
        let layout = GroupColumns::new(&runs, &[50, 120, 50], narrow);
        assert_eq!(layout.place(2), (110, 30));
        assert_eq!(layout.place(7), (442, 50));

        // Space before the first group, and before the items in each column.
        let inset = ColumnSizes {
            item: 80,
            indent: 20,
            left: 14,
            ..sizes
        };
        let layout = GroupColumns::new(&runs, &[50, 120, 150], inset);
        assert_eq!(layout.place(0), (34, 30));
        assert_eq!(layout.place(3), (144, 30));
        assert_eq!(layout.place(7), (366, 50));
        assert_eq!([0, 3].map(|index| layout.column_left(index)), [0, 124]);
        // The last column's items end where its heading does.
        assert_eq!(layout.spans().last(), Some((346, 496)));
        assert_eq!(layout.place_without_headings(0), (0, 0));
        assert_eq!(layout.place_without_headings(3), (144, 0));
        assert_eq!(layout.place_without_headings(7), (416, 20));

        // There is always a row, even where none fits.
        let low = ColumnSizes { height: 5, ..sizes };
        let layout = GroupColumns::new(&runs, &[0; 3], low);
        assert_eq!(layout.place(1), (110, 30));
        assert_eq!(GroupColumns::new(&[], &[], sizes).place(3), (0, 0));
    }

    #[test]
    fn items_are_brought_together_by_group() {
        let days_ago = |name: &str, is_dir, size, days: i64| {
            let time = (grouping().today - days) as u64 * 864_000_000_000 + 1;
            entry(name, is_dir, size, time)
        };
        // As sorted by name, with folders first.
        let items = [
            days_ago("Apps", true, 0, 1),
            days_ago("Zoo", true, 0, 0),
            days_ago("a.txt", false, 1, 0),
            days_ago("b.txt", false, 5 << 20, 400),
            days_ago("c.txt", false, 2, 1),
            entry("d.txt", false, 0, 0),
        ];
        let grouped = |column, ascending| {
            let mut items = items.to_vec();
            grouping().sort_groups(&mut items, column, ascending);
            let runs = grouping().runs(&items, column);
            // The runs cover every item, in order.
            assert_eq!(runs.iter().map(|run| run.count).sum::<usize>(), items.len());
            assert!(runs.windows(2).all(|pair| pair[0].end() == pair[1].start));
            runs.into_iter()
                .map(|run| {
                    let names = names(&items[run.start..run.end()]).join(" ");
                    format!("{}: {names}", run.label)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            grouped(Column::Modified, false),
            [
                "Today: Zoo a.txt",
                "Yesterday: Apps c.txt",
                "A long time ago: b.txt",
                "Unspecified: d.txt",
            ]
        );
        assert_eq!(
            grouped(Column::Modified, true),
            [
                "Unspecified: d.txt",
                "A long time ago: b.txt",
                "Yesterday: Apps c.txt",
                "Today: Zoo a.txt",
            ]
        );
        assert_eq!(
            grouped(Column::Size, false),
            [
                "Medium (1 - 128 MB): b.txt",
                "Tiny (0 - 16 KB): a.txt c.txt",
                "Empty (0 KB): d.txt",
                "Unspecified: Apps Zoo",
            ]
        );
        assert_eq!(
            grouped(Column::Name, true),
            ["A - H: Apps a.txt b.txt c.txt d.txt", "Q - Z: Zoo"]
        );
        assert_eq!(
            grouped(Column::Type, false),
            ["Text: a.txt b.txt c.txt d.txt", "File folder: Apps Zoo"]
        );
        assert_eq!(grouping().runs(&[], Column::Name), []);
    }

    #[test]
    fn days_picked_in_the_calendar_filter_a_date_column() {
        let groups = grouping();
        let made = |name: &str, days_ago: i64| {
            let start = (groups.today - days_ago) as u64 * 864_000_000_000;
            entry(name, false, 0, start + 1)
        };
        let mut items = vec![made("0", 0), made("5", 5), made("6", 6), made("9", 9)];
        items.push(entry("unknown", false, 0, 0));
        let shown = |filters: &Filters| -> Vec<&str> {
            let shown = items.iter().filter(|e| filters.allow(e, &groups));
            shown.map(|e| e.name.as_str()).collect()
        };
        let mut filters = Filters::default();
        let days = Some((groups.today - 6, groups.today - 5));
        assert!(filters.set_days(Column::Modified, days));
        assert!(!filters.set_days(Column::Modified, days));
        assert!(!filters.is_empty());
        assert_eq!(shown(&filters), ["5", "6"]);
        // A ticked choice adds to the days picked.
        let today = groups.group(&items[0], Column::Modified);
        filters.set(Column::Modified, &today, true);
        assert_eq!(shown(&filters), ["0", "5", "6"]);
        filters.set(Column::Modified, &today, false);
        assert!(filters.set_days(Column::Modified, None));
        assert!(filters.is_empty());
        filters.set_days(Column::Modified, days);
        assert!(filters.clear_days());
        assert!(!filters.clear_days());
        assert!(filters.is_empty());
        // Hiding the column drops them.
        filters.set_days(Column::Created, days);
        assert_eq!(shown(&filters).len(), 0);
        assert!(filters.keep_only(Columns::default()));
        assert_eq!(shown(&filters).len(), 5);
    }

    #[test]
    fn filters_widen_within_a_column_and_narrow_across_columns() {
        let items = [
            entry("a.txt", false, 0, 0),
            entry("b.md", false, 1, 0),
            entry("z.txt", false, 1, 0),
            entry("docs", true, 0, 0),
        ];
        let shown = |filters: &Filters| -> Vec<&str> {
            let groups = grouping();
            let shown = items.iter().filter(|e| filters.allow(e, &groups));
            shown.map(|e| e.name.as_str()).collect()
        };
        let txt = grouping().group(&items[0], Column::Extension);
        let md = grouping().group(&items[1], Column::Extension);
        let a_to_h = grouping().group(&items[0], Column::Name);
        let mut filters = Filters::default();
        assert_eq!(shown(&filters).len(), 4);
        assert!(filters.set(Column::Extension, &txt, true));
        assert!(!filters.set(Column::Extension, &txt, true));
        assert_eq!(shown(&filters), ["a.txt", "z.txt"]);
        filters.set(Column::Extension, &md, true);
        assert_eq!(shown(&filters), ["a.txt", "b.md", "z.txt"]);
        filters.set(Column::Name, &a_to_h, true);
        assert_eq!(shown(&filters), ["a.txt", "b.md"]);
        // Extension isn't among the default columns, so its filter goes.
        assert!(filters.keep_only(Columns::default()));
        assert!(!filters.keep_only(Columns::default()));
        assert_eq!(shown(&filters), ["a.txt", "b.md", "docs"]);
        filters.set(Column::Name, &a_to_h, false);
        assert!(filters.is_empty());
    }

    #[test]
    fn undone_actions_can_be_redone_until_something_new_is_done() {
        let mut history = History::default();
        history.did("copy");
        history.did("rename");
        let action = history.take_done().unwrap();
        assert_eq!(action, "rename");
        history.undid(action);
        let action = history.take_done().unwrap();
        history.undid(action);
        assert!(history.last_done().is_none());
        // In the order they were first done.
        let action = history.take_undone().unwrap();
        assert_eq!(action, "copy");
        history.redid(action);
        assert_eq!(history.last_done(), Some(&"copy"));
        assert!(history.can_redo());
        history.did("delete");
        assert!(!history.can_redo());
        assert_eq!(history.take_done(), Some("delete"));
        assert_eq!(history.take_done(), Some("copy"));
        history.did("move");
        history.undid("copy");
        history.did_for_good();
        assert!(history.last_done().is_none());
        assert!(!history.can_redo());
    }

    #[test]
    fn centre_squares() {
        // Three wide and two tall.
        let pixels = [1, 2, 3, 4, 5, 6];
        assert_eq!(centre_square(&pixels, 3, 1), [2]);
        assert_eq!(centre_square(&pixels, 3, 2), [1, 2, 4, 5]);
        assert_eq!(
            centre_square(&pixels, 3, 4),
            [0, 0, 0, 0, 1, 2, 3, 0, 4, 5, 6, 0, 0, 0, 0, 0]
        );
        // A row icon has space around it.
        let row: Vec<u32> = (0..20 * 21).collect();
        assert_eq!(centre_square(&row, 20, 16)[0], 2 * 20 + 2);
    }

    #[test]
    fn access_keys() {
        assert_eq!(access_key("Sho&w more options"), Some('W'));
        assert_eq!(access_key("P&roperties\tAlt+Enter"), Some('R'));
        assert_eq!(access_key("Compress to..."), None);
        assert_eq!(access_key("Cut && paste"), None);
        assert_eq!(access_key("Cut && &paste"), Some('P'));
        assert_eq!(access_key("Open\t&x"), None);
        assert_eq!(access_key("&"), None);
    }

    #[test]
    fn badges_with_the_same_letter_are_numbered() {
        // Explorer's for a folder: Cut, Copy, Open, Open in Terminal and Show more options.
        assert_eq!(
            key_badges(&['t', 'c', 'O', 'T', 'W']),
            ["T1", "C", "O", "T2", "W"]
        );
        assert!(key_badges(&[]).is_empty());
    }

    #[test]
    fn typing_a_badge_picks_its_item() {
        let badges = key_badges(&['t', 'c', 'T']);
        assert_eq!(typed_key(&badges, "", 'c'), TypedKey::Picks(1));
        assert_eq!(typed_key(&badges, "", 't'), TypedKey::Starts("T".into()));
        assert_eq!(typed_key(&badges, "T", '2'), TypedKey::Picks(2));
        assert_eq!(typed_key(&badges, "T", '3'), TypedKey::Nothing);
        assert_eq!(typed_key(&badges, "", 'x'), TypedKey::Nothing);
        assert_eq!(typed_key(&badges, "", '1'), TypedKey::Nothing);
    }

    #[test]
    fn menu_directions() {
        // Room under it, or just enough.
        assert_eq!(menu_direction(100, 300, 0, 1000), (false, false));
        assert_eq!(menu_direction(700, 300, 0, 1000), (false, false));
        // Only above it, also on a screen above the main one.
        assert_eq!(menu_direction(701, 300, 0, 1000), (true, true));
        assert_eq!(menu_direction(-50, 300, -1000, 0), (true, true));
        // Neither: from 200 to 1000, with the mouse nearer to one end or the other.
        assert_eq!(menu_direction(500, 800, 0, 1000), (false, false));
        assert_eq!(menu_direction(700, 800, 0, 1000), (false, true));
        // Taller than the screen.
        assert_eq!(menu_direction(400, 1200, 0, 1000), (false, false));
    }

    #[test]
    fn dotted_extensions() {
        assert_eq!(dotted_extension("setup.log"), ".log");
        assert_eq!(dotted_extension(".log"), ".log");
        assert_eq!(dotted_extension("a.tar.gz"), ".gz");
        assert_eq!(dotted_extension("README"), "");
        assert_eq!(dotted_extension("odd."), "");
    }

    #[test]
    fn menu_extensions_in_a_manifest() {
        let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="x"><Identity Name="A" Version="1.0.0.0"/>
 <Applications>
  <Application Id="App" Executable="a.exe">
   <uap:VisualElements DisplayName="A" Square44x44Logo="Assets\Logo.png"><uap:DefaultTile/></uap:VisualElements>
   <Extensions>
    <uap:Extension Category="windows.fileTypeAssociation">
     <uap3:Verb Id="print">Print</uap3:Verb>
    </uap:Extension>
    <desktop4:Extension Category="windows.fileExplorerContextMenus">
     <desktop4:FileExplorerContextMenus>
      <desktop4:ItemType Type="*">
       <desktop4:Verb Id="One" Clsid="01234567-89ab-cdef-0123-456789abcdef" />
      </desktop4:ItemType>
      <!-- <desktop4:ItemType Type="Drive"><desktop4:Verb Id="No" Clsid="0"/></desktop4:ItemType> -->
      <desktop5:ItemType Type="Directory\Background">
       <desktop5:Verb Clsid = '01234567-89AB-CDEF-0123-456789ABCDEF'
         Id='One'/>
       <desktop5:Verb Id="Two" Clsid="{AAAAAAAA-89AB-CDEF-0123-456789ABCDEF}"/>
      </desktop5:ItemType>
     </desktop4:FileExplorerContextMenus>
    </desktop4:Extension>
    <uap3:Verb Id="other" Clsid="1">Other</uap3:Verb>
   </Extensions>
  </Application>
 </Applications>
</Package>"#;
        let extension = |class: &str, kinds: &[&str]| MenuExtension {
            app: "App".into(),
            logo: "Assets\\Logo.png".into(),
            kinds: kinds.iter().map(|k| k.to_string()).collect(),
            class: format!("{class}-89AB-CDEF-0123-456789ABCDEF"),
        };
        assert_eq!(
            menu_extensions(manifest),
            [
                extension("01234567", &["*", "Directory\\Background"]),
                extension("AAAAAAAA", &["Directory\\Background"]),
            ]
        );
        assert_eq!(menu_extensions("<Package><Applications/>"), []);
        assert_eq!(menu_extensions("<ItemType Type=\"*"), []);
        assert_eq!(menu_extensions("<ItemType Type><Verb Clsid=1></x"), []);
    }

    #[test]
    fn menu_extensions_have_to_suit_every_item() {
        use MenuItemKind::*;
        let extension = |kinds: &[&str]| MenuExtension {
            app: String::new(),
            logo: String::new(),
            kinds: kinds.iter().map(|k| k.to_string()).collect(),
            class: String::new(),
        };
        let files = extension(&["*"]);
        assert!(files.suits(&[File(".txt".into()), File("".into())]));
        assert!(!files.suits(&[File(".txt".into()), Folder]));
        assert!(!files.suits(&[Background]));
        assert!(!files.suits(&[]));
        let pictures = extension(&[".JPG", ".png", "Directory"]);
        assert!(pictures.suits(&[File(".jpg".into()), File(".PNG".into()), Folder]));
        assert!(!pictures.suits(&[File(".jpg".into()), File(".txt".into())]));
        assert!(!pictures.suits(&[File("".into())]));
        // A drive isn't a folder to Windows, nor is the folder being shown.
        assert!(!pictures.suits(&[Drive]) && !pictures.suits(&[Background]));
        assert!(extension(&["drive"]).suits(&[Drive]));
        assert!(extension(&["Directory\\Background"]).suits(&[Background]));
    }

    #[test]
    fn package_families() {
        let full = "Microsoft.WindowsNotepad_11.2510.14.0_x64__8wekyb3d8bbwe";
        let family = Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe".to_owned());
        assert_eq!(package_family(full), family);
        // With a resource id.
        assert_eq!(package_family("A_1.0_x86_en_p"), Some("A_p".to_owned()));
        assert_eq!(package_family("A"), None);
    }

    #[test]
    fn renamed_drives() {
        let renamed = |shown, was, name| renamed_drive(shown, was, name);
        assert_eq!(renamed("Dev (D:)", "Dev", "Work").unwrap(), "Work (D:)");
        // With the letters first, which is a setting of Windows.
        assert_eq!(renamed("(D:) Dev", "Dev", "Work").unwrap(), "(D:) Work");
        assert_eq!(renamed("Local Disk (D:)", "", "Work"), None);
        assert_eq!(renamed("Dev (D:)", "Dev", ""), None);
        assert_eq!(renamed("Old (D:)", "Dev", "Work"), None);
    }

    #[test]
    fn missing_drives() {
        // C and D.
        let missing = |folder: &str| is_on_missing_drive(Path::new(folder), 0b1100);
        assert!(!missing("C:\\"));
        assert!(!missing("d:\\Photos"));
        assert!(missing("E:\\"));
        assert!(missing("e:\\Photos\\2024"));
        // This PC, Home, and what isn't on a drive.
        assert!(!missing(""));
        assert!(!missing(HOME));
        assert!(!missing("\\\\server\\share"));
    }

    #[test]
    fn waits_for_the_commands_of_packages() {
        let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let expected = names(&["9F156763-7844-4DC4-B2B1-901F640F5155"]);
        let at_first = names(&["open", "{753CD44D-2A35-4C71-AD74-307E0FB0D345}"]);
        assert!(!has_packaged(&at_first, &expected));
        let later = names(&["open", "{9f156763-7844-4dc4-b2b1-901f640f5155}"]);
        assert!(has_packaged(&later, &expected));
        // There is nothing to wait for.
        assert!(has_packaged(&at_first, &[]));
    }

    #[test]
    fn orders_the_menu_of_a_cloud() {
        let menu = |verbs: &[&str]| -> Vec<ClassicItem> {
            let items = verbs.iter().map(|verb| ClassicItem {
                verb: verb.trim_end_matches('>').to_owned(),
                is_line: *verb == "|",
                has_submenu: verb.ends_with('>'),
            });
            items.collect()
        };
        let onedrive = menu(&[
            "open",
            "pintohome",
            "|",
            "MakeAvailableOffline",
            "MakeAvailableOnline",
            "{753CD44D}",
            "|",
            "{9F156763}",
            "{AAF1E27D}>",
            "git_gui",
            "SevenZip>",
            "|",
            "Backup",
        ]);
        assert_eq!(order_in_cloud(&onedrive), Some(vec![7, 8, 9]));
        // No other programs have commands for it.
        let alone = menu(&["open", "|", "MakeAvailableOnline"]);
        assert_eq!(order_in_cloud(&alone), Some(Vec::new()));
        // Not in a cloud.
        let folder = menu(&["open", "pintohome", "|", "sharing>", "|", "git_gui"]);
        assert_eq!(order_in_cloud(&folder), None);
        assert_eq!(order_in_cloud(&[]), None);
    }

    #[test]
    fn drive_commands() {
        for verb in [
            "format",
            "Eject",
            "disconnectNetworkDrive",
            "encrypt-bde-elev",
            "manage-bde",
        ] {
            assert!(is_drive_command(verb), "{verb}");
        }
        for verb in ["", "open", "properties", "PowerShell7x64", "formatted"] {
            assert!(!is_drive_command(verb), "{verb}");
        }
    }

    #[test]
    fn items_added_in_the_navigation_pane() {
        let known = ["Give access to", "Properties"].map(str::to_owned);
        assert!(is_added_in_pane("Open in &Terminal", "{9F156763}", &known));
        assert!(is_added_in_pane("Ne&w", "New", &known));
        assert!(!is_added_in_pane(
            "&Give access to",
            "Windows.Share",
            &known
        ));
        assert!(!is_added_in_pane("&Paste", "paste", &known));
    }

    #[test]
    fn names_for_copies_of_drives() {
        assert_eq!(drive_copy_name("Dev (D:)"), "Dev (D)");
        assert_eq!(drive_copy_name("a/b (E:)"), "ab (E)");
    }

    #[test]
    fn only_files_are_shared() {
        assert!(can_share(&[false]));
        assert!(can_share(&[false, false]));
        assert!(!can_share(&[true]));
        assert!(!can_share(&[false, true]));
        assert!(!can_share(&[]));
    }

    #[test]
    fn menu_process_ends() {
        let done =
            |used, held| menu_process_is_done(Duration::from_secs(used), Duration::from_secs(held));
        assert!(!done(0, 0));
        assert!(!done(9, 9));
        assert!(done(10, 10));
        // An extension still works without a window, or has just finished.
        assert!(!done(30, 0));
        assert!(!done(30, 5));
        assert!(done(30, 10));
        // It never lets go.
        assert!(done(60, 0));
        // But a window can stay open for as long as it likes.
        assert!(!done(0, 600));
    }

    #[test]
    fn shell_commands_by_verb() {
        let all = ShellCommands {
            open: true,
            change: true,
            rename: true,
            copy: true,
            paste: true,
            paste_shortcut: true,
            link: true,
            share: true,
        };
        let command = |verb| ShellCommand::from_verb(verb, all);
        assert_eq!(command("Rename"), Some(ShellCommand::Rename));
        assert_eq!(command("delete"), Some(ShellCommand::Delete));
        assert_eq!(command("open"), Some(ShellCommand::Open));
        assert_eq!(command("opennewtab"), Some(ShellCommand::NewTab));
        assert_eq!(command("opennewwindow"), Some(ShellCommand::NewWindow));
        assert_eq!(command("Windows.ModernShare"), Some(ShellCommand::Share));
        // Files are opened by Windows, as are several folders.
        let files = ShellCommands { open: false, ..all };
        assert_eq!(ShellCommand::from_verb("open", files), None);
        assert_eq!(command("paste"), Some(ShellCommand::Paste));
        assert_eq!(command("pastelink"), Some(ShellCommand::PasteShortcut));
        assert_eq!(command("link"), Some(ShellCommand::CreateShortcut));
        // What the app can't do is left to Windows, which may be able to.
        let none = ShellCommands {
            open: false,
            change: false,
            rename: false,
            copy: false,
            paste: false,
            paste_shortcut: false,
            link: false,
            share: false,
        };
        // A drive.
        let drive = ShellCommands {
            rename: true,
            copy: true,
            ..none
        };
        assert_eq!(ShellCommand::from_verb("rename", drive), command("rename"));
        assert_eq!(ShellCommand::from_verb("copy", drive), command("copy"));
        assert_eq!(ShellCommand::from_verb("delete", drive), None);
        // OneDrive in the navigation pane.
        let cloud = ShellCommands { copy: true, ..none };
        assert_eq!(ShellCommand::from_verb("copy", cloud), command("copy"));
        assert_eq!(ShellCommand::from_verb("rename", cloud), None);
        for verb in [
            "open",
            "cut",
            "copy",
            "paste",
            "pastelink",
            "link",
            "rename",
            "windows.modernshare",
            "delete",
        ] {
            assert_eq!(ShellCommand::from_verb(verb, none), None);
        }
        let path = Some(ShellCommand::CopyPath);
        assert_eq!(ShellCommand::from_verb("copyaspath", none), path);
        // Other programs' commands often have no name.
        assert_eq!(command(""), None);
        assert_eq!(command("properties"), None);
    }

    /// Drives with what the tests below ask for: C: is 83% full, T: nearly full, E: empty.
    fn drives() -> Vec<Drive> {
        let drive = |root: &str, space: Option<(u64, u64)>, file_system: &str| Drive {
            root: root.to_owned(),
            space: space.map(|(total, free)| Space { total, free }),
            file_system: file_system.to_owned(),
            ..Drive::default()
        };
        vec![
            drive("C:\\", Some((160_939_618_304, 27_725_004_800)), "NTFS"),
            drive("E:\\", None, ""),
            drive("T:\\", Some((61_800_448, 981_504)), "FAT32"),
            Drive {
                is_network: true,
                network_location: r"\\server\share".to_owned(),
                ..drive("Z:\\", Some((2_000 << 30, 1_900 << 30)), "NTFS")
            },
        ]
    }

    fn drive_entries(drives: &[Drive]) -> Vec<Entry> {
        let entry = |drive: &Drive| Entry {
            name: drive.root.clone(),
            is_dir: true,
            ..Entry::default()
        };
        drives.iter().map(entry).collect()
    }

    #[test]
    fn drives_are_described_as_in_explorer() {
        let drives = drives();
        let row = |drive: &Drive| {
            let columns = Column::FOR_DRIVES.into_iter().skip(2);
            let cells: Vec<String> = columns.map(|column| drive.cell(column)).collect();
            cells.join("|")
        };
        // What File Explorer had for the first and third.
        assert_eq!(row(&drives[0]), "149 GB|25.8 GB||NTFS||83%|");
        assert_eq!(row(&drives[2]), "58.9 MB|958 KB||FAT32||98%|");
        assert_eq!(row(&drives[1]), "||||||");
        assert_eq!(drives[3].cell(Column::NetworkLocation), r"\\server\share");
        let space = drives[0].space.unwrap();
        assert_eq!(space.text(), "25.8 GB free of 149 GB");
    }

    #[test]
    fn the_bar_of_a_drive_is_as_long_as_it_is_full() {
        let space = |total, free| Space { total, free };
        assert_eq!(space(1000, 250).used_of(188), 141);
        assert_eq!(space(1000, 1000).used_of(188), 0);
        assert_eq!(space(1000, 0).used_of(188), 188);
        assert_eq!(space(0, 0).used_of(188), 0);
        // Nor does it matter how big it is, or if more is free than there is.
        assert_eq!(space(u64::MAX, 0).used_of(PARTS), PARTS);
        assert_eq!(space(10, 20).used_of(100), 0);
        assert!(!space(1000, 100).is_nearly_full());
        assert!(space(1000, 99).is_nearly_full());
        assert!(!space(0, 0).is_nearly_full());
    }

    #[test]
    fn drives_are_sorted_by_their_own_columns() {
        let drives = drives();
        let sorted = |by, ascending| {
            let mut entries = drive_entries(&drives);
            sort_entries(&mut entries, by, ascending, &|_| "", &drives);
            let letters = entries.iter().map(|entry| &entry.name[..1]);
            letters.collect::<String>()
        };
        assert_eq!(sorted(Column::Name, true), "CETZ");
        assert_eq!(sorted(Column::TotalSize, true), "ETCZ");
        assert_eq!(sorted(Column::TotalSize, false), "ZCTE");
        assert_eq!(sorted(Column::FreeSpace, true), "ETCZ");
        assert_eq!(sorted(Column::PercentFull, false), "TCZE");
        assert_eq!(sorted(Column::FileSystem, true), "ETCZ");
        assert_eq!(sorted(Column::NetworkLocation, false), "ZCET");
    }

    #[test]
    fn drives_are_grouped_as_in_explorer() {
        let drives = drives();
        let grouping = Grouping {
            drives: &drives,
            ..grouping()
        };
        let groups = |column| {
            let mut entries = drive_entries(&drives);
            grouping.sort_groups(&mut entries, column, true);
            let runs = grouping.runs(&entries, column);
            let runs = runs
                .iter()
                .map(|run| format!("{} {}", run.label, run.count));
            runs.collect::<Vec<_>>().join(", ")
        };
        assert_eq!(
            groups(Column::Type),
            "Devices and drives 3, Network locations 1"
        );
        assert_eq!(
            groups(Column::PercentFull),
            "Unspecified 1, 0% - 9% 1, 80% - 89% 1, 90% - 99% 1"
        );
        assert_eq!(
            groups(Column::TotalSize),
            "Unspecified 1, 0 - 16 GB 1, 80 - 250 GB 1, > 1 TB 1"
        );
        assert_eq!(
            groups(Column::FreeSpace),
            "Unspecified 1, Tiny (0 - 2 GB) 1, Medium (10 - 40 GB) 1, Gigantic (> 128 GB) 1"
        );
        assert_eq!(groups(Column::FileSystem), "Unspecified 1, FAT32 1, NTFS 2");
        // The filter of Type has the types themselves.
        let entry = &drive_entries(&drives)[3];
        assert_eq!(grouping.group(entry, Column::Type).label, "File folder");
    }

    #[test]
    fn the_columns_of_this_pc_are_saved_apart() {
        use Column::*;
        let all = Column::FOR_DRIVES
            .into_iter()
            .fold(Columns::for_drives(), |columns, column| {
                match columns.contains(column) {
                    true => columns,
                    false => columns.toggled(column),
                }
            });
        assert!(all.left_to_right().eq(Column::FOR_DRIVES));
        assert_eq!(all.drive_bits(), 0x9_8765_4321);
        assert_eq!(Columns::from_drive_bits(all.drive_bits()), all);
        let some = all.toggled(Type).toggled(Comments).reordered(&[1, 0]);
        assert_eq!(Columns::from_drive_bits(some.drive_bits()), some);
        assert!(Columns::from_drive_bits(0).left_to_right().eq([Name]));
        // Those of folders have the numbers they always had.
        assert_eq!(Columns::default().bits(), 0x4321);
        assert!(
            Column::ALL
                .into_iter()
                .zip(0..)
                .all(|(c, i)| c as usize == i)
        );
    }

    #[test]
    fn columns_are_chosen_in_a_list() {
        use Column::*;
        let mut choice = ColumnChoice::new(Columns::for_drives(), &Column::FOR_DRIVES);
        let listed: Vec<Column> = choice.rows().iter().map(|row| row.0).collect();
        assert_eq!(listed, Column::FOR_DRIVES);
        assert_eq!(choice.rows().iter().filter(|row| row.1).count(), 4);
        assert_eq!(choice.columns(), Columns::for_drives());
        // Percent Full goes before Name, and Type is hidden.
        choice.set_shown(7, true);
        let place = (0..9).fold(7, |row, _| choice.move_row(row, true));
        assert_eq!(place, 0);
        choice.set_shown(2, false);
        let picked: Vec<Column> = choice.columns().left_to_right().collect();
        assert_eq!(picked, [PercentFull, Name, TotalSize, FreeSpace]);
        assert_eq!(choice.move_row(8, false), 8);
        // Name can't be.
        choice.set_shown(1, false);
        assert!(choice.columns().contains(Name));
        // A search's Folder path is listed where it is, though it isn't a choice.
        let search = Columns::default().for_page(true, false);
        let mut choice = ColumnChoice::new(search, Column::choices(false));
        assert_eq!(choice.rows()[1], (Folder, true));
        choice.set_shown(1, false);
        assert_eq!(choice.columns(), search);
        assert_eq!(choice.rows().last(), Some(&(Attributes, false)));
    }

    /// Text like the registry's, "30F125B7" for example, with the start of each property written
    /// short.
    fn saved(text: &str) -> Vec<u8> {
        let text = text.replace('*', "30F125B7EF471A10A5F102608C9EEBAC");
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
        let byte = |pair: &[u8]| u8::from_str_radix(str::from_utf8(pair).unwrap(), 16).unwrap();
        digits.chunks(2).map(byte).collect()
    }

    /// What Explorer saved for the columns of a folder of pictures: Name, Date, Type, Size and Tags.
    const PICTURE_COLUMNS: &str = "FDDFDFFD 10000000 00000000 00000000 05000000 18000000
        *0A000000 A0000000 B474DBF787420341AFBAF1B13DCD75CF64000000 A0000000
        *04000000 78000000 *0C000000 50000000 E0859FF2F94F6810AB9108002B27B3D905000000 58000000";

    #[test]
    fn views_are_saved_as_explorer_does() {
        for view in View::ALL {
            let saved = view.to_saved();
            assert_eq!(
                View::from_saved(saved.mode, Some(saved.icon_size)),
                Some(view)
            );
            assert!(guid_bytes(saved.class).is_some());
        }
        // Sizes that the app doesn't have.
        assert_eq!(View::from_saved(1, Some(128)), Some(View::LargeIcons));
        assert_eq!(View::from_saved(1, Some(200)), Some(View::ExtraLargeIcons));
        assert_eq!(View::from_saved(1, Some(16)), Some(View::SmallIcons));
        assert_eq!(View::from_saved(1, None), Some(View::MediumIcons));
        assert_eq!(View::from_saved(77, Some(16)), None);
    }

    #[test]
    fn sorting_is_saved_as_explorer_does() {
        // By size, the largest first, and then by name.
        let bytes = saved("02000000 *0C000000 FFFFFFFF *0A000000 01000000");
        assert_eq!(sort_from_saved(&bytes), Some((Column::Size, false)));
        let bytes = saved("01000000 *0E000000 01000000");
        assert_eq!(sort_from_saved(&bytes), Some((Column::Modified, true)));
        assert_eq!(sort_to_saved((Column::Modified, true)), Some(bytes));
        for column in Column::choices(false) {
            let bytes = sort_to_saved((*column, false)).unwrap();
            assert_eq!(sort_from_saved(&bytes), Some((*column, false)));
        }
        // By nothing, by something that the app doesn't have, and cut off.
        assert_eq!(sort_from_saved(&saved("00000000")), None);
        let tags = saved("01000000 E0859FF2F94F6810AB9108002B27B3D905000000 01000000");
        assert_eq!(sort_from_saved(&tags), None);
        assert_eq!(sort_from_saved(&saved("01000000 *0E")), None);
        assert_eq!(sort_from_saved(&[]), None);
        assert_eq!(sort_to_saved((Column::Folder, true)), None);
    }

    /// What File Explorer wrote for Apply to Folders in a folder with large icons, sorted by size
    /// with the largest first and grouped by type.
    const APPLIED: &str = "\
         1C000000000000000000000000000000000000000000000000000000F1F1F1F114000000000000000000\
         000000000000D0020000CC0200003153505305D5CDD59C2E1B10939708002B2CF9AE8300000022000000\
         00470072006F0075007000420079004B00650079003A0046004D005400490044000000080000004E0000\
         007B00420037003200350046003100330030002D0034003700450046002D0031003000310041002D0041\
         003500460031002D003000320036003000380043003900450045004200410043007D0000000000330000\
         002200000000470072006F00750070004200790044006900720065006300740069006F006E0000001300\
         0000010000005B0000000A0000000053006F00720074000000420000001E000000700072006F00700034\
         00320039003400390036003700320039003500000000001C0000000100000030F125B7EF471A10A5F102\
         608C9EEBAC0C000000FFFFFFFF250000001400000000470072006F007500700056006900650077000000\
         0B000000FFFF00001B0000000A000000004D006F00640065000000130000000100000023000000120000\
         0000490063006F006E00530069007A00650000001300000060000000BD000000100000000043006F006C\
         0049006E0066006F000000420000001E000000700072006F007000340032003900340039003600370032\
         00390035000000000078000000FDDFDFFD100000000000000000000000040000001800000030F125B7EF\
         471A10A5F102608C9EEBAC0A0000001001000030F125B7EF471A10A5F102608C9EEBAC0E000000900000\
         0030F125B7EF471A10A5F102608C9EEBAC040000007800000030F125B7EF471A10A5F102608C9EEBAC0C\
         000000500000002F0000001E00000000470072006F0075007000420079004B00650079003A0050004900\
         4400000013000000040000001F0000000E00000000460046006C00610067007300000013000000110020\
         413100000020000000004C006F0067006900630061006C0056006900650077004D006F00640065000000\
         13000000030000000000000000000000";

    #[test]
    fn folders_look_as_explorer_applied_to_all() {
        let digit = |digit: &u8| (*digit as char).to_digit(16).unwrap() as u8;
        let pairs = APPLIED.as_bytes().chunks(2);
        let bytes: Vec<u8> = pairs
            .map(|two| digit(&two[0]) << 4 | digit(&two[1]))
            .collect();
        let usual = FolderLook {
            view: View::Details,
            sort: (Column::Name, true),
            group_by: None,
            columns: Columns::new([Column::Name]),
            widths: Widths::default(),
        };
        let applied = SavedDefaults::new(&bytes).unwrap();
        let look = applied.look(usual).unwrap();
        assert_eq!(look.view, View::LargeIcons);
        assert_eq!(look.sort, (Column::Size, false));
        assert_eq!(look.group_by, Some((Column::Type, true)));
        let columns = [Column::Name, Column::Modified, Column::Type, Column::Size];
        assert_eq!(look.columns, Columns::new(columns));
        assert_eq!(look.widths.0[Column::Name as usize], 0x110);
        // It isn't text.
        assert_eq!(applied.text(saved::MODE), None);

        // One that is cut off anywhere is no use, but does no harm.
        for end in 0..bytes.len() {
            if let Some(part) = SavedDefaults::new(&bytes[..end]) {
                part.look(usual);
            }
        }
        assert!(SavedDefaults::new(&[]).is_none());
        assert!(SavedDefaults::new(b"something else").is_none());
    }

    #[test]
    fn folder_types_are_guessed_from_the_files() {
        let (text, picture) = (Some("Documents"), Some("Pictures"));
        assert_eq!(likely_folder_type(&[]), "Generic");
        assert_eq!(likely_folder_type(&[text]), "Documents");
        assert_eq!(likely_folder_type(&[text, picture, picture]), "Pictures");
        assert_eq!(likely_folder_type(&[text, picture]), "Generic");
        assert_eq!(likely_folder_type(&[None, None, Some("Music")]), "Generic");
    }

    #[test]
    fn groups_are_saved_as_explorer_does() {
        let (guid, number) = Column::Type.property().unwrap();
        assert_eq!(Column::from_property(guid, number), Some(Column::Type));
        let lower = guid.to_ascii_lowercase();
        assert_eq!(Column::from_property(&lower, number), Some(Column::Type));
        let none = "{00000000-0000-0000-0000-000000000000}";
        assert_eq!(Column::from_property(none, 0), None);
        // Status can't be grouped by here.
        let (guid, number) = Column::Status.property().unwrap();
        assert_eq!(Column::from_property(guid, number), None);
    }

    #[test]
    fn columns_are_saved_as_explorer_does() {
        use Column::*;
        let bytes = saved(PICTURE_COLUMNS);
        let (columns, widths) = columns_from_saved(&bytes, Widths::default()).unwrap();
        let shown: Vec<Column> = columns.left_to_right().collect();
        assert_eq!(shown, [Name, Type, Size]);
        assert_eq!(widths.pixels(Name, 1.0), 160);
        assert_eq!(widths.pixels(Size, 1.25), 100);
        assert_eq!(widths.pixels(Created, 1.0), 150);
        // Date and Tags, which the app doesn't have, stay where they are.
        assert_eq!(columns_to_saved(&bytes, columns, widths), bytes);
        let fewer = columns.toggled(Type).toggled(Created);
        let changed = columns_to_saved(&bytes, fewer, widths);
        let expected = "FDDFDFFD 10000000 00000000 00000000 05000000 18000000
            *0A000000 A0000000 B474DBF787420341AFBAF1B13DCD75CF64000000 A0000000
            *0C000000 50000000 E0859FF2F94F6810AB9108002B27B3D905000000 58000000
            *0F000000 96000000";
        assert_eq!(changed, saved(expected));
        // A folder without any saved gets a list of its own.
        let new = columns_to_saved(&[], Columns::default(), Widths::default());
        let (columns, widths) = columns_from_saved(&new, widths).unwrap();
        assert_eq!(columns, Columns::default());
        assert_eq!(widths.pixels(Name, 1.0), 320);
    }

    #[test]
    fn saved_columns_that_make_no_sense_are_left_out() {
        let bytes = saved(PICTURE_COLUMNS);
        let read = |bytes: &[u8]| columns_from_saved(bytes, Widths::default());
        assert_eq!(read(&[]), None);
        assert_eq!(read(&bytes[..bytes.len() - 1]), None);
        // Another mark, and more columns than there are.
        for at in [0, 16, 19] {
            let mut wrong = bytes.clone();
            wrong[at] = 0xAA;
            assert_eq!(read(&wrong), None);
        }
        // Name is there even if it wasn't saved, and a column that was dragged shut keeps its width.
        let bytes =
            saved("FDDFDFFD 10000000 00000000 00000000 01000000 18000000 *0C000000 00000000");
        let (columns, widths) = read(&bytes).unwrap();
        assert!(columns.left_to_right().eq([Column::Name, Column::Size]));
        assert_eq!(widths.pixels(Column::Size, 1.0), 100);
    }
}

//! Icons on the menus of the View, Search options and See more buttons, which are drawn here so
//! that they match Explorer's: the icon font has no glyphs like some of them, and none in two
//! colours.
//!
//! No Windows code: `draw` makes the pixels, and `win.rs` puts them on the menu.

// Only the Windows UI uses these outside of tests.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::fs_model::View;

/// Every icon is laid out on a square of this many units, one of which is a pixel at 100%.
pub const SIZE: f32 = 16.0;
/// The width of the space for a mark, in front of the icon, in the same units.
const MARK_SPACE: f32 = 28.0;

/// What is in front of an item's icon. Windows draws an icon over the mark it would give the
/// item itself, so the mark has to be part of the picture.
#[derive(Clone, Copy)]
pub enum Mark {
    None,
    /// The one in use, of several.
    Dot,
    /// Turned on.
    Tick,
}

impl Mark {
    fn strokes(self) -> &'static [Stroke] {
        match self {
            Mark::None => &[],
            Mark::Dot => &[Dot(6.0, 8.0)],
            Mark::Tick => &[Line(2.0, 7.75, 4.75, 10.5), Line(4.75, 10.5, 10.25, 5.0)],
        }
    }
}

/// A line one unit thick. The numbers are where its middle goes.
enum Stroke {
    /// From one point to another: x, y, x, y.
    Line(f32, f32, f32, f32),
    /// Around a frame: left, top, right, bottom, and the radius of its corners.
    Frame(f32, f32, f32, f32, f32),
    /// The same, filled in.
    Block(f32, f32, f32, f32, f32),
    /// Not a line but a filled circle, for `Mark::Dot`: the x and y of its centre.
    Dot(f32, f32),
}
use Stroke::{Block, Dot, Frame, Line};

pub struct Icon {
    strokes: &'static [Stroke],
    /// What is left of this is in the accent colour.
    accent_to: f32,
    /// And what is right of this.
    accent_from: f32,
}

const fn plain(strokes: &'static [Stroke]) -> Icon {
    Icon {
        strokes,
        accent_to: 0.0,
        accent_from: SIZE,
    }
}

pub const NAVIGATION_PANE: Icon = Icon {
    strokes: &[Frame(0.5, 2.5, 15.5, 13.5, 2.5), Line(6.5, 2.5, 6.5, 13.5)],
    accent_to: 7.0,
    accent_from: SIZE,
};

/// The one on the Details button, too, which draws it itself.
pub const DETAILS_PANE: Icon = Icon {
    strokes: &[
        Frame(0.5, 2.5, 15.5, 13.5, 2.5),
        Line(9.5, 2.5, 9.5, 13.5),
        Line(11.5, 6.5, 13.5, 6.5),
        Line(11.5, 8.5, 13.5, 8.5),
        Line(11.5, 10.5, 13.5, 10.5),
    ],
    accent_to: 0.0,
    accent_from: 9.0,
};

pub const COMPACT: Icon = Icon {
    strokes: &[
        // An arrow down and one up, pointing at each other.
        Line(3.5, 0.5, 3.5, 6.5),
        Line(0.5, 3.5, 3.5, 6.5),
        Line(6.5, 3.5, 3.5, 6.5),
        Line(3.5, 15.5, 3.5, 9.5),
        Line(0.5, 12.5, 3.5, 9.5),
        Line(6.5, 12.5, 3.5, 9.5),
        Line(9.5, 3.5, 15.5, 3.5),
        Line(9.5, 6.5, 15.5, 6.5),
        Line(9.5, 9.5, 15.5, 9.5),
        Line(9.5, 12.5, 15.5, 12.5),
    ],
    accent_to: 7.0,
    accent_from: SIZE,
};

// Four items, with the selected ones filled in.
pub const SELECT_ALL: Icon = Icon {
    strokes: &[
        Block(1.5, 1.5, 6.5, 6.5, 1.5),
        Block(9.5, 1.5, 14.5, 6.5, 1.5),
        Block(1.5, 9.5, 6.5, 14.5, 1.5),
        Block(9.5, 9.5, 14.5, 14.5, 1.5),
    ],
    accent_to: SIZE,
    accent_from: SIZE,
};

pub const SELECT_NONE: Icon = plain(&[
    Frame(1.5, 1.5, 6.5, 6.5, 1.5),
    Frame(9.5, 1.5, 14.5, 6.5, 1.5),
    Frame(1.5, 9.5, 6.5, 14.5, 1.5),
    Frame(9.5, 9.5, 14.5, 14.5, 1.5),
]);

pub const INVERT_SELECTION: Icon = Icon {
    strokes: &[
        Block(1.5, 1.5, 6.5, 6.5, 1.5),
        Frame(9.5, 1.5, 14.5, 6.5, 1.5),
        Frame(1.5, 9.5, 6.5, 14.5, 1.5),
        Block(9.5, 9.5, 14.5, 14.5, 1.5),
    ],
    accent_to: SIZE,
    accent_from: SIZE,
};

/// The start of a path, `:\`, in a frame.
pub const COPY_PATH: Icon = plain(&[
    Frame(0.5, 2.5, 15.5, 13.5, 2.0),
    Line(4.5, 6.0, 4.5, 6.5),
    Line(4.5, 10.0, 4.5, 10.5),
    Line(8.0, 5.0, 11.5, 11.0),
]);

/// A folder.
pub const CURRENT_FOLDER: Icon = plain(&[
    Frame(1.5, 5.5, 14.5, 13.5, 1.5),
    // Its tab.
    Line(1.5, 7.0, 1.5, 4.0),
    Line(1.5, 4.0, 3.0, 2.5),
    Line(3.0, 2.5, 6.0, 2.5),
    Line(6.0, 2.5, 9.0, 5.5),
]);

/// A folder with two others in it, as in a tree.
pub const ALL_SUBFOLDERS: Icon = Icon {
    strokes: &[
        Frame(0.5, 0.5, 6.5, 4.5, 1.0),
        Line(3.5, 4.5, 3.5, 13.5),
        Line(3.5, 7.5, 9.5, 7.5),
        Line(3.5, 13.5, 9.5, 13.5),
        Frame(9.5, 5.5, 15.5, 9.5, 1.0),
        Frame(9.5, 11.5, 15.5, 15.5, 1.0),
    ],
    accent_to: 9.0,
    accent_from: SIZE,
};

/// A page of a calendar.
pub const DATE_MODIFIED: Icon = plain(&[
    Frame(1.5, 2.5, 14.5, 14.5, 1.5),
    Line(1.5, 6.5, 14.5, 6.5),
    Line(4.5, 1.0, 4.5, 4.0),
    Line(11.5, 1.0, 11.5, 4.0),
]);

/// Things of different shapes.
pub const KIND: Icon = plain(&[
    Frame(1.5, 1.5, 6.5, 6.5, 0.5),
    Frame(9.5, 1.5, 14.5, 6.5, 2.5),
    Line(4.0, 9.5, 1.5, 14.5),
    Line(4.0, 9.5, 6.5, 14.5),
    Line(1.5, 14.5, 6.5, 14.5),
    Line(9.5, 9.5, 14.5, 14.5),
    Line(9.5, 14.5, 14.5, 9.5),
]);

/// A ruler.
pub const FILE_SIZE: Icon = plain(&[
    Frame(0.5, 4.5, 15.5, 11.5, 1.5),
    Line(3.5, 4.5, 3.5, 7.5),
    Line(6.5, 4.5, 6.5, 8.5),
    Line(9.5, 4.5, 9.5, 7.5),
    Line(12.5, 4.5, 12.5, 8.5),
]);

/// A page with writing on it.
pub const FILE_CONTENTS: Icon = plain(&[
    Frame(2.5, 1.5, 13.5, 14.5, 1.5),
    Line(5.0, 5.5, 11.0, 5.5),
    Line(5.0, 8.5, 11.0, 8.5),
    Line(5.0, 11.5, 9.0, 11.5),
]);

/// A cog.
pub const SYSTEM_FILES: Icon = plain(&[
    Frame(4.0, 4.0, 12.0, 12.0, 4.0),
    Frame(6.5, 6.5, 9.5, 9.5, 1.5),
    Line(8.0, 1.5, 8.0, 4.0),
    Line(8.0, 12.0, 8.0, 14.5),
    Line(1.5, 8.0, 4.0, 8.0),
    Line(12.0, 8.0, 14.5, 8.0),
    Line(3.4, 3.4, 5.2, 5.2),
    Line(10.8, 10.8, 12.6, 12.6),
    Line(3.4, 12.6, 5.2, 10.8),
    Line(10.8, 5.2, 12.6, 3.4),
]);

/// A list being looked through.
pub const INDEXED_LOCATIONS: Icon = plain(&[
    Line(0.5, 2.5, 13.5, 2.5),
    Line(0.5, 6.5, 5.0, 6.5),
    Line(0.5, 10.5, 5.0, 10.5),
    Frame(7.0, 5.5, 13.0, 11.5, 3.0),
    Line(12.1, 10.6, 15.0, 13.5),
]);

pub fn for_view(view: View) -> Icon {
    match view {
        View::ExtraLargeIcons => plain(&[
            Frame(1.5, 1.5, 14.5, 12.5, 1.5),
            Line(3.5, 14.5, 12.5, 14.5),
        ]),
        View::LargeIcons => plain(&[
            Frame(2.5, 2.5, 13.5, 11.5, 1.5),
            Line(2.5, 13.5, 13.5, 13.5),
        ]),
        View::MediumIcons => plain(&[
            Frame(3.5, 2.5, 12.5, 9.5, 1.5),
            Line(4.5, 11.5, 11.5, 11.5),
            Line(4.5, 13.5, 11.5, 13.5),
        ]),
        View::SmallIcons => plain(&[
            Frame(1.5, 1.5, 6.5, 6.5, 1.5),
            Frame(9.5, 1.5, 14.5, 6.5, 1.5),
            Frame(1.5, 9.5, 6.5, 14.5, 1.5),
            Frame(9.5, 9.5, 14.5, 14.5, 1.5),
        ]),
        View::List => plain(&[
            Line(0.5, 3.5, 6.5, 3.5),
            Line(0.5, 6.5, 6.5, 6.5),
            Line(0.5, 9.5, 6.5, 9.5),
            Line(0.5, 12.5, 6.5, 12.5),
            Line(9.5, 3.5, 15.5, 3.5),
            Line(9.5, 6.5, 15.5, 6.5),
            Line(9.5, 9.5, 15.5, 9.5),
            Line(9.5, 12.5, 15.5, 12.5),
        ]),
        View::Details => plain(&[
            Line(0.5, 3.5, 15.5, 3.5),
            Line(0.5, 6.5, 15.5, 6.5),
            Line(0.5, 9.5, 15.5, 9.5),
            Line(0.5, 12.5, 15.5, 12.5),
        ]),
        View::Tiles => plain(&[
            Frame(0.5, 2.5, 5.5, 6.5, 1.5),
            Frame(0.5, 9.5, 5.5, 13.5, 1.5),
            Line(8.5, 3.5, 15.5, 3.5),
            Line(8.5, 10.5, 15.5, 10.5),
        ]),
        View::Content => plain(&[
            Frame(1.5, 1.5, 5.5, 4.5, 1.0),
            Frame(1.5, 6.5, 5.5, 9.5, 1.0),
            Frame(1.5, 11.5, 5.5, 14.5, 1.0),
            Line(8.5, 2.5, 14.5, 2.5),
            Line(8.5, 7.5, 14.5, 7.5),
            Line(8.5, 12.5, 14.5, 12.5),
        ]),
    }
}

impl Stroke {
    /// How far a point is from the middle of the line.
    fn distance(&self, x: f32, y: f32) -> f32 {
        match *self {
            Line(x1, y1, x2, y2) => {
                let (dx, dy) = (x2 - x1, y2 - y1);
                let along = ((x - x1) * dx + (y - y1) * dy) / (dx * dx + dy * dy);
                let along = along.clamp(0.0, 1.0);
                (x - x1 - along * dx).hypot(y - y1 - along * dy)
            }
            Frame(left, top, right, bottom, radius) => {
                from_frame(x, y, [left, top, right, bottom], radius).abs()
            }
            Block(left, top, right, bottom, radius) => {
                from_frame(x, y, [left, top, right, bottom], radius).max(0.0)
            }
            // Half a unit less than its radius, which `coverage` adds.
            Dot(middle_x, middle_y) => ((x - middle_x).hypot(y - middle_y) - 1.9).max(0.0),
        }
    }
}

/// How far a point is from a frame with round corners: negative inside it.
fn from_frame(x: f32, y: f32, [left, top, right, bottom]: [f32; 4], radius: f32) -> f32 {
    // From the box that the centres of the corners make, which is also negative inside it.
    let dx = (x - (left + right) / 2.0).abs() - ((right - left) / 2.0 - radius);
    let dy = (y - (top + bottom) / 2.0).abs() - ((bottom - top) / 2.0 - radius);
    let outside = dx.max(0.0).hypot(dy.max(0.0));
    outside + dx.max(dy).min(0.0) - radius
}

/// How wide `draw` makes a picture that is `size` pixels tall.
pub fn width(size: usize) -> usize {
    (MARK_SPACE * size as f32 / SIZE).round() as usize + size
}

/// The width of a picture from `draw_mark`, on the scale of `SIZE`.
const MARK_WIDTH: f32 = 12.0;

/// The pixels of a mark alone, as `draw` gives them, for an item without an icon.
pub fn draw_mark(mark: Mark, size: usize, color: u32) -> Vec<u32> {
    let scale = size as f32 / SIZE;
    let width = (MARK_WIDTH * scale).round() as usize;
    let middle = |pixel: usize| (pixel as f32 + 0.5) / scale;
    (0..width * size)
        .map(|i| {
            let (x, y) = (middle(i % width), middle(i / width));
            tinted(coverage(mark.strokes(), x, y, scale), color)
        })
        .collect()
}

/// The pixels of an icon with a mark in front of it, `size` tall, from the top down, as Windows
/// blends them: alpha, red, green and blue from the highest byte, with the colours multiplied by
/// the alpha. The two colours given are Windows `COLORREF`s.
pub fn draw(icon: &Icon, mark: Mark, size: usize, color: u32, accent: u32) -> Vec<u32> {
    let width = width(size);
    let start = width - size;
    let scale = size as f32 / SIZE;
    let middle = |pixel: usize| (pixel as f32 + 0.5) / scale;
    (0..width * size)
        .map(|i| {
            let (pixel, y) = (i % width, middle(i / width));
            if pixel < start {
                return tinted(coverage(mark.strokes(), middle(pixel), y, scale), color);
            }
            let x = middle(pixel - start);
            let accented = x < icon.accent_to || x > icon.accent_from;
            let color = if accented { accent } else { color };
            tinted(coverage(icon.strokes, x, y, scale), color)
        })
        .collect()
}

/// The same without the space for a mark, so as wide as it is tall.
pub fn draw_alone(icon: &Icon, size: usize, color: u32, accent: u32) -> Vec<u32> {
    let width = width(size);
    draw(icon, Mark::None, size, color, accent)
        .chunks(width)
        .flat_map(|row| &row[width - size..])
        .copied()
        .collect()
}

/// How much of the pixel around a point is covered by lines, out of 255: what is within half a
/// unit of the middle of one. `scale` is the size of a unit in pixels.
fn coverage(strokes: &[Stroke], x: f32, y: f32, scale: f32) -> u32 {
    let distances = strokes.iter().map(|stroke| stroke.distance(x, y));
    let nearest = distances.fold(f32::INFINITY, f32::min);
    (((0.5 - nearest) * scale + 0.5).clamp(0.0, 1.0) * 255.0).round() as u32
}

/// A pixel of a colour (red in the lowest byte), covering `alpha` out of 255 of it.
pub fn tinted(alpha: u32, color: u32) -> u32 {
    let part = |shift: u32| ((color >> shift & 0xFF) * alpha + 127) / 255;
    alpha << 24 | part(0) << 16 | part(8) << 8 | part(16)
}

/// A pixel, multiplied by its alpha, as faint as Windows makes those of items that can't be
/// picked.
pub fn faded(pixel: u32) -> u32 {
    let part = |shift: u32| ((pixel >> shift & 0xFF) * 2 / 5) << shift;
    part(24) | part(16) | part(8) | part(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_multiplied_by_their_alpha() {
        assert_eq!(tinted(0, 0x0012_3456), 0);
        assert_eq!(tinted(255, 0x0012_3456), 0xFF56_3412);
        assert_eq!(tinted(128, 0x0000_00FF), 0x8080_0000);
    }

    #[test]
    fn faded_pixels_keep_their_colour() {
        assert_eq!(faded(tinted(0, 0x0012_3456)), 0);
        assert_eq!(faded(tinted(255, 0x006E_6E6E)), 0x662C_2C2C);
        assert_eq!(faded(tinted(255, 0x0000_00FF)), 0x6666_0000);
    }

    #[test]
    fn lines_are_sharp_at_whole_scales() {
        for size in [16, 32] {
            let pixels = draw(&for_view(View::Details), Mark::None, size, 0, 0);
            // Down the middle: four lines, with nothing half covered beside them.
            let x = width(size) - size / 2;
            let column: Vec<u32> = (0..size)
                .map(|y| pixels[y * width(size) + x] >> 24)
                .collect();
            assert!(column.iter().all(|&alpha| alpha == 0 || alpha == 255));
            let covered = column.iter().filter(|&&alpha| alpha == 255).count();
            assert_eq!(covered, 4 * size / 16);
        }
    }

    #[test]
    fn only_the_left_of_the_icon_is_in_the_accent_colour() {
        const RED: u32 = 0x0000_00FF;
        let pixels = draw(&COMPACT, Mark::Dot, 16, 0, RED);
        let at = |x: usize, y: usize| pixels[y * width(16) + x];
        // The mark, the shaft of an arrow, and the first line beside it.
        assert_eq!(at(6, 8), 0xFF00_0000);
        assert_eq!(at(28 + 3, 2), 0xFFFF_0000);
        assert_eq!(at(28 + 12, 3), 0xFF00_0000);
    }

    #[test]
    fn only_the_pane_of_the_details_icon_is_in_the_accent_colour() {
        const RED: u32 = 0x0000_00FF;
        let pixels = draw_alone(&DETAILS_PANE, 16, 0, RED);
        let at = |x: usize, y: usize| pixels[y * 16 + x];
        assert_eq!((at(0, 8), at(8, 2)), (0xFF00_0000, 0xFF00_0000));
        assert_eq!((at(9, 5), at(15, 8)), (0xFFFF_0000, 0xFFFF_0000));
        // Three lines in it, with nothing between them.
        assert_eq!(
            [5, 6, 7, 8, 9, 10, 11].map(|y| at(12, y) >> 24 == 255),
            [false, true, false, true, false, true, false]
        );
    }

    #[test]
    fn selected_items_are_filled_in() {
        let filled = |icon: &Icon| {
            let pixels = draw(icon, Mark::None, 16, 0, 0);
            // The middle of each of the four items.
            [(4, 4), (12, 4), (4, 12), (12, 12)].map(|(x, y)| pixels[y * 44 + 28 + x] >> 24 == 255)
        };
        assert_eq!(filled(&SELECT_ALL), [true; 4]);
        assert_eq!(filled(&SELECT_NONE), [false; 4]);
        assert_eq!(filled(&INVERT_SELECTION), [true, false, false, true]);
    }

    #[test]
    fn marks_alone_are_like_those_beside_icons() {
        let beside = draw(&for_view(View::Tiles), Mark::Tick, 16, 0, 0);
        let alone = draw_mark(Mark::Tick, 16, 0);
        assert!((0..16).all(|y| alone[y * 12..][..12] == beside[y * 44..][..12]));
        assert!(draw_mark(Mark::None, 16, 0).iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn marks_leave_the_icon_alone() {
        let icon = for_view(View::Tiles);
        let without = draw(&icon, Mark::None, 16, 0, 0);
        assert!((0..16).all(|y| without[y * 44..y * 44 + 28].iter().all(|&pixel| pixel == 0)));
        let ticked = draw(&icon, Mark::Tick, 16, 0, 0);
        assert!((0..16).all(|y| without[y * 44 + 28..][..16] == ticked[y * 44 + 28..][..16]));
        assert_ne!(without, ticked);
    }
}

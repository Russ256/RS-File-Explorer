//! What is decided about the window's tabs, without any Windows code: where they are on the strip,
//! where one that is dragged goes, and which is shown after one is closed. `tab_bar.rs` draws them,
//! and `win/app_tabs.rs` has what each tab shows.

use std::path::{Path, PathBuf};

/// Where the tabs are on the strip, in pixels: all equally wide, from the left. They get narrower
/// when there are many, so that none is out of sight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub left: i32,
    pub width: i32,
    pub count: usize,
}

impl Row {
    /// `count` tabs from `left`, in `room` pixels and none wider than `widest`.
    pub fn new(left: i32, room: i32, widest: i32, count: usize) -> Row {
        let width = room / count.max(1) as i32;
        Row {
            left,
            width: width.clamp(1, widest.max(1)),
            count,
        }
    }

    /// Where a tab starts, or what comes after the last.
    pub fn start(&self, index: usize) -> i32 {
        self.left + self.width * index as i32
    }

    pub fn end(&self) -> i32 {
        self.start(self.count)
    }

    pub fn at(&self, x: i32) -> Option<usize> {
        (self.left..self.end())
            .contains(&x)
            .then(|| ((x - self.left) / self.width) as usize)
    }

    /// Where a tab that is dragged goes: the place that its middle is over.
    pub fn place_of(&self, dragged_left: i32) -> usize {
        let middle = dragged_left + self.width / 2;
        let last = self.count.saturating_sub(1);
        ((middle - self.left).max(0) / self.width).min(last as i32) as usize
    }

    /// Where a tab from another window goes, dropped at `x`: before or after the one there.
    pub fn gap_at(&self, x: i32) -> usize {
        let across = x - self.left + self.width / 2;
        (across.max(0) / self.width).min(self.count as i32) as usize
    }
}

/// The tab that is shown once one is closed, by its place after that: the same one or, if that was
/// closed, the one after it, or before it if it was the last.
pub fn active_after_close(active: usize, closed: usize, count: usize) -> usize {
    if closed < active {
        active - 1
    } else {
        active.min(count.saturating_sub(2))
    }
}

/// Where a tab is once one was moved from a place to another.
pub fn place_after_move(tab: usize, from: usize, to: usize) -> usize {
    if tab == from {
        to
    } else if from < tab && tab <= to {
        tab - 1
    } else if to <= tab && tab < from {
        tab + 1
    } else {
        tab
    }
}

/// The tab that Ctrl+1 to 9 goes to: by its place, but 9 is the last one, as in Explorer.
pub fn by_number(number: usize, count: usize) -> Option<usize> {
    match number {
        9 => count.checked_sub(1),
        _ => (1..=count).contains(&number).then(|| number - 1),
    }
}

/// The tab after or before one, going round.
pub fn beside(tab: usize, count: usize, back: bool) -> usize {
    let step = if back { count - 1 } else { 1 };
    (tab + step) % count
}

/// A tab as it is sent to another window: its folder, and those to go back and forward to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sent {
    pub path: PathBuf,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
}

impl Sent {
    /// One line for each folder, which starts with what it is for.
    pub fn to_text(&self) -> String {
        let line = |kind: char, path: &Path| format!("{kind}{}\n", path.to_string_lossy());
        let mut text = line('=', &self.path);
        text.extend(self.back.iter().map(|path| line('<', path)));
        text.extend(self.forward.iter().map(|path| line('>', path)));
        text
    }

    pub fn from_text(text: &str) -> Option<Sent> {
        let mut sent = Sent::default();
        let mut lines = text.lines();
        sent.path = lines.next()?.strip_prefix('=')?.into();
        for line in lines {
            match line.split_at_checked(1)? {
                ("<", path) => sent.back.push(path.into()),
                (">", path) => sent.forward.push(path.into()),
                _ => return None,
            }
        }
        Some(sent)
    }
}

/// The argument that says where a new window's first tab goes, for one that was dragged out.
const AT: &str = "--at=";

pub fn place_arg((x, y): (i32, i32)) -> String {
    format!("{AT}{x},{y}")
}

pub fn read_place_arg(arg: &str) -> Option<(i32, i32)> {
    let (x, y) = arg.strip_prefix(AT)?.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// How much of a pixel is inside a rounded corner, out of 255. `right` and `down` are how far it is
/// from the outer corner.
pub fn corner_coverage(right: i32, down: i32, radius: i32) -> u32 {
    if right >= radius || down >= radius {
        return 255;
    }
    let from_centre = |distance: i32| radius as f32 - distance as f32 - 0.5;
    let away = from_centre(right).hypot(from_centre(down));
    ((radius as f32 - away + 0.5).clamp(0.0, 1.0) * 255.0) as u32
}

/// The title of a window, which the taskbar shows too, whose tab in front has this name and that has
/// so many `others`. In the words of Explorer.
pub fn window_title(name: &str, others: usize) -> String {
    match others {
        0 => format!("{name} - RS File Explorer"),
        1 => format!("{name} and 1 more tab - RS File Explorer"),
        _ => format!("{name} and {others} more tabs - RS File Explorer"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_get_narrower_to_stay_in_sight() {
        let few = Row::new(8, 1000, 240, 3);
        assert_eq!((few.width, few.start(2), few.end()), (240, 488, 728));
        let many = Row::new(8, 1000, 240, 10);
        assert_eq!((many.width, many.end()), (100, 1008));
        assert_eq!(Row::new(8, 10, 240, 50).width, 1);
        assert_eq!(Row::new(8, -5, 240, 1).width, 1);
    }

    #[test]
    fn a_click_finds_its_tab() {
        let row = Row::new(8, 1000, 100, 3);
        let found = [7, 8, 107, 108, 307, 308].map(|x| row.at(x));
        assert_eq!(found, [None, Some(0), Some(0), Some(1), Some(2), None]);
    }

    #[test]
    fn a_dragged_tab_changes_places_halfway() {
        let row = Row::new(8, 1000, 100, 3);
        assert_eq!(
            [8, 57, 58, 157, 158].map(|x| row.place_of(x)),
            [0, 0, 1, 1, 2]
        );
        assert_eq!([-500, 5000].map(|x| row.place_of(x)), [0, 2]);
        // One from another window goes between two.
        assert_eq!(
            [0, 57, 58, 158, 900].map(|x| row.gap_at(x)),
            [0, 0, 1, 2, 3]
        );
    }

    #[test]
    fn closing_a_tab_shows_the_next() {
        assert_eq!(active_after_close(1, 1, 4), 1);
        // The last one has none after it.
        assert_eq!(active_after_close(3, 3, 4), 2);
        assert_eq!(active_after_close(2, 0, 4), 1);
        assert_eq!(active_after_close(1, 3, 4), 1);
        assert_eq!(active_after_close(0, 0, 2), 0);
    }

    #[test]
    fn moving_a_tab_shifts_those_between() {
        // As it goes for the tabs themselves.
        for (from, to) in [(0, 2), (3, 1), (2, 2), (0, 3)] {
            let mut tabs = vec![0, 1, 2, 3];
            let moved = tabs.remove(from);
            tabs.insert(to, moved);
            for tab in 0..4 {
                assert_eq!(tabs[place_after_move(tab, from, to)], tab);
            }
        }
    }

    #[test]
    fn numbers_and_tab_go_to_tabs() {
        assert_eq!(
            [1, 3, 4, 9].map(|n| by_number(n, 3)),
            [Some(0), Some(2), None, Some(2)]
        );
        assert_eq!((beside(2, 3, false), beside(0, 3, true)), (0, 2));
        assert_eq!((beside(0, 1, false), beside(0, 1, true)), (0, 0));
    }

    #[test]
    fn a_tab_comes_through_to_another_window() {
        let sent = Sent {
            // This PC, whose path is empty, is among them.
            path: "C:\\My <files>".into(),
            back: vec!["".into(), "\\\\NAS\\Films".into()],
            forward: vec!["shell:Home".into()],
        };
        assert_eq!(Sent::from_text(&sent.to_text()), Some(sent));
        let this_pc = Sent::default();
        assert_eq!(Sent::from_text(&this_pc.to_text()), Some(this_pc));
        for wrong in ["", "C:\\", "=C:\\\nD:\\", "=C:\\\n\n"] {
            assert_eq!(Sent::from_text(wrong), None);
        }
    }

    #[test]
    fn a_new_window_is_told_its_place() {
        assert_eq!(read_place_arg(&place_arg((-20, 300))), Some((-20, 300)));
        for wrong in ["", "--at=", "--at=1", "--at=1,x", "C:\\1,2"] {
            assert_eq!(read_place_arg(wrong), None);
        }
    }

    #[test]
    fn corners_are_round_and_the_rest_is_full() {
        assert_eq!(corner_coverage(0, 0, 8), 0);
        assert_eq!(corner_coverage(8, 0, 8), 255);
        assert_eq!(corner_coverage(7, 7, 8), 255);
        // The edge of the circle is in between.
        assert!((1..255).contains(&corner_coverage(2, 2, 8)));
        assert_eq!(corner_coverage(1, 4, 8), corner_coverage(4, 1, 8));
    }

    #[test]
    fn a_window_says_how_many_more_tabs_it_has() {
        assert_eq!(window_title("Alpha", 0), "Alpha - RS File Explorer");
        assert_eq!(
            window_title("Alpha", 1),
            "Alpha and 1 more tab - RS File Explorer"
        );
        assert_eq!(
            window_title("Alpha", 3),
            "Alpha and 3 more tabs - RS File Explorer"
        );
    }
}

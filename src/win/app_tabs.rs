//! The window's tabs. There is one navigation pane and one contents pane, which show the tab in
//! front. Of the others the window only keeps what is needed to show them again (`Kept`), so they
//! use next to no memory. Their folders are read again when they are gone back to.
//!
//! Also the window's frame: the tabs are in the title bar, so the window draws that itself, but for
//! the three buttons, which Windows still draws there.

use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_BUTTON_BOUNDS, DWMWA_CAPTION_COLOR, DwmDefWindowProc,
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

use super::*;
use crate::tab_bar::{self, Event, Label};
use crate::tabs::{self, Sent};

/// Says that what another window sent is a tab.
const SENT_TAB: usize = 0x5253_5442;
/// Whether a window is kept off the screen. windows-sys doesn't have it.
const DWMWA_CLOAKED: u32 = 14;
/// How long that window may take to answer, in ms.
const LONGEST_SENDING: u32 = 2000;

// The commands of a tab's menu.
const CLOSE: usize = 1;
const CLOSE_OTHERS: usize = 2;
const CLOSE_AFTER: usize = 3;
const DUPLICATE: usize = 4;

pub struct Tab {
    label: Label,
    /// None for the one that is shown.
    kept: Option<Box<Kept>>,
}

/// What a tab goes back to when it is shown again.
struct Kept {
    path: PathBuf,
    back: Vec<Place>,
    forward: Vec<Place>,
    /// For each `Page`.
    looks: [Look; 5],
    search: Option<KeptSearch>,
    filters: Filters,
    /// The labels of the groups that are collapsed.
    collapsed: Vec<String>,
    /// Items, by their names.
    selected: Vec<String>,
    focused: Option<String>,
    top: Option<String>,
    home_scroll: i32,
    favourites: bool,
    /// The folder was opened from its Quick access link, and isn't selected under This PC.
    from_link: bool,
}

struct KeptSearch {
    search: Search,
    found: Vec<Entry>,
    /// The folders in which something was changed since.
    changed: Vec<PathBuf>,
}

impl Tab {
    pub fn first() -> Tab {
        Tab {
            label: Label {
                title: String::new(),
                icon: 0,
            },
            kept: None,
        }
    }
}

impl Kept {
    fn new(path: PathBuf, looks: [Look; 5]) -> Kept {
        Kept {
            path,
            back: Vec::new(),
            forward: Vec::new(),
            looks,
            search: None,
            filters: Filters::default(),
            collapsed: Vec::new(),
            selected: Vec::new(),
            focused: None,
            top: None,
            home_scroll: 0,
            favourites: false,
            from_link: false,
        }
    }
}

impl App {
    // ---- Tabs ----

    pub fn tab_bar_style(fonts: Fonts, scale: f32) -> tab_bar::Style {
        tab_bar::Style {
            scale,
            text: fonts.text,
            cross: fonts.group_arrow,
            plus: fonts.crumb_arrow,
        }
    }

    pub(super) fn tab_event(&self, event: Event) {
        match event {
            Event::Pick(tab) => self.pick_tab(tab),
            Event::Close(tab) => self.close_tab(tab),
            Event::New => self.new_tab(),
            Event::Menu(tab, place) => self.tab_menu(tab, place),
            Event::Move { from, to } => self.move_tab(from, to),
            Event::MoveWindow => self.move_window(),
            Event::TakeOut(tab, place) => self.take_out(tab, place),
        }
    }

    fn show_tabs(&self) {
        let labels = self.tabs.borrow().iter().map(|t| t.label.clone()).collect();
        self.tab_bar.show(labels, self.active_tab.get());
        self.name_window();
    }

    /// Gives the window, and so its button on the taskbar, the name of the tab in front and how
    /// many more there are.
    fn name_window(&self) {
        let title = {
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.get(self.active_tab.get()) else {
                return;
            };
            tabs::window_title(&tab.label.title, tabs.len() - 1)
        };
        let title = wide(&title);
        unsafe { SetWindowTextW(self.main, title.as_ptr()) };
    }

    /// Gives the tab that is shown the name and the icon of where it is.
    pub(super) fn name_tab(&self, title: &str) {
        let icon = self.place_icon(&self.current.borrow());
        let title = title.to_owned();
        if let Some(tab) = self.tabs.borrow_mut().get_mut(self.active_tab.get()) {
            tab.label = Label { title, icon };
        }
        self.show_tabs();
    }

    /// The icon of a place, in the system image list: the one it has in the navigation pane.
    fn place_icon(&self, path: &Path) -> i32 {
        let cloud = {
            let clouds = self.clouds.borrow();
            let cloud = clouds.iter().find(|c| recycle::same_path(&c.path, path));
            cloud.map(|cloud| cloud.icon)
        };
        let own = if cloud.is_some() {
            cloud
        } else if fs_model::is_home(path) {
            home_icon()
        } else if path.as_os_str().is_empty() {
            stock_icon(SIID_DESKTOPPC)
        } else if fs_model::is_network_root(path) {
            stock_icon(SIID_MYNETWORK)
        } else if fs_model::is_server(path) {
            stock_icon(SIID_SERVER)
        } else if fs_model::linux_path(path).is_some_and(|(_, names)| names.len() < 2) {
            // Linux itself, or a distribution.
            Some(self.distribution_icon())
        } else if fs_model::is_drive_root(&path.to_string_lossy()) {
            let icon = shell_info(&wide_path(path), 0, 0).iIcon;
            Some(icon).filter(|&icon| icon > 0)
        } else if fs_model::network_path(path).is_some() || fs_model::linux_path(path).is_some() {
            // Asking could take long.
            None
        } else {
            own_folder_icon(path, cloud::attributes(path))
        };
        own.unwrap_or(self.folder_icon)
    }

    /// How each kind of place looks now in this tab.
    fn all_looks(&self) -> [Look; 5] {
        let mut looks = std::array::from_fn(|page| self.looks[page].get());
        looks[self.page_kind.get() as usize] = Look {
            view: self.view.get(),
            sort: self.sort.get(),
            group_by: self.group_by.get(),
        };
        looks
    }

    /// Takes down how the contents pane is, for another tab to be shown in it.
    fn put_away(&self) -> Kept {
        let next = |from: isize, flags: u32| {
            send(self.list, LVM_GETNEXTITEM, from as usize, flags as isize)
        };
        let looks = self.all_looks();
        let entries = self.entries.borrow().clone();
        let name = |index: isize| {
            let index = usize::try_from(index).ok()?;
            entries.get(index).map(|entry| entry.name.clone())
        };
        let mut selected = Vec::new();
        let mut index = next(-1, LVNI_SELECTED);
        while index >= 0 {
            selected.extend(name(index));
            index = next(index, LVNI_SELECTED);
        }
        let focused = name(next(-1, LVNI_FOCUSED));
        let top = match entries.len() {
            0 => 0,
            count => self.first_in_sight(count),
        };
        let kept = Kept {
            path: self.current.borrow().clone(),
            back: self.back.take(),
            forward: self.forward.take(),
            looks,
            search: None,
            filters: self.filters.borrow().clone(),
            collapsed: self.groups.collapsed(),
            selected,
            focused,
            top: (top > 0).then(|| name(top as isize)).flatten(),
            home_scroll: self.home_scroll.get(),
            favourites: self.favourites_picked.get(),
            from_link: matches!(self.target_of(self.caret()), Some(Target::Quick(_))),
        };
        // Its results are kept, and it goes on if it hasn't finished.
        let mut found = entries;
        found.append(&mut self.filtered_out.borrow_mut());
        let search = self.end_search().map(|search| KeptSearch {
            search,
            found,
            changed: Vec::new(),
        });
        Kept { search, ..kept }
    }

    /// Shows what a tab had, as it was then.
    fn bring_back(&self, kept: Kept) {
        let moving = self.moving_through_history.replace(true);
        *self.back.borrow_mut() = kept.back;
        *self.forward.borrow_mut() = kept.forward;
        self.favourites_picked.set(kept.favourites);
        self.select_folder_quietly(&kept.path, kept.from_link);
        self.show_folder(kept.path.clone());
        if fs_model::holds_files(&kept.path)
            && std::fs::metadata(&kept.path)
                .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        {
            self.leave_missing_folder(&kept.path);
        }

        let searches = kept.search.is_some();
        if let Some(KeptSearch {
            search,
            found,
            changed,
        }) = kept.search
        {
            if self.showing_drives() || self.showing_network() {
                self.save_column_widths();
                self.set_page(Page::Folder);
                self.take_look(None);
            }
            unsafe { SetWindowTextW(self.search_box, wide(&search.query.text).as_ptr()) };
            let running = search.running.is_some();
            self.set_search(Some(search));
            self.address_error.borrow_mut().clear();
            self.show_entries(found, false);
            self.refresh_results(&changed);
            self.invalidate_address();
            self.update_title();
            if running {
                unsafe { SetTimer(self.main, TIMER_SEARCH, 100, None) };
            }
        }
        self.wear(kept.looks, searches);
        if !kept.filters.is_empty() {
            *self.filters.borrow_mut() = kept.filters;
            self.apply_filters();
        }
        self.groups.collapse(&kept.collapsed);
        self.select_again(&kept.selected, kept.focused.as_deref(), kept.top.as_deref());
        if self.at_home() {
            self.scroll_home(kept.home_scroll);
        }
        self.moving_through_history.set(moving);
        self.update_buttons();
        self.update_status();
    }

    /// Selects a folder in the navigation pane, without showing it. If it was opened from its link,
    /// `select_quick_link` selects that when the folder is shown.
    fn select_folder_quietly(&self, path: &Path, from_link: bool) {
        let quiet = self.quiet_select.replace(true);
        if from_link || fs_model::is_home(path) {
            self.select_item(0);
        } else if self.goes_in_panel(path) {
            self.select_in_panel(path);
        } else {
            let (item, _) = self.open_tree_to(path);
            self.select_tree_item(item);
        }
        self.quiet_select.set(quiet);
    }

    /// Gives the contents pane the looks that a tab had. What each folder has saved comes first,
    /// as it can have been changed since, but not for the results of a search.
    fn wear(&self, looks: [Look; 5], searches: bool) {
        for (kept, look) in self.looks.iter().zip(looks) {
            kept.set(look);
        }
        let look = looks[self.page_kind.get() as usize];
        let now = self.all_looks()[self.page_kind.get() as usize];
        if look == now || self.at_home() || self.look.get().is_some() && !searches {
            return;
        }
        self.keep_place(|| {
            self.view.set(look.view);
            self.sort.set(look.sort);
            self.group_by.set(look.group_by);
            self.pictures.clear();
            self.show_view();
        });
        self.order_changed();
    }

    /// Selects items by their names, and scrolls so that the one that was at the top is again.
    fn select_again(&self, selected: &[String], focused: Option<&str>, top: Option<&str>) {
        let place = |name: Option<&str>| {
            let entries = self.entries.borrow();
            entries.iter().position(|entry| Some(&*entry.name) == name)
        };
        if let Some(focused) = place(focused) {
            self.select_only(focused);
            self.mark_selected(focused, false);
            send(self.list, LVM_SETSELECTIONMARK, 0, focused as isize);
        }
        if !selected.is_empty() {
            let selected: HashSet<&str> = selected.iter().map(String::as_str).collect();
            let places: Vec<usize> = {
                let entries = self.entries.borrow();
                let named = |entry: &Entry| selected.contains(&*entry.name);
                (0..entries.len()).filter(|&i| named(&entries[i])).collect()
            };
            for index in places {
                self.mark_selected(index, true);
            }
        }
        if let Some(top) = place(top).filter(|&top| !self.at_home() && !self.groups.is_hidden(top))
        {
            // Scrolling back up to it from the end leaves it at the top.
            self.groups.ensure_visible(self.entries.borrow().len() - 1);
            self.groups.ensure_visible(top);
        }
    }

    /// Shows another tab.
    pub(super) fn pick_tab(&self, tab: usize) {
        let active = self.active_tab.get();
        if tab == active || tab >= self.tabs.borrow().len() || self.switching.replace(true) {
            return;
        }
        // Also finishes a name or path being typed.
        self.close_filter();
        unsafe { SetFocus(self.list) };
        let away = self.put_away();
        let kept = {
            let mut tabs = self.tabs.borrow_mut();
            tabs[active].kept = Some(Box::new(away));
            tabs[tab].kept.take()
        };
        self.active_tab.set(tab);
        self.show_tabs();
        if let Some(kept) = kept {
            self.bring_back(*kept);
        }
        self.switching.set(false);
    }

    /// Adds a tab without showing it. Returns its place.
    fn add_tab(&self, kept: Kept, at: usize) -> usize {
        let label = Label {
            title: self.title_of_place(&kept.path, &place_name(&kept.path)),
            icon: self.place_icon(&kept.path),
        };
        let at = {
            let mut tabs = self.tabs.borrow_mut();
            let at = at.min(tabs.len());
            let kept = Some(Box::new(kept));
            tabs.insert(at, Tab { label, kept });
            at
        };
        if at <= self.active_tab.get() {
            self.active_tab.set(self.active_tab.get() + 1);
        }
        self.show_tabs();
        at
    }

    /// Ctrl+T and the plus: a tab at the place where the app opens.
    pub(super) fn new_tab(&self) {
        let start = if self.options.get().start_at_home {
            fs_model::HOME
        } else {
            ""
        };
        let end = self.tabs.borrow().len();
        let tab = self.add_tab(Kept::new(start.into(), self.all_looks()), end);
        self.pick_tab(tab);
    }

    /// Opens a folder in a new tab after the others, which as in Explorer stays behind this one.
    pub(super) fn open_in_new_tab(&self, target: Target) {
        if let Some(path) = self.place_of(target).filter(|path| self.can_open(path)) {
            self.open_tab_at(path);
        }
    }

    pub(super) fn open_tab_at(&self, path: PathBuf) {
        let end = self.tabs.borrow().len();
        self.add_tab(Kept::new(path, self.all_looks()), end);
    }

    pub(super) fn close_tab(&self, tab: usize) {
        let count = self.tabs.borrow().len();
        if tab >= count {
            return;
        }
        if count == 1 {
            unsafe { PostMessageW(self.main, WM_CLOSE, 0, 0) };
            return;
        }
        let active = self.active_tab.get();
        let next = tabs::active_after_close(active, tab, count);
        if tab == active {
            self.pick_tab(if next < tab { next } else { next + 1 });
            if self.active_tab.get() == tab {
                // It is still busy being shown.
                return;
            }
        }
        // A search that it has is stopped.
        let closed = self.tabs.borrow_mut().remove(tab);
        drop(closed);
        self.active_tab.set(next);
        self.show_tabs();
    }

    fn move_tab(&self, from: usize, to: usize) {
        {
            let mut tabs = self.tabs.borrow_mut();
            if from.max(to) >= tabs.len() {
                return;
            }
            let tab = tabs.remove(from);
            tabs.insert(to, tab);
        }
        let active = tabs::place_after_move(self.active_tab.get(), from, to);
        self.active_tab.set(active);
        self.show_tabs();
    }

    fn duplicate_tab(&self, tab: usize) {
        let looks = self.all_looks();
        let kept = {
            let tabs = self.tabs.borrow();
            match tabs.get(tab).and_then(|tab| tab.kept.as_deref()) {
                Some(kept) => Kept {
                    back: kept.back.clone(),
                    forward: kept.forward.clone(),
                    ..Kept::new(kept.path.clone(), kept.looks)
                },
                None => Kept {
                    back: self.back.borrow().clone(),
                    forward: self.forward.borrow().clone(),
                    ..Kept::new(self.current.borrow().clone(), looks)
                },
            }
        };
        let added = self.add_tab(kept, tab + 1);
        self.pick_tab(added);
    }

    fn tab_menu(&self, tab: usize, place: POINT) {
        let count = self.tabs.borrow().len();
        let able = |can: bool| MF_STRING | if can { MF_ENABLED } else { MF_GRAYED };
        let picked = unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, CLOSE, w!("&Close tab\tCtrl+W"));
            AppendMenuW(menu, able(count > 1), CLOSE_OTHERS, w!("Close &other tabs"));
            let after = able(tab + 1 < count);
            AppendMenuW(menu, after, CLOSE_AFTER, w!("Close tabs to the &right"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, DUPLICATE, w!("&Duplicate tab"));
            let how = TPM_RETURNCMD | TPM_RIGHTBUTTON;
            let picked = TrackPopupMenu(menu, how, place.x, place.y, 0, self.main, null());
            DestroyMenu(menu);
            picked as usize
        };
        match picked {
            CLOSE => self.close_tab(tab),
            CLOSE_OTHERS | CLOSE_AFTER => {
                // So that none of the others is shown on the way.
                if picked == CLOSE_OTHERS || self.active_tab.get() > tab {
                    self.pick_tab(tab);
                }
                let first = if picked == CLOSE_OTHERS { 0 } else { tab + 1 };
                for other in (first..count).rev().filter(|&other| other != tab) {
                    self.close_tab(other);
                }
            }
            DUPLICATE => self.duplicate_tab(tab),
            _ => {}
        }
    }

    /// Explorer's keys for tabs. Returns whether it was one.
    pub(super) fn tab_key(&self, key: u16, shift: bool) -> bool {
        let count = self.tabs.borrow().len();
        let active = self.active_tab.get();
        match key {
            VK_TAB => self.pick_tab(tabs::beside(active, count, shift)),
            _ if shift => return false,
            // T and W
            0x54 => self.new_tab(),
            0x57 | VK_F4 => self.close_tab(active),
            0x31..=0x39 => {
                if let Some(tab) = tabs::by_number(usize::from(key - 0x30), count) {
                    self.pick_tab(tab);
                }
            }
            _ => return false,
        }
        true
    }

    /// The middle mouse button on a folder opens it in a new tab. Returns whether it was on one.
    pub(super) fn middle_click(&self, window: HWND, at: POINT) -> bool {
        let target = if window == self.tree {
            let mut place = at;
            unsafe { ClientToScreen(self.tree, &mut place) };
            self.target_of(self.tree_item_at(self.tree, place))
        } else if window == self.list || window == self.tiles {
            let mut hit: LVHITTESTINFO = unsafe { std::mem::zeroed() };
            hit.pt = at;
            let index = send(window, LVM_HITTEST, 0, &raw mut hit as isize) as i32;
            (index >= 0 && hit.flags & LVHT_ONITEM != 0).then(|| match window == self.list {
                true => Target::Item(index),
                false => Target::Quick(index as usize),
            })
        } else if window == self.main
            && !self.editing_address.get()
            && let Some(CrumbPart::Folder(index)) = self.crumb_at(at.x, at.y)
        {
            let path = self.crumbs.borrow().get(index).map(|c| c.path.clone());
            if let Some(path) = path {
                self.open_tab_at(path);
            }
            return true;
        } else {
            None
        };
        let found = target.is_some();
        if let Some(target) = target {
            self.open_in_new_tab(target);
        }
        found
    }

    // ---- Files dragged onto a tab ----

    /// The folder that files dropped on a tab go to. None if they can't be put there.
    pub(super) fn tab_folder(&self, tab: usize) -> Option<PathBuf> {
        let folder = {
            let tabs = self.tabs.borrow();
            match tabs.get(tab)?.kept.as_deref() {
                Some(kept) => kept.search.is_none().then(|| kept.path.clone()),
                None => (!self.gathered()).then(|| self.current.borrow().clone()),
            }
        };
        folder.filter(|folder| fs_model::holds_files(folder))
    }

    /// Files are dragged over the tabs: one that they rest on for a moment is shown, so that they
    /// can be dropped on something in it.
    pub(super) fn drag_over_tabs(&self, point: POINT) {
        let tab = self.tab_bar.tab_at(point);
        // Not the number of any item in the tree, for which this is too.
        let mark = tab.map_or(0, |tab| -1 - tab as isize);
        let (hovered, since) = self.drop_hover.get();
        if mark != hovered {
            self.drop_hover.set((mark, Some(Instant::now())));
        } else if let (Some(tab), Some(since)) = (tab, since)
            && since.elapsed() >= Duration::from_secs(1)
        {
            self.drop_hover.set((mark, None));
            self.drop_image.show(false);
            self.pick_tab(tab);
            let how = RDW_UPDATENOW | RDW_ALLCHILDREN;
            unsafe { RedrawWindow(self.main, null(), null_mut(), how) };
            self.drop_image.show(true);
        }
    }

    // ---- What happens to the folders of the tabs behind ----

    /// A folder was renamed or moved: tabs that are in it, or go back to it, follow.
    pub(super) fn tabs_moved(&self, from: &Path, to: &Path) {
        let follow = |path: &mut PathBuf| {
            if let Some(moved) = fs_model::moved_path(path, from, to) {
                *path = moved;
                return true;
            }
            false
        };
        let mut renamed = Vec::new();
        for (index, tab) in self.tabs.borrow_mut().iter_mut().enumerate() {
            let Some(kept) = tab.kept.as_deref_mut() else {
                continue;
            };
            for place in kept.back.iter_mut().chain(&mut kept.forward) {
                follow(&mut place.path);
            }
            if follow(&mut kept.path) && kept.search.is_none() {
                renamed.push((index, kept.path.clone()));
            }
            if let Some(KeptSearch { search, found, .. }) = &mut kept.search {
                for entry in found.iter_mut().chain(&mut search.gone) {
                    if let Some(path) = fs_model::moved_path(Path::new(&entry.name), from, to) {
                        entry.name = path.to_string_lossy().into_owned();
                    }
                }
            }
        }
        for (index, path) in &renamed {
            let title = self.title_of_place(path, &place_name(path));
            if let Some(tab) = self.tabs.borrow_mut().get_mut(*index) {
                tab.label.title = title;
            }
        }
        if !renamed.is_empty() {
            self.show_tabs();
        }
    }

    /// Something was added, changed or taken away in some folders. The results of searches in the
    /// tabs behind are looked at again there when they are shown. Folders are read again anyway.
    pub(super) fn tabs_changed(&self, folders: &[PathBuf]) {
        for tab in self.tabs.borrow_mut().iter_mut() {
            let kept = tab.kept.as_deref_mut();
            if let Some(search) = kept.and_then(|kept| kept.search.as_mut()) {
                for folder in folders {
                    if !search.changed.contains(folder) {
                        search.changed.push(folder.clone());
                    }
                }
            }
        }
    }

    // ---- Tabs that go from window to window ----

    /// The only tab is dragged: moves the window, as its title bar would. If it is let go over the
    /// tabs of another window, the tab goes there.
    fn move_window(&self) {
        let mut place = POINT::default();
        unsafe {
            GetCursorPos(&mut place);
            let at = (place.y << 16 | place.x & 0xFFFF) as isize;
            SendMessageW(self.main, WM_NCLBUTTONDOWN, HTCAPTION as usize, at);
            // The window has been moved now, unless that was cancelled.
            if GetKeyState(VK_ESCAPE as i32) < 0 {
                return;
            }
            GetCursorPos(&mut place);
        }
        if self.send_tab(0, place) {
            unsafe { PostMessageW(self.main, WM_CLOSE, 0, 0) };
        }
    }

    /// A tab was dropped outside the strip: it goes to the window whose tabs are there, or gets one
    /// of its own.
    fn take_out(&self, tab: usize, place: POINT) {
        if self.send_tab(tab, place) {
            self.close_tab(tab);
            return;
        }
        let Some(path) = self.path_of_tab(tab) else {
            return;
        };
        if self.start_window(&path, Some(place)) {
            self.close_tab(tab);
        }
    }

    fn path_of_tab(&self, tab: usize) -> Option<PathBuf> {
        let tabs = self.tabs.borrow();
        let kept = tabs.get(tab)?.kept.as_deref();
        Some(kept.map_or_else(|| self.current.borrow().clone(), |kept| kept.path.clone()))
    }

    /// Gives a tab to another window of the app, if the tabs of one are at `place`. Returns whether
    /// that took it.
    fn send_tab(&self, tab: usize, place: POINT) -> bool {
        let Some(window) = self.window_under(place) else {
            return false;
        };
        let paths = |places: &[Place]| places.iter().map(|place| place.path.clone()).collect();
        let sent = {
            let tabs = self.tabs.borrow();
            match tabs.get(tab).and_then(|tab| tab.kept.as_deref()) {
                Some(kept) => Sent {
                    path: kept.path.clone(),
                    back: paths(&kept.back),
                    forward: paths(&kept.forward),
                },
                None => Sent {
                    path: self.current.borrow().clone(),
                    back: paths(&self.back.borrow()),
                    forward: paths(&self.forward.borrow()),
                },
            }
        };
        let text = sent.to_text();
        let data = COPYDATASTRUCT {
            dwData: SENT_TAB,
            cbData: text.len() as u32,
            lpData: text.as_ptr() as *mut _,
        };
        let mut took = 0;
        unsafe {
            SendMessageTimeoutW(
                window,
                WM_COPYDATA,
                self.main as usize,
                &raw const data as isize,
                SMTO_ABORTIFHUNG,
                LONGEST_SENDING,
                &mut took,
            );
            if took != 0 {
                SetForegroundWindow(window);
            }
        }
        took != 0
    }

    /// The window at a place on the screen, not counting this one, if it is one of the app's.
    fn window_under(&self, place: POINT) -> Option<HWND> {
        unsafe {
            let mut window = GetTopWindow(null_mut());
            while !window.is_null() {
                let mut rect = RECT::default();
                GetWindowRect(window, &mut rect);
                let see_through = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT;
                let mut cloaked = 0u32;
                let to = (&raw mut cloaked).cast();
                // Such as one on another virtual desktop.
                DwmGetWindowAttribute(window, DWMWA_CLOAKED, to, 4);
                if window != self.main
                    && IsWindowVisible(window) != 0
                    && IsIconic(window) == 0
                    && see_through == 0
                    && cloaked == 0
                    && PtInRect(&rect, place) != 0
                {
                    let mut class = [0u16; 64];
                    GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
                    return (from_wide(&class) == WINDOW_CLASS).then_some(window);
                }
                window = GetWindow(window, GW_HWNDNEXT);
            }
        }
        None
    }

    /// Another window sent a tab, which was dropped where the mouse is. It is only taken down here,
    /// as that window waits, and shown once `WM_TAB_SENT` comes. Returns whether it is taken.
    pub(super) fn take_tab(&self, data: &COPYDATASTRUCT) -> bool {
        if data.dwData != SENT_TAB || data.lpData.is_null() {
            return false;
        }
        // Not while a dialog, menu or drag is open here.
        if unsafe { IsWindowEnabled(self.main) } == 0
            || self.items_in_use()
            || self.switching.get()
            || self.classic_menu_open.get()
        {
            return false;
        }
        let mut place = POINT::default();
        unsafe { GetCursorPos(&mut place) };
        let bytes =
            unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
        let sent = std::str::from_utf8(bytes).ok().and_then(Sent::from_text);
        let (Some(at), Some(sent)) = (self.tab_bar.gap_at(place), sent) else {
            return false;
        };
        self.sent_tabs.borrow_mut().push((sent, at));
        unsafe { PostMessageW(self.main, WM_TAB_SENT, 0, 0) };
        true
    }

    pub(super) fn show_sent_tabs(&self) {
        let place = |path| Place { path, search: None };
        for (sent, at) in self.sent_tabs.take() {
            let kept = Kept {
                back: sent.back.into_iter().map(place).collect(),
                forward: sent.forward.into_iter().map(place).collect(),
                ..Kept::new(sent.path, self.all_looks())
            };
            let tab = self.add_tab(kept, at);
            self.pick_tab(tab);
        }
    }

    // ---- The window's frame ----

    /// How far down the strip with the tabs goes. All else in the window is under it.
    pub(super) fn strip_height(&self) -> i32 {
        hidden_edge(self.main) + self.px(tab_bar::HEIGHT)
    }

    /// Puts the tabs beside the buttons that Windows draws.
    pub(super) fn place_tabs(&self, width: i32) {
        let mut buttons = RECT::default();
        let size = size_of::<RECT>() as u32;
        let to = (&raw mut buttons).cast();
        let which = DWMWA_CAPTION_BUTTON_BOUNDS as u32;
        let found = unsafe { DwmGetWindowAttribute(self.main, which, to, size) } >= 0;
        // From the window's edge, which is outside the part that it draws itself.
        let mut corner = POINT::default();
        let mut window = RECT::default();
        unsafe {
            ClientToScreen(self.main, &mut corner);
            GetWindowRect(self.main, &mut window);
        }
        let end = if found && buttons.right > buttons.left {
            buttons.left - (corner.x - window.left)
        } else {
            width - 3 * self.px(46.0)
        };
        let end = end.clamp(0, width);
        // The frame depends on whether the window is maximized.
        extend_frame(self.main, self.scale.get());
        let (top, height) = (hidden_edge(self.main), self.px(tab_bar::HEIGHT));
        unsafe { MoveWindow(self.tab_bar.window, 0, top, end, height, 1) };
    }

    /// Leaves the part of the strip where Windows' buttons are to Windows, which takes black for
    /// see-through there.
    pub(super) fn paint_strip(&self, dc: HDC, width: i32) {
        let strip = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: self.strip_height(),
        };
        unsafe { FillRect(dc, &strip, GetStockObject(BLACK_BRUSH)) };
    }
}

/// The name of a place, as its tab, the title bar and the search box have it.
pub fn place_name(path: &Path) -> String {
    if fs_model::is_home(path) {
        "Home".to_owned()
    } else if path.as_os_str().is_empty() {
        "This PC".to_owned()
    } else {
        display_name(path)
    }
}

/// Has Windows draw the title bar behind the strip, for a window that is `scale` large. Windows 10
/// keeps its own colour for it.
pub fn extend_frame(window: HWND, scale: f32) {
    let margins = MARGINS {
        cxLeftWidth: 0,
        cxRightWidth: 0,
        cyTopHeight: hidden_edge(window) + (tab_bar::HEIGHT * scale).round() as i32,
        cyBottomHeight: 0,
    };
    let color = tab_bar::color();
    let size = size_of::<COLORREF>() as u32;
    unsafe {
        DwmExtendFrameIntoClientArea(window, &margins);
        let which = DWMWA_CAPTION_COLOR as u32;
        DwmSetWindowAttribute(window, which, (&raw const color).cast(), size);
    }
}

/// How thick the edges are by which a window is resized.
pub fn edge_height(window: HWND) -> i32 {
    let metric = |which| unsafe { GetSystemMetricsForDpi(which, GetDpiForWindow(window)) };
    metric(SM_CYSIZEFRAME) + metric(SM_CXPADDEDBORDER)
}

/// How much of the top of the window's inside is off the screen, as the edges of a maximized window
/// are. It can't be left out of the inside, as Windows' buttons then don't answer the mouse.
fn hidden_edge(window: HWND) -> i32 {
    match unsafe { IsZoomed(window) } {
        0 => 0,
        _ => edge_height(window),
    }
}

/// The messages by which the window has no title bar but the strip.
pub unsafe fn frame_message(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    unsafe {
        // Windows' three buttons.
        let mut result = 0;
        if DwmDefWindowProc(window, msg, wparam, lparam, &mut result) != 0 {
            return Some(result);
        }
        match msg {
            WM_NCCALCSIZE if wparam != 0 && IsIconic(window) == 0 => {
                // The first of the rectangles is the window's, and becomes that of its inside.
                let place = lparam as *mut RECT;
                let top = (*place).top;
                DefWindowProcW(window, msg, wparam, lparam);
                (*place).top = top;
                Some(0)
            }
            WM_NCHITTEST => {
                let hit = DefWindowProcW(window, msg, wparam, lparam);
                if hit != HTCLIENT as isize {
                    return Some(hit);
                }
                let mut at = POINT {
                    x: lparam as i16 as i32,
                    y: (lparam >> 16) as i16 as i32,
                };
                ScreenToClient(window, &mut at);
                let scale = GetDpiForWindow(window) as f32 / 96.0;
                Some(if IsZoomed(window) == 0 && at.y < edge_height(window) {
                    HTTOP as isize
                } else if at.y < hidden_edge(window) + (tab_bar::HEIGHT * scale).round() as i32 {
                    HTCAPTION as isize
                } else {
                    hit
                })
            }
            _ => None,
        }
    }
}

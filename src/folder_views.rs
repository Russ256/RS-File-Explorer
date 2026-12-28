//! How each folder is shown: its view, columns, sorting and grouping. Windows keeps this in the
//! registry for File Explorer, a "bag" of values for each folder, and forgets the folders that
//! weren't visited for longest. The app uses the same values, or while it doesn't share its
//! settings, others beside them.

use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows_sys::Win32::UI::Shell::PropertiesSystem::{
    PSPropertyBag_ReadDWORD, PSPropertyBag_ReadStr, PSPropertyBag_ReadStream,
    PSPropertyBag_WriteDWORD, PSPropertyBag_WriteStr, PSPropertyBag_WriteStream,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Videos, ILFree, ILIsEqual, KF_FLAG_DONT_VERIFY, SHCreateMemStream, SHGVSPB_PERFOLDER,
    SHGVSPB_PERUSER, SHGetKnownFolderPath, SHGetViewStatePropertyBag, SHParseDisplayName,
};
use windows_sys::core::{GUID, HRESULT, PCWSTR, w};

use crate::com::{self, Com, from_wide, method, wide};
use crate::fs_model::{self, Column, FolderLook, View};
use crate::registry;

const IID_IPROPERTY_BAG: GUID = GUID::from_u128(0x55272a00_42cb_11ce_8135_00aa004bb851);

/// The app's own bag, and Explorer's, which has one in it for each type of folder.
const OWN_BAG: &str = "RSFileExplorer";
const EXPLORER_BAG: &str = "Shell";

const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

/// The usual types of folder. Explorer picks one by what is in a folder when it is first opened.
const TYPES: [(&str, &str); 6] = [
    ("Generic", "{5C4F28B5-F869-4E84-8E60-F11DB97C5CC7}"),
    ("Documents", "{7D49D726-3C21-4F05-99AA-FDC2C9474656}"),
    ("Pictures", "{B3690E58-E961-423B-B687-386EBFD83239}"),
    ("Music", "{94D6DDCC-4A68-4175-A374-BD584A510B78}"),
    ("Videos", "{5FA96407-7E77-483C-AC93-691D05850DE8}"),
    ("Downloads", "{885A186E-A440-4ADA-812B-DB871B942259}"),
];
/// Where Windows lists them all.
const ALL_TYPES: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FolderTypes";

/// The user's folders that Windows has a way to of their own, and what the shell calls them.
const USER_FOLDERS: [(GUID, &str); 6] = [
    (FOLDERID_Desktop, "Desktop"),
    (FOLDERID_Downloads, "Downloads"),
    (FOLDERID_Documents, "Personal"),
    (FOLDERID_Pictures, "My Pictures"),
    (FOLDERID_Music, "My Music"),
    (FOLDERID_Videos, "My Video"),
];

const MODE: PCWSTR = w!("Mode");
const LOGICAL_MODE: PCWSTR = w!("LogicalViewMode");
const ICON_SIZE: PCWSTR = w!("IconSize");
const VIEW_CLASS: PCWSTR = w!("Vid");
const FLAGS: PCWSTR = w!("FFlags");
const SORT: PCWSTR = w!("Sort");
const COLUMNS: PCWSTR = w!("ColInfo");
const GROUP: PCWSTR = w!("GroupView");
const GROUP_GUID: PCWSTR = w!("GroupByKey:FMTID");
const GROUP_NUMBER: PCWSTR = w!("GroupByKey:PID");
const GROUP_DIRECTION: PCWSTR = w!("GroupByDirection");

/// What Explorer has there for a folder of which nothing was changed. Among them is that icons are
/// lined up.
const USUAL_FLAGS: u32 = 0x4120_0011;

/// How a folder was last shown, by Explorer too if the settings are `shared`. What isn't known is as
/// in `usual`.
pub fn load(folder: &Path, shared: bool, usual: FolderLook) -> FolderLook {
    let places = Place::all(folder);
    let known = |bag: Bag| bag.number(MODE).is_some().then(|| bag.look(usual));
    if !shared && let Some(look) = places.iter().find_map(|place| known(place.bag(OWN_BAG)?)) {
        return look;
    }
    // Without values of its own, the app starts with Explorer's. If the type isn't known, they are
    // the same for all.
    let look = |place: &Place| known(place.explorer_bag(place.classes().first()?)?);
    places.iter().find_map(look).unwrap_or(usual)
}

/// Saves how a folder is shown now. What is the same as in `old` is left alone if there is something,
/// as Explorer has views, columns and sizes that the app doesn't. Not worth a message if it fails.
pub fn save(folder: &Path, shared: bool, look: FolderLook, old: FolderLook) {
    for place in Place::all(folder) {
        let bags: Vec<Bag> = if shared {
            let classes = place.classes();
            let bags = classes.iter().filter_map(|class| place.explorer_bag(class));
            bags.collect()
        } else {
            place.bag(OWN_BAG).into_iter().collect()
        };
        for bag in bags {
            bag.save(look, old);
        }
    }
}

/// A folder as the shell knows it.
struct Place(*mut windows_sys::Win32::UI::Shell::Common::ITEMIDLIST);

impl Drop for Place {
    fn drop(&mut self) {
        unsafe { ILFree(self.0) };
    }
}

impl Place {
    /// Windows keeps a bag for each way to a folder. Downloads, OneDrive and the like, and what is in
    /// them, have two. The first is used when Explorer goes there from its navigation pane, which is
    /// how most do, and the second, through This PC and the drive, when it is given the path. The
    /// others have only that one.
    fn all(folder: &Path) -> Vec<Place> {
        let Some(path) = folder.to_str() else {
            return Vec::new();
        };
        let of_user = USER_FOLDERS.iter().find_map(|(id, name)| {
            let place = com::get_text(|out| unsafe {
                SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), out)
            })?;
            let names = fs_model::names_under(folder, Path::new(&place))?;
            let names = names.iter().map(|name| format!("\\{name}"));
            Some(format!("shell:{name}{}", names.collect::<String>()))
        });
        // The path alone gives a cloud's folder as the navigation pane has it.
        let first = of_user.unwrap_or_else(|| path.to_owned());
        let mut places: Vec<Place> = Vec::new();
        for name in [&first, &format!("{THIS_PC}\\{path}")] {
            let mut pidl = null_mut();
            let name = wide(name);
            unsafe { SHParseDisplayName(name.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) };
            if pidl.is_null() {
                continue; // a share on a network isn't in This PC
            }
            let place = Place(pidl);
            if !places.iter().any(|p| unsafe { ILIsEqual(p.0, pidl) } != 0) {
                places.push(place);
            }
        }
        places
    }

    fn bag(&self, name: &str) -> Option<Bag> {
        let name = wide(name);
        let which = SHGVSPB_PERUSER | SHGVSPB_PERFOLDER;
        let bag = com::get(|out| unsafe {
            SHGetViewStatePropertyBag(self.0, name.as_ptr(), which as _, &IID_IPROPERTY_BAG, out)
        });
        bag.ok().map(Bag)
    }

    fn explorer_bag(&self, class: &str) -> Option<Bag> {
        self.bag(&format!("{EXPLORER_BAG}\\{class}"))
    }

    /// The class of the folder's type, by which Explorer's bag for it is called. If Explorer hasn't
    /// been there yet, so that the type isn't known, the usual ones, as it will be one of them.
    fn classes(&self) -> Vec<String> {
        match self.bag(EXPLORER_BAG).and_then(|bag| bag.folder_type()) {
            Some(class) => vec![class],
            None => (TYPES.iter())
                .map(|(_, class)| (*class).to_owned())
                .collect(),
        }
    }
}

/// An IPropertyBag.
struct Bag(Com);

impl Bag {
    /// The class of the folder's type: the one picked in its properties, or else what Explorer took
    /// it for.
    fn folder_type(&self) -> Option<String> {
        let name = [w!("FolderType"), w!("SniffedFolderType")]
            .into_iter()
            .find_map(|value| self.text(value))?;
        // What some set for all folders, to stop Explorer from picking types.
        let name = match name.as_str() {
            "NotSpecified" => "Generic",
            name => name,
        };
        if let Some((_, class)) = TYPES.iter().find(|(usual, _)| *usual == name) {
            return Some((*class).to_owned());
        }
        let key = |class: &str| format!("{ALL_TYPES}\\{class}");
        registry::subkeys(HKEY_LOCAL_MACHINE, ALL_TYPES)
            .into_iter()
            .find(|class| {
                let title = w!("CanonicalName");
                let found = registry::read_text(HKEY_LOCAL_MACHINE, &key(class), title);
                found.is_some_and(|found| found == name)
            })
    }

    fn look(&self, usual: FolderLook) -> FolderLook {
        let view = self.number(MODE);
        let view = view.and_then(|mode| View::from_saved(mode, self.number(ICON_SIZE)));
        let sort = self.bytes(SORT);
        let sort = sort.and_then(|bytes| fs_model::sort_from_saved(&bytes));
        let columns = self.bytes(COLUMNS);
        let columns = columns.and_then(|bytes| fs_model::columns_from_saved(&bytes, usual.widths));
        let (columns, widths) = columns.unwrap_or((usual.columns, usual.widths));
        let group_by = match self.text(GROUP_GUID).zip(self.number(GROUP_NUMBER)) {
            Some((guid, number)) => Column::from_property(&guid, number)
                .map(|column| (column, self.number(GROUP_DIRECTION) != Some(DESCENDING))),
            None => usual.group_by,
        };
        FolderLook {
            view: view.unwrap_or(usual.view),
            sort: sort.unwrap_or(usual.sort),
            group_by,
            columns,
            widths,
        }
    }

    fn save(&self, look: FolderLook, old: FolderLook) {
        if look.view != old.view || self.number(MODE).is_none() {
            let view = look.view.to_saved();
            self.set_number(MODE, view.mode);
            self.set_number(LOGICAL_MODE, view.logical_mode);
            self.set_number(ICON_SIZE, view.icon_size);
            self.set_text(VIEW_CLASS, view.class);
        }
        if self.number(FLAGS).is_none() {
            self.set_number(FLAGS, USUAL_FLAGS);
        }
        if (look.sort != old.sort || self.bytes(SORT).is_none())
            && let Some(sort) = fs_model::sort_to_saved(look.sort)
        {
            self.set_bytes(SORT, &sort);
        }
        if look.group_by != old.group_by || self.text(GROUP_GUID).is_none() {
            let property = look.group_by.and_then(|(column, _)| column.property());
            let (guid, number) = property.unwrap_or(("{00000000-0000-0000-0000-000000000000}", 0));
            let descending = matches!(look.group_by, Some((_, false)));
            self.set_text(GROUP_GUID, guid);
            self.set_number(GROUP_NUMBER, number);
            self.set_number(GROUP_DIRECTION, if descending { DESCENDING } else { 1 });
            self.set_number(GROUP, if property.is_some() { u32::MAX } else { 0 });
        }
        let columns = self.bytes(COLUMNS);
        if (look.columns, look.widths) != (old.columns, old.widths) || columns.is_none() {
            let before = columns.unwrap_or_default();
            let bytes = fs_model::columns_to_saved(&before, look.columns, look.widths);
            self.set_bytes(COLUMNS, &bytes);
        }
    }

    fn number(&self, name: PCWSTR) -> Option<u32> {
        let mut value = 0;
        (unsafe { PSPropertyBag_ReadDWORD(self.0.0, name, &mut value) } >= 0).then_some(value)
    }

    fn set_number(&self, name: PCWSTR, value: u32) {
        unsafe { PSPropertyBag_WriteDWORD(self.0.0, name, value) };
    }

    fn text(&self, name: PCWSTR) -> Option<String> {
        let mut text = [0u16; 64];
        let size = text.len() as i32;
        let read = unsafe { PSPropertyBag_ReadStr(self.0.0, name, text.as_mut_ptr(), size) };
        let text = from_wide(&text);
        (read >= 0 && !text.is_empty()).then_some(text)
    }

    fn set_text(&self, name: PCWSTR, text: &str) {
        unsafe { PSPropertyBag_WriteStr(self.0.0, name, wide(text).as_ptr()) };
    }

    /// Longer ones, which would be many times all the columns there are, are cut off.
    fn bytes(&self, name: PCWSTR) -> Option<Vec<u8>> {
        let stream = com::get(|out| unsafe { PSPropertyBag_ReadStream(self.0.0, name, out) });
        let stream = stream.ok()?;
        let mut bytes = vec![0u8; 16 * 1024];
        let mut read = 0;
        unsafe {
            let f: unsafe extern "system" fn(
                *mut core::ffi::c_void,
                *mut u8,
                u32,
                *mut u32,
            ) -> HRESULT = method(stream.0, 3);
            com::check(f(
                stream.0,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                &mut read,
            ))
            .ok()?;
        }
        bytes.truncate(read as usize);
        (!bytes.is_empty()).then_some(bytes)
    }

    fn set_bytes(&self, name: PCWSTR, bytes: &[u8]) {
        let stream = Com(unsafe { SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32) });
        if !stream.0.is_null() {
            unsafe { PSPropertyBag_WriteStream(self.0.0, name, stream.0) };
        }
    }
}

/// -1.
const DESCENDING: u32 = u32::MAX;

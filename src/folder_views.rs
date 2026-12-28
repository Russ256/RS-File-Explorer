//! How each folder is shown: its view, columns, sorting and grouping. Windows keeps this in the
//! registry for File Explorer, a "bag" of values for each folder, and forgets the folders that
//! weren't visited for longest. The app uses the same values, or while it doesn't share its
//! settings, others beside them.

use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RegDeleteKeyValueW,
};
use windows_sys::Win32::UI::Shell::Common::{
    ITEMIDLIST, PERCEIVED_TYPE_AUDIO, PERCEIVED_TYPE_DOCUMENT, PERCEIVED_TYPE_IMAGE,
    PERCEIVED_TYPE_TEXT, PERCEIVED_TYPE_UNSPECIFIED, PERCEIVED_TYPE_VIDEO,
};
use windows_sys::Win32::UI::Shell::PropertiesSystem::{
    PSPropertyBag_ReadDWORD, PSPropertyBag_ReadStr, PSPropertyBag_ReadStream,
    PSPropertyBag_WriteDWORD, PSPropertyBag_WriteStr, PSPropertyBag_WriteStream,
};
use windows_sys::Win32::UI::Shell::{
    AssocGetPerceivedType, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads,
    FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos, ILFree, ILIsEqual, KF_FLAG_DONT_VERIFY,
    SHCreateMemStream, SHGVSPB_ALLFOLDERS, SHGVSPB_NOAUTODEFAULTS, SHGVSPB_PERFOLDER,
    SHGVSPB_PERUSER, SHGetKnownFolderPath, SHGetViewStatePropertyBag, SHParseDisplayName,
};
use windows_sys::core::{GUID, HRESULT, w};

use crate::com::{self, Com, from_wide, method, wide};
use crate::fs_model::{self, Entry, FolderLook, SavedDefaults, SavedValues, saved};
use crate::registry;

const IID_IPROPERTY_BAG: GUID = GUID::from_u128(0x55272a00_42cb_11ce_8135_00aa004bb851);

/// The app's own bag, and Explorer's, which has one in it for each type of folder.
const OWN_BAG: &str = "RSFileExplorer";
const EXPLORER_BAG: &str = "Shell";

/// The type of a folder, in the app's own bag of it.
const OWN_TYPE: &str = "Type";

/// Where Windows keeps the bags. The second has those of folders on a network.
const BAGS: [&str; 2] = [
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\Bags",
    "Software\\Microsoft\\Windows\\Shell\\Bags",
];
/// The key there with the bags that are for all folders, or all of one type.
const ALL_FOLDERS: &str = "AllFolders";
/// Where Explorer's Apply to Folders saves how the folders of each type are shown. It also uses what
/// is for all folders in the bags, which its own Apply to Folders and Reset Folders delete.
const EXPLORER_DEFAULTS: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Streams\\Defaults";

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

/// What Explorer has there for a folder of which nothing was changed. Among them is that icons are
/// lined up.
const USUAL_FLAGS: u32 = 0x4120_0011;

/// How a folder was last shown, by Explorer too if the settings are `shared`. What isn't known is as
/// in `usual`. `likely` gives the name of the type that it probably has, for if Windows doesn't know.
pub fn load(
    folder: &Path,
    shared: bool,
    usual: FolderLook,
    likely: &dyn Fn() -> &'static str,
) -> FolderLook {
    let places = Place::all(folder);
    let class = class_of(&places, likely);
    let of_folder = |name: &str| {
        let mut bags = places.iter().filter_map(|place| place.bag(name));
        bags.find_map(|bag| bag.look(usual))
    };
    let of_type = |name: &str| for_all_folders(name)?.look(usual);
    let own = || of_folder(OWN_BAG).or_else(|| of_type(&format!("{OWN_BAG}\\{class}")));
    // Without values of its own, the app starts with Explorer's.
    let explorers = || {
        let name = format!("{EXPLORER_BAG}\\{class}");
        of_folder(&name).or_else(|| of_type(&name)).or_else(|| {
            let name = wide(&class);
            let bytes = registry::read_bytes(HKEY_CURRENT_USER, EXPLORER_DEFAULTS, name.as_ptr());
            SavedDefaults::new(&bytes?)?.look(usual)
        })
    };
    let own = if shared { None } else { own() };
    own.or_else(explorers).unwrap_or(usual)
}

/// Saves how a folder is shown now. What is the same as in `old` is left alone if there is something,
/// as Explorer has views, columns and sizes that the app doesn't. Not worth a message if it fails.
pub fn save(
    folder: &Path,
    shared: bool,
    look: FolderLook,
    old: FolderLook,
    likely: &dyn Fn() -> &'static str,
) {
    let places = Place::all(folder);
    if shared {
        for place in &places {
            // If the type isn't known, all the usual ones, as Explorer will take it for one of them.
            let classes = match place.class() {
                Some(class) => vec![class],
                None => TYPES.map(|(_, class)| class.to_owned()).to_vec(),
            };
            for class in classes {
                if let Some(bag) = place.bag(&format!("{EXPLORER_BAG}\\{class}")) {
                    bag.save(look, old);
                }
            }
        }
    } else {
        let class = class_of(&places, likely);
        for bag in places.iter().filter_map(|place| place.bag(OWN_BAG)) {
            bag.save(look, old);
            bag.set_text(OWN_TYPE, &class);
        }
    }
}

/// Apply to Folders: has all folders of the same type as this one shown with `look`, by Explorer too
/// if the settings are `shared`. With None, they are shown as if they never had one, for Reset
/// Folders. As in Explorer, what was saved for each of them is deleted.
pub fn set_all(
    folder: &Path,
    shared: bool,
    look: Option<FolderLook>,
    likely: &dyn Fn() -> &'static str,
) {
    let places = Place::all(folder);
    let class = class_of(&places, likely);
    let bag = if shared { EXPLORER_BAG } else { OWN_BAG };
    // They can have some that the app doesn't.
    let columns = places.iter().find_map(|place| {
        let bag = place.bag(&format!("{EXPLORER_BAG}\\{class}"))?;
        bag.bytes(saved::COLUMNS)
    });
    for bags in BAGS {
        for folder in registry::subkeys(HKEY_CURRENT_USER, bags) {
            let folder_key = format!("{bags}\\{folder}");
            let key = format!("{folder_key}\\{bag}");
            let same_type = || {
                let read = |key: &str, name: &str| {
                    registry::read_text(HKEY_CURRENT_USER, key, wide(name).as_ptr())
                };
                let explorers = format!("{folder_key}\\{EXPLORER_BAG}");
                let known = folder_type(&|name| read(&explorers, name));
                known.or_else(|| read(&key, OWN_TYPE)).as_ref() == Some(&class)
            };
            // Explorer's have one in them for each type.
            if shared || folder == ALL_FOLDERS {
                registry::empty_key(HKEY_CURRENT_USER, &format!("{key}\\{class}"));
            } else if same_type() {
                registry::empty_key(HKEY_CURRENT_USER, &key);
            }
        }
    }
    if shared {
        let (key, name) = (wide(EXPLORER_DEFAULTS), wide(&class));
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    }
    if let Some(look) = look
        && let Some(bag) = for_all_folders(&format!("{bag}\\{class}"))
    {
        if shared && let Some(columns) = columns {
            bag.set_bytes(saved::COLUMNS, &columns);
        }
        bag.save(look, look);
    }
}

/// The bag for the folders that don't have one of their own.
fn for_all_folders(name: &str) -> Option<Bag> {
    Bag::open(null(), name, SHGVSPB_PERUSER | SHGVSPB_ALLFOLDERS)
}

/// The class of the type of a folder, given the ways to it.
fn class_of(places: &[Place], likely: &dyn Fn() -> &'static str) -> String {
    places.iter().find_map(Place::class).unwrap_or_else(|| {
        let name = likely();
        let class = TYPES.iter().find(|(usual, _)| *usual == name);
        class.unwrap_or(&TYPES[0]).1.to_owned()
    })
}

/// The class of a folder's type, given how to read what is saved for it: the one picked in its
/// properties, or else what Explorer took it for.
fn folder_type(read: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let name = read("FolderType").or_else(|| read("SniffedFolderType"))?;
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

/// The name of the type that a folder with these items probably has. The first hundred files will do.
pub fn likely_type<'a>(entries: impl Iterator<Item = &'a Entry>) -> &'static str {
    let mut seen: Vec<(String, Option<&'static str>)> = Vec::new();
    let mut files = Vec::new();
    for entry in entries.filter(|entry| !entry.is_dir).take(100) {
        let extension = Path::new(&entry.name).extension().unwrap_or_default();
        let extension = format!(".{}", extension.to_string_lossy());
        let known = seen.iter().find(|(seen, _)| *seen == extension);
        files.push(known.map(|(_, kind)| *kind).unwrap_or_else(|| {
            let (mut kind, mut flags) = (PERCEIVED_TYPE_UNSPECIFIED, 0);
            let name = wide(&extension);
            unsafe { AssocGetPerceivedType(name.as_ptr(), &mut kind, &mut flags, null_mut()) };
            let kind = match kind {
                PERCEIVED_TYPE_TEXT | PERCEIVED_TYPE_DOCUMENT => Some("Documents"),
                PERCEIVED_TYPE_IMAGE => Some("Pictures"),
                PERCEIVED_TYPE_AUDIO => Some("Music"),
                PERCEIVED_TYPE_VIDEO => Some("Videos"),
                _ => None,
            };
            seen.push((extension, kind));
            kind
        }));
    }
    fs_model::likely_folder_type(&files)
}

/// A folder as the shell knows it.
struct Place(*mut ITEMIDLIST);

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

    /// Without what is for all folders in it.
    fn bag(&self, name: &str) -> Option<Bag> {
        let which = SHGVSPB_PERUSER | SHGVSPB_PERFOLDER | SHGVSPB_NOAUTODEFAULTS;
        Bag::open(self.0, name, which)
    }

    /// The class of the folder's type, by which Explorer's bag for it is called. None if Explorer
    /// hasn't been there yet.
    fn class(&self) -> Option<String> {
        let bag = self.bag(EXPLORER_BAG)?;
        folder_type(&|name| bag.text(name))
    }
}

/// An IPropertyBag.
struct Bag(Com);

impl Bag {
    fn open(folder: *const ITEMIDLIST, name: &str, which: u32) -> Option<Bag> {
        let name = wide(name);
        let bag = com::get(|out| unsafe {
            SHGetViewStatePropertyBag(folder, name.as_ptr(), which, &IID_IPROPERTY_BAG, out)
        });
        bag.ok().map(Bag)
    }

    fn save(&self, look: FolderLook, old: FolderLook) {
        if look.view != old.view || self.number(saved::MODE).is_none() {
            let view = look.view.to_saved();
            self.set_number(saved::MODE, view.mode);
            self.set_number(saved::LOGICAL_MODE, view.logical_mode);
            self.set_number(saved::ICON_SIZE, view.icon_size);
            self.set_text(saved::VIEW_CLASS, view.class);
        }
        if self.number(saved::FLAGS).is_none() {
            self.set_number(saved::FLAGS, USUAL_FLAGS);
        }
        if (look.sort != old.sort || self.bytes(saved::SORT).is_none())
            && let Some(sort) = fs_model::sort_to_saved(look.sort)
        {
            self.set_bytes(saved::SORT, &sort);
        }
        if look.group_by != old.group_by || self.text(saved::GROUP_GUID).is_none() {
            let property = look.group_by.and_then(|(column, _)| column.property());
            let (guid, number) = property.unwrap_or(("{00000000-0000-0000-0000-000000000000}", 0));
            let descending = matches!(look.group_by, Some((_, false)));
            self.set_text(saved::GROUP_GUID, guid);
            self.set_number(saved::GROUP_NUMBER, number);
            self.set_number(
                saved::GROUP_DIRECTION,
                if descending { saved::DESCENDING } else { 1 },
            );
            self.set_number(saved::GROUP, if property.is_some() { u32::MAX } else { 0 });
        }
        let columns = self.bytes(saved::COLUMNS);
        if (look.columns, look.widths) != (old.columns, old.widths) || columns.is_none() {
            let before = columns.unwrap_or_default();
            let bytes = fs_model::columns_to_saved(&before, look.columns, look.widths);
            self.set_bytes(saved::COLUMNS, &bytes);
        }
    }

    fn set_number(&self, name: &str, value: u32) {
        unsafe { PSPropertyBag_WriteDWORD(self.0.0, wide(name).as_ptr(), value) };
    }

    fn set_text(&self, name: &str, text: &str) {
        unsafe { PSPropertyBag_WriteStr(self.0.0, wide(name).as_ptr(), wide(text).as_ptr()) };
    }

    fn set_bytes(&self, name: &str, bytes: &[u8]) {
        let stream = Com(unsafe { SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32) });
        if !stream.0.is_null() {
            unsafe { PSPropertyBag_WriteStream(self.0.0, wide(name).as_ptr(), stream.0) };
        }
    }
}

impl SavedValues for Bag {
    fn number(&self, name: &str) -> Option<u32> {
        let (name, mut value) = (wide(name), 0);
        (unsafe { PSPropertyBag_ReadDWORD(self.0.0, name.as_ptr(), &mut value) } >= 0)
            .then_some(value)
    }

    fn text(&self, name: &str) -> Option<String> {
        let name = wide(name);
        let mut text = [0u16; 64];
        let size = text.len() as i32;
        let read =
            unsafe { PSPropertyBag_ReadStr(self.0.0, name.as_ptr(), text.as_mut_ptr(), size) };
        let text = from_wide(&text);
        (read >= 0 && !text.is_empty()).then_some(text)
    }

    /// Longer ones, which would be many times all the columns there are, are cut off.
    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        let name = wide(name);
        let read = |out| unsafe { PSPropertyBag_ReadStream(self.0.0, name.as_ptr(), out) };
        let stream = com::get(read);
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
}

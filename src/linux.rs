//! The Linux distributions installed with the Windows Subsystem for Linux (WSL), which Explorer
//! shows under "Linux" in its navigation pane. Windows gives their files as network shares, and
//! starts a distribution when its files are asked for. Nothing here does that: what is
//! installed is read from the registry.

use std::sync::OnceLock;

use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows_sys::core::w;

use crate::com::shell_folder;
use crate::registry::{read_number, read_text, subkeys};

/// Explorer's "Linux".
const SHELL_FOLDER: &str = "::{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}";
/// Where the user's choice to leave it out of the navigation pane is.
const SHELL_FOLDER_KEY: &str = "Software\\Classes\\CLSID\\{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}";
const DISTRIBUTIONS_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Lxss";
const WINDOWS_KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";

/// The path that holds the distributions, as Explorer has it: Windows 10 only knows the older
/// name for certain. (`fs_model::linux_path` takes both.)
pub fn root() -> &'static str {
    static ROOT: OnceLock<&str> = OnceLock::new();
    const WINDOWS_11: u32 = 22000;
    ROOT.get_or_init(|| {
        let build = read_text(HKEY_LOCAL_MACHINE, WINDOWS_KEY, w!("CurrentBuildNumber"));
        match build.and_then(|build| build.parse::<u32>().ok()) {
            Some(build) if build < WINDOWS_11 => "\\\\wsl$",
            _ => "\\\\wsl.localhost",
        }
    })
}

/// The names of the installed distributions, in order.
pub fn distributions() -> Vec<String> {
    const INSTALLED: u32 = 1; // and not still being installed or removed
    // Each has a key named by a GUID.
    let mut names: Vec<String> = subkeys(HKEY_CURRENT_USER, DISTRIBUTIONS_KEY)
        .into_iter()
        .map(|id| format!("{DISTRIBUTIONS_KEY}\\{id}"))
        .filter(|key| read_number(HKEY_CURRENT_USER, key, w!("State")) == Some(INSTALLED))
        .filter_map(|key| read_text(HKEY_CURRENT_USER, &key, w!("DistributionName")))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Whether the user has taken Linux out of Explorer's navigation pane, which is done with this
/// value in the registry.
pub fn is_unpinned() -> bool {
    let name = w!("System.IsPinnedToNameSpaceTree");
    read_number(HKEY_CURRENT_USER, SHELL_FOLDER_KEY, name) == Some(0)
}

/// Explorer's icon for Linux, in the system image list. None if Windows doesn't have it.
pub fn icon() -> Option<i32> {
    shell_folder(SHELL_FOLDER).map(|(_, icon)| icon)
}

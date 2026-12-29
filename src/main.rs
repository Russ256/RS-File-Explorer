//! RS File Explorer: a small, native Windows file explorer.
//!
//! The window is built directly on Win32 common controls (TreeView and ListView), so it
//! needs no GUI framework or GPU renderer and uses very little memory.

// No console window behind the explorer.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod archive;
#[cfg(windows)]
mod classic_menu;
#[cfg(windows)]
mod cloud;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod details;
#[cfg(windows)]
mod details_pane;
#[cfg(windows)]
mod dnd;
#[cfg(windows)]
mod drives;
#[cfg(windows)]
mod extensions;
#[cfg(windows)]
mod filter;
#[cfg(windows)]
mod folder_views;
mod fs_model;
#[cfg(windows)]
mod grey_icons;
#[cfg(windows)]
mod groups;
mod icons;
#[cfg(windows)]
mod jump_list;
#[cfg(windows)]
mod linux;
#[cfg(windows)]
mod menu_keys;
#[cfg(windows)]
mod menu_row;
#[cfg(windows)]
mod network;
#[cfg(windows)]
mod new_menu;
#[cfg(windows)]
mod open_with;
#[cfg(windows)]
mod options;
#[cfg(windows)]
mod pictures;
#[cfg(windows)]
mod quick;
mod recycle;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod search;
#[cfg(windows)]
mod share;
#[cfg(windows)]
mod shortcuts;
#[cfg(windows)]
mod tab_bar;
#[cfg_attr(not(windows), allow(dead_code))]
mod tabs;
#[cfg(windows)]
mod transfer;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    match args.as_slice() {
        [_, arg, text, folder] if arg == search::ARG || arg == search::ARG_FOLDER_ONLY => {
            let subfolders = arg == search::ARG;
            search::run(&text.to_string_lossy(), folder.as_ref(), subfolders)
        }
        [_, arg] if arg == quick::ARG => quick::run(),
        [_, arg] if arg == classic_menu::ARG => classic_menu::run(),
        [_, arg] if arg == network::ARG => network::run(),
        [_, arg, file] if arg == details_pane::ARG => details_pane::run(file.as_ref()),
        [_, arg, reach] if arg == network::ARG_TURN_ON => {
            network::run_turn_on(&reach.to_string_lossy())
        }
        _ => win::run(),
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("RS File Explorer runs on Windows only.");
    std::process::exit(1);
}

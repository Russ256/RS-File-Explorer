//! Reading Windows' registry, and emptying keys of it.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, KEY_ALL_ACCESS, KEY_READ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegCloseKey, RegDeleteTreeW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows_sys::core::PCWSTR;

use crate::com::{from_wide, wide};

/// The names of the keys in a key. None if there is no such key.
pub fn subkeys(root: HKEY, key: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut opened: HKEY = null_mut();
    unsafe {
        if RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_READ, &mut opened) != ERROR_SUCCESS {
            return names;
        }
        for index in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let none = null_mut();
            if RegEnumKeyExW(
                opened,
                index,
                name.as_mut_ptr(),
                &mut len,
                null(),
                none,
                null_mut(),
                null_mut(),
            ) != ERROR_SUCCESS
            {
                break;
            }
            names.push(from_wide(&name));
        }
        RegCloseKey(opened);
    }
    names
}

pub fn read_number(root: HKEY, key: &str, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let to = (&raw mut value).cast();
    let kind = null_mut();
    let key = wide(key);
    let result = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name,
            RRF_RT_REG_DWORD,
            kind,
            to,
            &mut size,
        )
    };
    (result == ERROR_SUCCESS).then_some(value)
}

/// Text, with any environment variables in it filled in if it is of the kind that has them.
pub fn read_text(root: HKEY, key: &str, name: PCWSTR) -> Option<String> {
    let mut value = [0u16; 520];
    let mut size = size_of_val(&value) as u32;
    let to = value.as_mut_ptr().cast();
    let kind = null_mut();
    let key = wide(key);
    let result =
        unsafe { RegGetValueW(root, key.as_ptr(), name, RRF_RT_REG_SZ, kind, to, &mut size) };
    (result == ERROR_SUCCESS).then(|| from_wide(&value))
}

pub fn read_bytes(root: HKEY, key: &str, name: PCWSTR) -> Option<Vec<u8>> {
    let key = wide(key);
    let kind = RRF_RT_REG_BINARY;
    let mut size = 0;
    unsafe {
        let none = null_mut();
        RegGetValueW(root, key.as_ptr(), name, kind, none, none.cast(), &mut size);
        let mut value = vec![0u8; size as usize];
        let to = value.as_mut_ptr().cast();
        let result = RegGetValueW(root, key.as_ptr(), name, kind, none, to, &mut size);
        value.truncate(size as usize);
        (result == ERROR_SUCCESS && !value.is_empty()).then_some(value)
    }
}

/// Deletes all that is in a key, if there is one. The key itself stays, for those that have it open.
pub fn empty_key(root: HKEY, key: &str) {
    let mut opened: HKEY = null_mut();
    unsafe {
        if RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_ALL_ACCESS, &mut opened) == ERROR_SUCCESS
        {
            RegDeleteTreeW(opened, null());
            RegCloseKey(opened);
        }
    }
}

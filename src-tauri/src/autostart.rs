//! Starting with Windows: one line in the list of programs that Windows opens when this person signs in.

use std::os::windows::ffi::OsStrExt;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ},
};

const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// What the line makes the app do: start without its window.
pub const HIDDEN: &str = "--hidden";

pub fn is_on(name: &str) -> bool {
    // SAFETY: only asks whether the value is there.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, LIST, &HSTRING::from(name), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set(name: &str, on: bool) -> Result<(), ()> {
    let name = HSTRING::from(name);
    // SAFETY: the text ends with a zero, and its size is given in bytes.
    unsafe {
        if on {
            let program = std::env::current_exe().map_err(|_| ())?;
            let mut line: Vec<u16> = vec!['"' as u16];
            line.extend(program.as_os_str().encode_wide());
            line.extend(format!("\" {HIDDEN}\0").encode_utf16());
            RegSetKeyValueW(HKEY_CURRENT_USER, LIST, &name, REG_SZ.0, Some(line.as_ptr().cast()), (line.len() * 2) as u32).ok().map_err(|_| ())
        } else {
            // Not being there is what was wanted, so that is not an error.
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, LIST, &name);
            if is_on(&name.to_string()) { Err(()) } else { Ok(()) }
        }
    }
}

/// After the app was installed in another folder, the line still points at the old one.
pub fn refresh(name: &str) {
    if is_on(name) {
        let _ = set(name, true);
    }
}

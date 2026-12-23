//! Reading text values from the Windows registry.

use std::ffi::OsStr;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};

/// A text value of the signed-in user, e.g. `(r"Software\Valve\Steam", "SteamPath")`.
pub fn user_string(key: &str, name: &str) -> Option<String> {
    read(HKEY_CURRENT_USER, key, name)
}

/// A text value of this PC.
pub fn machine_string(key: &str, name: &str) -> Option<String> {
    read(HKEY_LOCAL_MACHINE, key, name)
}

fn read(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (key, name) = (super::wide(OsStr::new(key)), super::wide(OsStr::new(name)));
    let mut buf = [0u16; 2048];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: the strings are zero-terminated and `bytes` is the buffer's size.
    let r = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let text = &buf[..(bytes as usize / 2).min(buf.len())];
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end])).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_windows_version() {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert!(super::machine_string(key, "ProductName").is_some_and(|n| n.contains("Windows")));
        assert_eq!(super::machine_string(key, "no such value"), None);
    }
}

#[cfg(windows)]
fn to_short_path(path: &str) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(lpszLongPath: *const u16, lpszShortPath: *mut u16, cchBuffer: u32)
            -> u32;
    }

    let wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let len = GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        let written = GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), len);
        if written == 0 {
            return None;
        }
        Some(
            std::ffi::OsString::from_wide(&buf[..written as usize])
                .to_string_lossy()
                .into_owned(),
        )
    }
}

fn main() {
    // GNU windres.exe splits unquoted -I paths on spaces during preprocessing.
    // Normalizing OUT_DIR & CARGO_MANIFEST_DIR to 8.3 short paths avoids windres failures
    // when the Windows user profile directory contains spaces.
    #[cfg(windows)]
    for key in ["OUT_DIR", "CARGO_MANIFEST_DIR"] {
        if let Ok(val) = std::env::var(key) {
            if val.contains(' ') {
                if let Some(short) = to_short_path(&val) {
                    if !short.contains(' ') {
                        std::env::set_var(key, short);
                    }
                }
            }
        }
    }

    tauri_build::build();
}

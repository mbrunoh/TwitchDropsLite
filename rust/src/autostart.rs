//! Iniciar junto com o Windows (chave Run do usuário atual, sem precisar de admin).

use std::ffi::c_void;
use std::path::Path;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "TwitchDropsLite";

pub fn command_line(exe: &Path) -> String {
    format!("\"{}\" --minimized", exe.display())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(key: isize, sub: *const u16, opts: u32, sam: u32, out: *mut *mut c_void) -> i32;
    fn RegSetValueExW(key: *mut c_void, name: *const u16, res: u32, kind: u32, data: *const u8, len: u32) -> i32;
    fn RegDeleteValueW(key: *mut c_void, name: *const u16) -> i32;
    fn RegCloseKey(key: *mut c_void) -> i32;
}

/// Liga/desliga o início com o Windows. Não faz nada com a pasta de dados isolada (TDL_DATA_DIR).
pub fn set_enabled(on: bool) -> std::io::Result<()> {
    if crate::config::is_isolated() {
        return Ok(());
    }
    let mut key: *mut c_void = std::ptr::null_mut();
    // SAFETY: strings terminadas em zero; a chave é fechada no fim.
    unsafe {
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_SET_VALUE, &mut key);
        if rc != 0 {
            return Err(std::io::Error::from_raw_os_error(rc));
        }
        let name = wide(VALUE_NAME);
        let rc = if on {
            let exe = std::env::current_exe()?;
            let data = wide(&command_line(&exe));
            RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32)
        } else {
            match RegDeleteValueW(key, name.as_ptr()) {
                2 => 0, // ERROR_FILE_NOT_FOUND: já não existia
                rc => rc,
            }
        };
        RegCloseKey(key);
        if rc != 0 {
            return Err(std::io::Error::from_raw_os_error(rc));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn command_line_quotes() {
        assert_eq!(command_line(Path::new(r"C:\a b\x.exe")), "\"C:\\a b\\x.exe\" --minimized");
    }
}

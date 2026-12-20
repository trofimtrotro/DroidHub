use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

const PROGID: &str = "DroidLite.apk";
const PROGID_PATH: &str = "Software\\Classes\\DroidLite.apk";
const EXTENSIONS: [&str; 4] = ["apk", "apkm", "xapk", "apks"];

fn open_with_path(extension: &str) -> String {
    format!("Software\\Classes\\.{extension}\\OpenWithProgids")
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn check(operation: &str, code: u32) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("{operation}: ошибка Windows {code}"))
    }
}

fn create_key(path: &str) -> Result<RegKey, String> {
    unsafe {
        let mut key = null_mut();
        check(
            "RegCreateKeyExW",
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                null(),
                0,
                KEY_WRITE,
                null(),
                &mut key,
                null_mut(),
            ),
        )?;
        Ok(RegKey(key))
    }
}

fn set_string(key: HKEY, name: Option<&str>, value: &str) -> Result<(), String> {
    let data = wide(value);
    let name = name.map(wide);
    unsafe {
        check(
            "RegSetValueExW",
            RegSetValueExW(
                key,
                name.as_ref().map_or(null(), |name| name.as_ptr()),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            ),
        )
    }
}

pub fn register(exe: &Path) -> Result<(), String> {
    let exe = exe.to_string_lossy().into_owned();
    let progid = create_key(PROGID_PATH)?;
    set_string(progid.0, None, "Пакет приложения Android")?;
    let icon = create_key(&format!("{PROGID_PATH}\\DefaultIcon"))?;
    set_string(icon.0, None, &format!("{exe},0"))?;
    let command = create_key(&format!("{PROGID_PATH}\\shell\\open\\command"))?;
    set_string(command.0, None, &format!("\"{exe}\" \"%1\""))?;
    for extension in EXTENSIONS {
        let open_with = create_key(&open_with_path(extension))?;
        unsafe {
            check(
                "RegSetValueExW(OpenWithProgids)",
                RegSetValueExW(
                    open_with.0,
                    wide(PROGID).as_ptr(),
                    0,
                    REG_NONE,
                    null(),
                    0,
                ),
            )?;
        }
    }
    notify_shell();
    Ok(())
}

pub fn unregister() -> Result<(), String> {
    unsafe {
        let code = RegDeleteTreeW(HKEY_CURRENT_USER, wide(PROGID_PATH).as_ptr());
        if code != 0 && code != ERROR_FILE_NOT_FOUND {
            return check("RegDeleteTreeW(ProgID)", code);
        }
        for extension in EXTENSIONS {
            let mut key = null_mut();
            let open_code = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide(open_with_path(extension)).as_ptr(),
                0,
                KEY_WRITE,
                &mut key,
            );
            if open_code == 0 {
                let key = RegKey(key);
                let delete_code = RegDeleteValueW(key.0, wide(PROGID).as_ptr());
                if delete_code != 0 && delete_code != ERROR_FILE_NOT_FOUND {
                    return check("RegDeleteValueW(OpenWithProgids)", delete_code);
                }
            } else if open_code != ERROR_FILE_NOT_FOUND {
                return check("RegOpenKeyExW(OpenWithProgids)", open_code);
            }
        }
    }
    notify_shell();
    Ok(())
}

fn notify_shell() {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            null() as *const c_void,
            null() as *const c_void,
        );
    }
}

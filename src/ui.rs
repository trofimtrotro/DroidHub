use crate::PROJECT_NAME;
use std::ptr::null_mut;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO,
    IDYES,
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

pub fn fatal(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide(PROJECT_NAME).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn information(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide(PROJECT_NAME).as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub fn confirm_delete(message: &str) -> bool {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide(PROJECT_NAME).as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

use crate::config::Config;
use crate::core;
use crate::log_line;
use crate::theme::{self, ButtonKind};
use crate::ui;
use std::ffi::OsStr;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::UpdateWindow;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const QUICK_BOOT: i32 = 3004;
const RAM_MB: i32 = 3005;
const CPU_CORES: i32 = 3006;
const AVD_HOME: i32 = 3007;
const SAVE: i32 = 3008;
const CANCEL: i32 = 3009;
const GPU_MODE: i32 = 3010;
const ANIMATION_SCALE: i32 = 3011;
const KEYBOARD_MODE: i32 = 3012;
static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn show() {
    unsafe {
        let existing = SETTINGS_HWND.load(Ordering::Acquire) as HWND;
        if !existing.is_null() {
            SetForegroundWindow(existing);
            return;
        }
        let instance = GetModuleHandleW(null());
        let class_name = wide("DroidLiteSettingsWindow");
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(settings_proc),
            lpszClassName: class_name.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: theme::app_icon(false),
            hbrBackground: theme::background_brush(),
            ..zeroed()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide("DroidHub — Настройки эмулятора").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            580,
            430,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            ui::fatal("Не удалось создать окно настроек");
            return;
        }
        SETTINGS_HWND.store(hwnd as isize, Ordering::Release);
        theme::apply(hwnd);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
    }
}

fn control(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: i32,
) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            width,
            height,
            parent,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(hwnd, WM_SETFONT, theme::font() as WPARAM, 1);
        if class == "BUTTON" {
            let kind = if id == QUICK_BOOT {
                ButtonKind::Check
            } else {
                ButtonKind::Push
            };
            theme::register_button(hwnd, kind);
        }
        hwnd
    }
}

fn label(parent: HWND, text: &str, x: i32, y: i32, width: i32) {
    control(parent, "STATIC", text, 0, x, y, width, 22, 0);
}

fn set_text(hwnd: HWND, id: i32, text: &str) {
    unsafe {
        SetDlgItemTextW(hwnd, id, wide(text).as_ptr());
    }
}

fn text(hwnd: HWND, id: i32) -> String {
    unsafe {
        let mut buffer = vec![0u16; 4096];
        let length = GetDlgItemTextW(hwnd, id, buffer.as_mut_ptr(), buffer.len() as i32) as usize;
        String::from_utf16_lossy(&buffer[..length])
    }
}

fn combo_add(hwnd: HWND, value: &str) {
    unsafe {
        SendMessageW(hwnd, CB_ADDSTRING, 0, wide(value).as_ptr() as LPARAM);
    }
}

fn fill(hwnd: HWND) {
    let config = core::global().config();
    theme::set_button_checked(unsafe { GetDlgItem(hwnd, QUICK_BOOT) }, config.quick_boot);
    set_text(hwnd, RAM_MB, &config.ram_mb.to_string());
    set_text(hwnd, CPU_CORES, &config.cpu_cores.to_string());
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, GPU_MODE),
            CB_SETCURSEL,
            if config.gpu_mode == "auto" { 1 } else { 0 },
            0,
        );
        SendMessageW(
            GetDlgItem(hwnd, ANIMATION_SCALE),
            CB_SETCURSEL,
            match config.animation_scale {
                0.0 => 2,
                0.5 => 1,
                _ => 0,
            },
            0,
        );
        SendMessageW(
            GetDlgItem(hwnd, KEYBOARD_MODE),
            CB_SETCURSEL,
            if config.keyboard_mode == "uhid" { 1 } else { 0 },
            0,
        );
    }
    set_text(
        hwnd,
        AVD_HOME,
        &config.avd_home.to_string_lossy().into_owned(),
    );
}

fn save(hwnd: HWND) {
    let mut config: Config = core::global().config();
    config.quick_boot = theme::button_checked(unsafe { GetDlgItem(hwnd, QUICK_BOOT) });
    config.gpu_mode = unsafe {
        match SendMessageW(GetDlgItem(hwnd, GPU_MODE), CB_GETCURSEL, 0, 0) {
            1 => "auto",
            _ => "host",
        }
    }
    .into();
    config.animation_scale = unsafe {
        match SendMessageW(GetDlgItem(hwnd, ANIMATION_SCALE), CB_GETCURSEL, 0, 0) {
            1 => 0.5,
            2 => 0.0,
            _ => 1.0,
        }
    };
    config.keyboard_mode = unsafe {
        match SendMessageW(GetDlgItem(hwnd, KEYBOARD_MODE), CB_GETCURSEL, 0, 0) {
            1 => "uhid",
            _ => "sdk",
        }
    }
    .into();
    config.ram_mb = match text(hwnd, RAM_MB).trim().parse::<u32>() {
        Ok(value) => value,
        Err(_) => {
            ui::fatal("ОЗУ должно быть целым числом в МБ");
            return;
        }
    };
    config.cpu_cores = match text(hwnd, CPU_CORES).trim().parse::<u32>() {
        Ok(value) => value,
        Err(_) => {
            ui::fatal("Число ядер должно быть целым числом");
            return;
        }
    };
    let avd_home = text(hwnd, AVD_HOME);
    if avd_home.trim().is_empty() {
        ui::fatal("Папка AVD не может быть пустой");
        return;
    }
    config.avd_home = PathBuf::from(avd_home.trim());
    if let Err(error) = core::global().update_config(config) {
        ui::fatal(&error);
        return;
    }
    log_line!("Настройки сохранены; применение при следующем запуске");
    close(hwnd);
}

fn close(hwnd: HWND) {
    unsafe {
        DestroyWindow(hwnd);
    }
    SETTINGS_HWND.store(0, Ordering::Release);
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CREATE => {
                control(
                    hwnd,
                    "BUTTON",
                    "Быстрый запуск со снапшотом",
                    BS_AUTOCHECKBOX as u32,
                    16,
                    16,
                    330,
                    22,
                    QUICK_BOOT,
                );
                label(hwnd, "Производительность", 16, 52, 250);
                label(hwnd, "ОЗУ, МБ", 16, 84, 170);
                control(hwnd, "EDIT", "", WS_BORDER | ES_NUMBER as u32, 200, 78, 110, 24, RAM_MB);
                label(hwnd, "Число ядер", 16, 116, 170);
                control(hwnd, "EDIT", "", WS_BORDER | ES_NUMBER as u32, 200, 110, 110, 24, CPU_CORES);
                label(hwnd, "Режим GPU", 16, 148, 170);
                let gpu = control(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST as u32, 200, 142, 250, 160, GPU_MODE);
                combo_add(gpu, "host — аппаратный GPU");
                combo_add(gpu, "auto — автоматически");
                label(hwnd, "Масштаб анимаций", 16, 180, 170);
                let animation = control(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST as u32, 200, 174, 250, 160, ANIMATION_SCALE);
                combo_add(animation, "1,0 — системные");
                combo_add(animation, "0,5 — ускоренные");
                combo_add(animation, "0 — выключены");
                label(hwnd, "Клавиатура scrcpy", 16, 212, 170);
                let keyboard = control(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST as u32, 200, 206, 250, 160, KEYBOARD_MODE);
                combo_add(keyboard, "стандартная (sdk)");
                combo_add(keyboard, "uhid (физическая)");
                label(hwnd, "Папка AVD", 16, 244, 170);
                control(hwnd, "EDIT", "", WS_BORDER | ES_AUTOHSCROLL as u32, 200, 238, 340, 24, AVD_HOME);
                label(hwnd, "Изменения применяются при следующем запуске эмулятора", 16, 276, 500);
                control(hwnd, "BUTTON", "Сохранить", BS_DEFPUSHBUTTON as u32, 320, 326, 105, 28, SAVE);
                control(hwnd, "BUTTON", "Отмена", 0, 435, 326, 105, 28, CANCEL);
                fill(hwnd);
                0
            }
            WM_COMMAND => {
                match wparam & 0xffff {
                    x if x == SAVE as usize => save(hwnd),
                    x if x == CANCEL as usize => close(hwnd),
                    x if x == QUICK_BOOT as usize => {
                        let button = GetDlgItem(hwnd, QUICK_BOOT);
                        let checked = theme::button_checked(button);
                        theme::set_button_checked(button, !checked);
                    }
                    _ => {}
                }
                0
            }
            WM_CLOSE => {
                close(hwnd);
                0
            }
            WM_DRAWITEM => {
                if theme::draw_item(lparam) {
                    1
                } else {
                    DefWindowProcW(hwnd, message, wparam, lparam)
                }
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX => {
                theme::control_color(message, wparam)
                    .unwrap_or_else(|| DefWindowProcW(hwnd, message, wparam, lparam))
            }
            WM_DESTROY => {
                SETTINGS_HWND.store(0, Ordering::Release);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

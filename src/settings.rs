use crate::config::Config;
use crate::core;
use crate::gfx;
use crate::log_line;
use crate::theme::{self, rgb, ButtonKind};
use crate::ui;
use std::ffi::OsStr;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, EndPaint, PAINTSTRUCT,
    ScreenToClient, UpdateWindow,
};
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
const SETTINGS_CLOSE: i32 = 3013;

const CLIENT_W: i32 = 520;
const CLIENT_H: i32 = 474;
const TITLEBAR_H: i32 = 50;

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
        let style = WS_POPUP | WS_SYSMENU;
        let ex_style = WS_EX_APPWINDOW | WS_EX_CONTROLPARENT;
        let mut work: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as *mut _, 0);
        let x = work.left + ((work.right - work.left) - CLIENT_W) / 2 + 28;
        let y = work.top + ((work.bottom - work.top) - CLIENT_H) / 2 + 28;
        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide("Настройки эмулятора").as_ptr(),
            style,
            x,
            y,
            CLIENT_W,
            CLIENT_H,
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
            let kind = match id {
                QUICK_BOOT => ButtonKind::Check,
                SAVE => ButtonKind::Primary,
                CANCEL => ButtonKind::Secondary,
                SETTINGS_CLOSE => ButtonKind::WinClose,
                _ => ButtonKind::Push,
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

fn paint_settings(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect: RECT = zeroed();
        GetClientRect(hwnd, &mut rect);
        let w = (rect.right - rect.left) as f32;
        let h = (rect.bottom - rect.top) as f32;
        gfx::paint(hdc, |c| {
            c.fill_rect(0.0, 0.0, w, h, theme::CANVAS);
            c.stroke_round_rect(0.5, 0.5, w - 1.0, h - 1.0, 21.5, 1.0, theme::OUTLINE);
            c.fill_round_rect(16.0, 11.0, 28.0, 28.0, 9.0, rgb(27, 38, 32));
        });
        let icon = theme::app_icon(false);
        DrawIconEx(hdc, 20, 15, icon, 20, 20, 0, null_mut(), DI_NORMAL);
        let _ = theme::draw_text(
            hdc,
            "Настройки эмулятора",
            RECT {
                left: 54,
                top: 0,
                right: 430,
                bottom: TITLEBAR_H,
            },
            theme::text_font(19, 500),
            theme::TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_NCCALCSIZE if wparam != 0 => 0,
            WM_NCHITTEST => {
                let mut point = windows_sys::Win32::Foundation::POINT {
                    x: (lparam & 0xFFFF) as i16 as i32,
                    y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
                };
                ScreenToClient(hwnd, &mut point);
                if point.y >= 0 && point.y < TITLEBAR_H && point.x < CLIENT_W - 60 {
                    return HTCAPTION as isize;
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_CREATE => {
                control(
                    hwnd,
                    "BUTTON",
                    "Быстрый запуск со снапшотом",
                    BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                    20,
                    64,
                    360,
                    32,
                    QUICK_BOOT,
                );
                label(hwnd, "Производительность", 20, 108, 260);
                label(hwnd, "ОЗУ, МБ", 20, 144, 170);
                control(
                    hwnd,
                    "EDIT",
                    "",
                    WS_BORDER | ES_NUMBER as u32 | WS_TABSTOP,
                    204,
                    140,
                    120,
                    30,
                    RAM_MB,
                );
                label(hwnd, "Число ядер", 20, 184, 170);
                control(
                    hwnd,
                    "EDIT",
                    "",
                    WS_BORDER | ES_NUMBER as u32 | WS_TABSTOP,
                    204,
                    180,
                    120,
                    30,
                    CPU_CORES,
                );
                label(hwnd, "Режим GPU", 20, 224, 170);
                let gpu = control(
                    hwnd,
                    "COMBOBOX",
                    "",
                    CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
                    204,
                    218,
                    300,
                    160,
                    GPU_MODE,
                );
                combo_add(gpu, "host: аппаратный GPU");
                combo_add(gpu, "auto: автоматически");
                label(hwnd, "Масштаб анимаций", 20, 264, 170);
                let animation = control(
                    hwnd,
                    "COMBOBOX",
                    "",
                    CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
                    204,
                    258,
                    300,
                    160,
                    ANIMATION_SCALE,
                );
                combo_add(animation, "1,0: системные");
                combo_add(animation, "0,5: ускоренные");
                combo_add(animation, "0: выключены");
                label(hwnd, "Клавиатура scrcpy", 20, 304, 170);
                let keyboard = control(
                    hwnd,
                    "COMBOBOX",
                    "",
                    CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
                    204,
                    298,
                    300,
                    160,
                    KEYBOARD_MODE,
                );
                combo_add(keyboard, "стандартная (sdk)");
                combo_add(keyboard, "uhid (физическая)");
                label(hwnd, "Папка AVD", 20, 344, 170);
                control(
                    hwnd,
                    "EDIT",
                    "",
                    WS_BORDER | ES_AUTOHSCROLL as u32 | WS_TABSTOP,
                    204,
                    340,
                    300,
                    30,
                    AVD_HOME,
                );
                control(
                    hwnd,
                    "STATIC",
                    "Изменения применяются при следующем запуске эмулятора",
                    0,
                    20,
                    382,
                    480,
                    20,
                    0,
                );
                control(
                    hwnd,
                    "BUTTON",
                    "Сохранить",
                    WS_TABSTOP,
                    340,
                    408,
                    140,
                    42,
                    SAVE,
                );
                control(
                    hwnd,
                    "BUTTON",
                    "Отмена",
                    WS_TABSTOP,
                    208,
                    408,
                    120,
                    42,
                    CANCEL,
                );
                control(
                    hwnd,
                    "BUTTON",
                    "Закрыть",
                    WS_TABSTOP,
                    CLIENT_W - 12 - 30,
                    10,
                    30,
                    30,
                    SETTINGS_CLOSE,
                );
                fill(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint_settings(hwnd);
                0
            }
            WM_COMMAND => {
                match wparam & 0xffff {
                    x if x == SAVE as usize => save(hwnd),
                    x if x == CANCEL as usize || x == 2 => close(hwnd),
                    x if x == SETTINGS_CLOSE as usize => close(hwnd),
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

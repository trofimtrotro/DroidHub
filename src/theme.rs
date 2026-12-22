use crate::gfx::{self, PointF};
use std::collections::HashMap;
use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{
    SetWindowTheme, DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, ODT_BUTTON,
    WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const CANVAS: u32 = rgb(13, 19, 16);
pub const SURFACE: u32 = rgb(22, 32, 27);
pub const CONTROL: u32 = rgb(26, 38, 32);
pub const RAISED: u32 = rgb(32, 48, 41);
pub const SURFACE_HOVER: u32 = rgb(38, 56, 48);
pub const SURFACE_PRESSED: u32 = rgb(44, 64, 55);
pub const OUTLINE: u32 = rgb(50, 70, 60);
pub const TEXT: u32 = rgb(227, 234, 229);
pub const TEXT_SECONDARY: u32 = rgb(193, 204, 197);
pub const TEXT_MUTED: u32 = rgb(156, 170, 161);
pub const ACCENT: u32 = rgb(134, 224, 174);
pub const ACCENT_HOVER: u32 = rgb(154, 232, 188);
pub const ACCENT_PRESSED: u32 = rgb(114, 207, 160);
pub const ON_ACCENT: u32 = rgb(6, 48, 30);
pub const ERROR: u32 = rgb(242, 184, 181);
pub const ERROR_SURFACE: u32 = rgb(51, 33, 37);
pub const ERROR_HOVER: u32 = rgb(61, 40, 44);
pub const ON_SURFACE_DISABLED: u32 = rgb(111, 128, 118);

const ROBOTO_REGULAR: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
const ROBOTO_MEDIUM: &[u8] = include_bytes!("../assets/Roboto-Medium.ttf");
const ROBOTO_BOLD: &[u8] = include_bytes!("../assets/Roboto-Bold.ttf");

const SUBCLASS_ID: usize = 0xD201;
const BUTTON_STATE_PROP: windows_sys::core::PCWSTR = windows_sys::core::w!("DroidHub.ButtonState");

pub const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | ((green as u32) << 8) | ((blue as u32) << 16)
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    PrimaryHome,
    Secondary,
    SecondaryTune,
    SecondaryInstall,
    DangerStop,
    Tile,
    WinMin,
    WinMax,
    WinClose,
    Link,
    Push,
    Check,
}

struct ButtonState {
    kind: ButtonKind,
    hovered: bool,
    checked: bool,
    icon: HICON,
}

static BACKGROUND_BRUSH: OnceLock<isize> = OnceLock::new();
static SURFACE_BRUSH: OnceLock<isize> = OnceLock::new();
static FONT_CACHE: OnceLock<Mutex<HashMap<(i32, i32), isize>>> = OnceLock::new();

pub fn background_brush() -> HBRUSH {
    *BACKGROUND_BRUSH.get_or_init(|| unsafe { CreateSolidBrush(CANVAS) } as isize) as HBRUSH
}

fn surface_brush() -> HBRUSH {
    *SURFACE_BRUSH.get_or_init(|| unsafe { CreateSolidBrush(SURFACE) } as isize) as HBRUSH
}

pub fn text_font(size_px: i32, weight: i32) -> HFONT {
    let cache = FONT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap();
    if let Some(handle) = guard.get(&(size_px, weight)) {
        return *handle as HFONT;
    }
    let handle = unsafe {
        CreateFontW(
            -size_px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            wide("Roboto").as_ptr(),
        )
    };
    guard.insert((size_px, weight), handle as isize);
    handle
}

pub fn font() -> HFONT {
    text_font(13, 400)
}

pub fn app_icon(small: bool) -> HICON {
    unsafe {
        let instance = GetModuleHandleW(null());
        let (cx, cy) = if small {
            (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON))
        } else {
            (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON))
        };
        let icon = LoadImageW(
            instance,
            1 as *const u16,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        ) as HICON;
        if icon.is_null() {
            LoadIconW(null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

pub fn init() {
    gfx::init();
    unsafe {
        let mut count = 0u32;
        for bytes in [ROBOTO_REGULAR, ROBOTO_MEDIUM, ROBOTO_BOLD] {
            AddFontMemResourceEx(
                bytes.as_ptr() as *const c_void,
                bytes.len() as u32,
                null(),
                &mut count,
            );
        }
        let uxtheme = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if !uxtheme.is_null() {
            let address = GetProcAddress(uxtheme, 135usize as *const u8);
            if let Some(address) = address {
                let set_preferred: unsafe extern "system" fn(i32) -> i32 =
                    std::mem::transmute(address);
                set_preferred(1);
            }
        }
    }
}

pub fn apply(hwnd: HWND) {
    unsafe {
        let enabled = 1i32;
        if DwmSetWindowAttribute(hwnd, 20, &enabled as *const _ as *const c_void, 4) < 0 {
            DwmSetWindowAttribute(hwnd, 19, &enabled as *const _ as *const c_void, 4);
        }
        let round = 2i32;
        DwmSetWindowAttribute(hwnd, 33, &round as *const _ as *const c_void, 4);
        EnumChildWindows(hwnd, Some(apply_child), 0);
        SetWindowTheme(hwnd, wide("DarkMode_Explorer").as_ptr(), null());
    }
}

unsafe extern "system" fn apply_child(hwnd: HWND, _param: LPARAM) -> i32 {
    unsafe {
        SendMessageW(hwnd, WM_SETFONT, font() as WPARAM, 1);
        let mut class = [0u16; 32];
        GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class);
        if class.starts_with("EDIT") || class.starts_with("COMBOBOX") || class.starts_with("STATIC") {
            SetWindowTheme(hwnd, wide("DarkMode_Explorer").as_ptr(), null());
        }
    }
    1
}

pub fn control_color(message: u32, wparam: WPARAM) -> Option<LRESULT> {
    let brush = match message {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => background_brush(),
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => surface_brush(),
        _ => return None,
    };
    unsafe {
        SetTextColor(wparam as HDC, TEXT);
        SetBkColor(
            wparam as HDC,
            if message == WM_CTLCOLOREDIT || message == WM_CTLCOLORLISTBOX {
                SURFACE
            } else {
                CANVAS
            },
        );
        SetBkMode(wparam as HDC, TRANSPARENT as i32);
    }
    Some(brush as LRESULT)
}

pub fn draw_text(
    hdc: HDC,
    text: &str,
    rect: RECT,
    font: HFONT,
    color: u32,
    format: u32,
) -> i32 {
    unsafe {
        let mut text_rect = rect;
        SelectObject(hdc, font as HGDIOBJ);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let units: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(
            hdc,
            units.as_ptr(),
            units.len() as i32,
            &mut text_rect,
            format,
        )
    }
}

pub fn text_width(hdc: HDC, text: &str, font: HFONT) -> i32 {
    unsafe {
        SelectObject(hdc, font as HGDIOBJ);
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut size: SIZE = zeroed();
        GetTextExtentPoint32W(hdc, units.as_ptr(), units.len() as i32, &mut size);
        size.cx
    }
}

pub fn register_button(hwnd: HWND, kind: ButtonKind) {
    register_button_with_icon(hwnd, kind, null_mut());
}

pub fn register_button_with_icon(hwnd: HWND, kind: ButtonKind, icon: HICON) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !0xF) | BS_OWNERDRAW as isize);
        SetWindowTheme(hwnd, null(), null());
        let state = Box::new(ButtonState {
            kind,
            hovered: false,
            checked: false,
            icon,
        });
        let data = Box::into_raw(state);
        if SetPropW(hwnd, BUTTON_STATE_PROP, data as HANDLE) == 0
            || SetWindowSubclass(hwnd, Some(button_subclass), SUBCLASS_ID, data as usize) == 0
        {
            RemovePropW(hwnd, BUTTON_STATE_PROP);
            drop(Box::from_raw(data));
            crate::log_line!("SetWindowSubclass не удался для HWND {:?}", hwnd);
        }
    }
}

pub fn set_button_checked(hwnd: HWND, checked: bool) {
    unsafe {
        if let Some(state) = button_state(hwnd) {
            (*state).checked = checked;
        }
        SendMessageW(hwnd, BM_SETCHECK, checked as usize, 0);
        InvalidateRect(hwnd, null(), 1);
    }
}

pub fn button_checked(hwnd: HWND) -> bool {
    unsafe { button_state(hwnd).is_some_and(|state| (*state).checked) }
}

unsafe fn button_state(hwnd: HWND) -> Option<*mut ButtonState> {
    let data = unsafe { GetPropW(hwnd, BUTTON_STATE_PROP) } as *mut ButtonState;
    (!data.is_null()).then_some(data)
}

unsafe extern "system" fn button_subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let mut invalidate = false;
    unsafe {
        let state = &mut *(data as *mut ButtonState);
        match message {
            WM_MOUSEMOVE => {
                if !state.hovered {
                    state.hovered = true;
                    let mut track: TRACKMOUSEEVENT = zeroed();
                    track.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                    track.dwFlags = TME_LEAVE;
                    track.hwndTrack = hwnd;
                    TrackMouseEvent(&mut track);
                    invalidate = true;
                }
            }
            WM_MOUSELEAVE => {
                state.hovered = false;
                invalidate = true;
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN | WM_KEYUP | WM_KILLFOCUS | WM_SETFOCUS => {
                invalidate = true;
            }
            _ => {}
        }
        if invalidate {
            InvalidateRect(hwnd, null(), 0);
        }
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(button_subclass), SUBCLASS_ID);
            RemovePropW(hwnd, BUTTON_STATE_PROP);
            let state = Box::from_raw(data as *mut ButtonState);
            if !state.icon.is_null() {
                DestroyIcon(state.icon);
            }
            drop(state);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

fn fill_bg(dc: HDC, rect: &RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, rect, brush);
        DeleteObject(brush as HGDIOBJ);
    }
}

fn button_label(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

fn draw_glyph(dc: HDC, kind: ButtonKind, cx: i32, cy: i32, color: u32) {
    gfx::paint(dc, |c| match kind {
        ButtonKind::PrimaryHome => {
            let x = cx as f32;
            let y = cy as f32;
            c.fill_polygon(
                &[
                    PointF { x: x - 9.0, y: y - 1.0 },
                    PointF { x, y: y - 9.5 },
                    PointF { x: x + 9.0, y: y - 1.0 },
                    PointF { x: x + 6.8, y: y - 1.0 },
                    PointF { x: x + 6.8, y: y + 8.0 },
                    PointF { x: x + 1.8, y: y + 8.0 },
                    PointF { x: x + 1.8, y: y + 3.2 },
                    PointF { x: x - 1.8, y: y + 3.2 },
                    PointF { x: x - 1.8, y: y + 8.0 },
                    PointF { x: x - 6.8, y: y + 8.0 },
                    PointF { x: x - 6.8, y: y - 1.0 },
                ],
                color,
            );
        }
        ButtonKind::SecondaryTune => {
            let x = cx as f32;
            let y = cy as f32;
            c.fill_round_rect(x - 8.0, y - 4.9, 6.5, 1.8, 0.9, color);
            c.fill_circle(x - 0.5, y - 4.0, 2.2, color);
            c.fill_round_rect(x + 3.2, y - 4.9, 4.8, 1.8, 0.9, color);
            c.fill_round_rect(x - 8.0, y - 0.9, 3.2, 1.8, 0.9, color);
            c.fill_circle(x - 3.2, y, 2.2, color);
            c.fill_round_rect(x + 0.5, y - 0.9, 7.5, 1.8, 0.9, color);
            c.fill_round_rect(x - 8.0, y + 3.1, 6.5, 1.8, 0.9, color);
            c.fill_circle(x - 0.5, y + 4.0, 2.2, color);
            c.fill_round_rect(x + 3.2, y + 3.1, 4.8, 1.8, 0.9, color);
        }
        ButtonKind::SecondaryInstall => {
            let x = cx as f32;
            let y = cy as f32;
            c.fill_polygon(
                &[
                    PointF { x: x - 1.2, y: y - 8.5 },
                    PointF { x: x + 1.2, y: y - 8.5 },
                    PointF { x: x + 1.2, y: y - 0.8 },
                    PointF { x: x + 4.8, y: y - 4.4 },
                    PointF { x: x + 6.5, y: y - 2.7 },
                    PointF { x, y: y + 3.8 },
                    PointF { x: x - 6.5, y: y - 2.7 },
                    PointF { x: x - 4.8, y: y - 4.4 },
                    PointF { x: x - 1.2, y: y - 0.8 },
                ],
                color,
            );
            c.fill_round_rect(x - 7.0, y + 6.6, 14.0, 2.0, 1.0, color);
        }
        ButtonKind::DangerStop => {
            let x = cx as f32;
            let y = cy as f32;
            c.fill_round_rect(x - 5.5, y - 5.5, 11.0, 11.0, 2.5, color);
        }
        _ => {}
    });
}

pub fn draw_item(lparam: LPARAM) -> bool {
    unsafe {
        let item = &*(lparam as *const DRAWITEMSTRUCT);
        if item.CtlType != ODT_BUTTON {
            return false;
        }
        let (kind, hovered, checked, icon) = button_state(item.hwndItem)
            .map(|state| ((*state).kind, (*state).hovered, (*state).checked, (*state).icon))
            .unwrap_or((ButtonKind::Push, false, false, null_mut()));
        let disabled = item.itemState & ODS_DISABLED != 0;
        let selected = item.itemState & ODS_SELECTED != 0;
        let focused = item.itemState & ODS_FOCUS != 0;
        let label = button_label(item.hwndItem);
        with_buffered(item.hwndItem, item.hDC, item.rcItem, |dc, rect| {
            let x = rect.left as f32;
            let y = rect.top as f32;
            let w = (rect.right - rect.left) as f32;
            let h = (rect.bottom - rect.top) as f32;
            let cx = rect.left + (rect.right - rect.left) / 2;
            let cy = rect.top + (rect.bottom - rect.top) / 2;

            match kind {
                ButtonKind::Tile => {
                    fill_bg(dc, &rect, SURFACE);
                    if !disabled && (hovered || selected) {
                        gfx::paint(dc, |c| {
                            let fill = if selected { SURFACE_PRESSED } else { RAISED };
                            c.fill_round_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 14.0, fill);
                        });
                    }
                    if !icon.is_null() {
                        let size = 50;
                        let ix = cx - size / 2;
                        let iy = rect.top + 8;
                        DrawIconEx(dc, ix, iy, icon, size, size, 0, null_mut(), DI_NORMAL);
                    }
                    let text_rect = RECT {
                        left: rect.left + 2,
                        top: rect.top + 64,
                        right: rect.right - 2,
                        bottom: rect.bottom - 2,
                    };
                    draw_text(
                        dc,
                        &label,
                        text_rect,
                        text_font(12, 400),
                        if disabled { TEXT_MUTED } else { TEXT_SECONDARY },
                        DT_CENTER | DT_TOP | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    if focused {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 12.0, 1.5, ACCENT);
                        });
                    }
                }
                ButtonKind::WinMin | ButtonKind::WinMax | ButtonKind::WinClose => {
                    fill_bg(dc, &rect, CANVAS);
                    let close_hover = kind == ButtonKind::WinClose && hovered && !disabled;
                    if hovered || selected {
                        gfx::paint(dc, |c| {
                            let fill = if close_hover {
                                ERROR_SURFACE
                            } else if selected {
                                SURFACE_PRESSED
                            } else {
                                RAISED
                            };
                            c.fill_round_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 8.0, fill);
                        });
                    }
                    let color = if close_hover { ERROR } else if hovered { TEXT } else { TEXT_MUTED };
                    gfx::paint(dc, |c| match kind {
                        ButtonKind::WinMin => {
                            c.draw_line((cx - 6) as f32, cy as f32, (cx + 6) as f32, cy as f32, 2.0, color);
                        }
                        ButtonKind::WinMax => {
                            c.stroke_round_rect((cx - 5) as f32, (cy - 5) as f32, 10.0, 10.0, 1.0, 1.7, color);
                        }
                        ButtonKind::WinClose => {
                            let r = 5.0;
                            c.draw_line(cx as f32 - r, cy as f32 - r, cx as f32 + r, cy as f32 + r, 2.0, color);
                            c.draw_line(cx as f32 + r, cy as f32 - r, cx as f32 - r, cy as f32 + r, 2.0, color);
                        }
                        _ => {}
                    });
                    if focused {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 1.5, y + 1.5, w - 3.0, h - 3.0, 8.0, 1.5, ACCENT);
                        });
                    }
                }
                ButtonKind::Primary | ButtonKind::PrimaryHome => {
                    fill_bg(dc, &rect, CANVAS);
                    let fill = if disabled {
                        CONTROL
                    } else if selected {
                        ACCENT_PRESSED
                    } else if hovered {
                        ACCENT_HOVER
                    } else {
                        ACCENT
                    };
                    let radius = h / 2.0;
                    gfx::paint(dc, |c| {
                        c.fill_round_rect(x, y, w, h, radius, fill);
                    });
                    let text_color = if disabled { ON_SURFACE_DISABLED } else { ON_ACCENT };
                    let font = text_font(15, 500);
                    let text_w = text_width(dc, &label, font);
                    let has_icon = kind == ButtonKind::PrimaryHome;
                    let icon_w = if has_icon { 19 } else { 0 };
                    let gap = if has_icon { 9 } else { 0 };
                    let total = icon_w + gap + text_w;
                    let start = cx - total / 2;
                    if has_icon {
                        draw_glyph(dc, kind, start + icon_w / 2, cy, text_color);
                    }
                    let text_rect = RECT {
                        left: start + icon_w + gap,
                        top: rect.top,
                        right: rect.right - 4,
                        bottom: rect.bottom,
                    };
                    draw_text(dc, &label, text_rect, font, text_color, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                    if focused && !disabled {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, radius - 2.0, 2.0, ON_ACCENT);
                        });
                    }
                }
                ButtonKind::Secondary | ButtonKind::SecondaryTune | ButtonKind::SecondaryInstall | ButtonKind::Push => {
                    fill_bg(dc, &rect, CANVAS);
                    let fill = if disabled {
                        CONTROL
                    } else if selected {
                        SURFACE_PRESSED
                    } else if hovered {
                        SURFACE_HOVER
                    } else {
                        CONTROL
                    };
                    gfx::paint(dc, |c| {
                        c.fill_round_rect(x, y, w, h, 12.0, fill);
                    });
                    let text_color = if disabled { ON_SURFACE_DISABLED } else { TEXT };
                    let icon_color = if disabled { ON_SURFACE_DISABLED } else { TEXT_MUTED };
                    let font = text_font(13, 500);
                    let has_icon = matches!(kind, ButtonKind::SecondaryTune | ButtonKind::SecondaryInstall);
                    let text_w = text_width(dc, &label, font);
                    let icon_w = if has_icon { 16 } else { 0 };
                    let gap = if has_icon { 7 } else { 0 };
                    let total = icon_w + gap + text_w;
                    let start = cx - total / 2;
                    if has_icon {
                        draw_glyph(dc, kind, start + icon_w / 2, cy, icon_color);
                    }
                    let text_rect = RECT {
                        left: start + icon_w + gap,
                        top: rect.top,
                        right: rect.right - 4,
                        bottom: rect.bottom,
                    };
                    draw_text(dc, &label, text_rect, font, text_color, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                    if focused && !disabled {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 10.0, 2.0, ACCENT);
                        });
                    }
                }
                ButtonKind::DangerStop => {
                    fill_bg(dc, &rect, CANVAS);
                    let fill = if disabled {
                        CONTROL
                    } else if selected {
                        ERROR_HOVER
                    } else if hovered {
                        ERROR_HOVER
                    } else {
                        ERROR_SURFACE
                    };
                    gfx::paint(dc, |c| {
                        c.fill_round_rect(x, y, w, h, 12.0, fill);
                    });
                    let color = if disabled { ON_SURFACE_DISABLED } else { ERROR };
                    let font = text_font(13, 500);
                    let text_w = text_width(dc, &label, font);
                    let total = 16 + 7 + text_w;
                    let start = cx - total / 2;
                    draw_glyph(dc, kind, start + 8, cy, color);
                    let text_rect = RECT {
                        left: start + 23,
                        top: rect.top,
                        right: rect.right - 4,
                        bottom: rect.bottom,
                    };
                    draw_text(dc, &label, text_rect, font, color, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                    if focused && !disabled {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 10.0, 2.0, ERROR);
                        });
                    }
                }
                ButtonKind::Link => {
                    fill_bg(dc, &rect, CANVAS);
                    if hovered && !disabled {
                        gfx::paint(dc, |c| {
                            c.fill_round_rect(x, y, w, h, 6.0, CONTROL);
                        });
                    }
                    let color = if disabled {
                        ON_SURFACE_DISABLED
                    } else if hovered {
                        TEXT
                    } else {
                        TEXT_SECONDARY
                    };
                    draw_text(
                        dc,
                        &label,
                        rect,
                        text_font(13, 500),
                        color,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    if focused && !disabled {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 1.5, y + 1.5, w - 3.0, h - 3.0, 6.0, 1.5, ACCENT);
                        });
                    }
                }
                ButtonKind::Check => {
                    fill_bg(dc, &rect, CANVAS);
                    if hovered && !disabled {
                        gfx::paint(dc, |c| {
                            c.fill_round_rect(x, y, w, h, 10.0, CONTROL);
                        });
                    }
                    let track_x = x + 4.0;
                    let track_y = cy as f32 - 10.0;
                    gfx::paint(dc, |c| {
                        let track = if disabled {
                            OUTLINE
                        } else if checked {
                            ACCENT
                        } else if hovered {
                            SURFACE_HOVER
                        } else {
                            OUTLINE
                        };
                        c.fill_round_rect(track_x, track_y, 36.0, 20.0, 10.0, track);
                        let thumb_color = if disabled {
                            TEXT_MUTED
                        } else if checked {
                            ON_ACCENT
                        } else {
                            TEXT_MUTED
                        };
                        let thumb_x = if checked { track_x + 26.0 } else { track_x + 10.0 };
                        c.fill_circle(thumb_x, track_y + 10.0, 6.5, thumb_color);
                    });
                    let text_rect = RECT {
                        left: rect.left + 48,
                        top: rect.top,
                        right: rect.right - 4,
                        bottom: rect.bottom,
                    };
                    draw_text(
                        dc,
                        &label,
                        text_rect,
                        text_font(13, 400),
                        if disabled { TEXT_MUTED } else { TEXT },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    if focused && !disabled {
                        gfx::paint(dc, |c| {
                            c.stroke_round_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 8.0, 1.5, ACCENT);
                        });
                    }
                }
            }
        });
        true
    }
}

pub fn with_buffered(hwnd: HWND, target: HDC, rect: RECT, paint: impl FnOnce(HDC, RECT)) {
    unsafe {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return;
        }
        let dc = CreateCompatibleDC(target);
        let bitmap = CreateCompatibleBitmap(target, width, height);
        if dc.is_null() || bitmap.is_null() {
            if !dc.is_null() {
                DeleteDC(dc);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap as HGDIOBJ);
            }
            return;
        }
        let previous = SelectObject(dc, bitmap as HGDIOBJ);
        SetViewportOrgEx(dc, -rect.left, -rect.top, null_mut());
        paint(dc, rect);
        BitBlt(target, rect.left, rect.top, width, height, dc, rect.left, rect.top, SRCCOPY);
        SelectObject(dc, previous);
        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(dc);
        let _ = hwnd;
    }
}

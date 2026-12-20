use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{
    SetWindowTheme, DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, ODT_BUTTON,
    WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const BACKGROUND: u32 = rgb(25, 29, 36);
pub const SURFACE: u32 = rgb(35, 41, 50);
pub const SURFACE_HOVER: u32 = rgb(47, 56, 66);
pub const SURFACE_PRESSED: u32 = rgb(57, 67, 78);
pub const BORDER: u32 = rgb(70, 80, 91);
pub const TEXT: u32 = rgb(236, 241, 245);
pub const TEXT_MUTED: u32 = rgb(154, 165, 175);
pub const ACCENT: u32 = rgb(52, 211, 153);

const SUBCLASS_ID: usize = 0xD201;
const BUTTON_STATE_PROP: windows_sys::core::PCWSTR = windows_sys::core::w!("DroidLite.ButtonState");

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | ((green as u32) << 8) | ((blue as u32) << 16)
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Push,
    Check,
    Radio,
    Tile,
}

struct ButtonState {
    kind: ButtonKind,
    hovered: bool,
    checked: bool,
    icon: HICON,
}

static BACKGROUND_BRUSH: OnceLock<isize> = OnceLock::new();
static SURFACE_BRUSH: OnceLock<isize> = OnceLock::new();
static BORDER_BRUSH: OnceLock<isize> = OnceLock::new();
static ACCENT_BRUSH: OnceLock<isize> = OnceLock::new();
static FONT: OnceLock<isize> = OnceLock::new();
static TITLE_FONT: OnceLock<isize> = OnceLock::new();

pub fn background_brush() -> HBRUSH {
    *BACKGROUND_BRUSH.get_or_init(|| unsafe { CreateSolidBrush(BACKGROUND) } as isize) as HBRUSH
}

fn surface_brush() -> HBRUSH {
    *SURFACE_BRUSH.get_or_init(|| unsafe { CreateSolidBrush(SURFACE) } as isize) as HBRUSH
}

fn border_brush() -> HBRUSH {
    *BORDER_BRUSH.get_or_init(|| unsafe { CreateSolidBrush(BORDER) } as isize) as HBRUSH
}

fn accent_brush() -> HBRUSH {
    *ACCENT_BRUSH.get_or_init(|| unsafe { CreateSolidBrush(ACCENT) } as isize) as HBRUSH
}

pub fn font() -> HFONT {
    *FONT.get_or_init(|| unsafe {
        CreateFontW(
            -16, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        ) as isize
    }) as HFONT
}

pub fn title_font() -> HFONT {
    *TITLE_FONT.get_or_init(|| unsafe {
        CreateFontW(
            -24, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        ) as isize
    }) as HFONT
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
    unsafe {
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
        SetBkColor(wparam as HDC, if message == WM_CTLCOLOREDIT || message == WM_CTLCOLORLISTBOX { SURFACE } else { BACKGROUND });
        SetBkMode(wparam as HDC, TRANSPARENT as i32);
    }
    Some(brush as LRESULT)
}

pub fn register_button(hwnd: HWND, kind: ButtonKind) {
    register_button_with_icon(hwnd, kind, null_mut());
}

pub fn register_button_with_icon(hwnd: HWND, kind: ButtonKind, icon: HICON) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !0xF) | BS_OWNERDRAW as isize);
        SetWindowTheme(hwnd, null(), null());
        let state = Box::new(ButtonState { kind, hovered: false, checked: false, icon });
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
    }
    unsafe {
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
                    if std::env::var_os("DROIDLITE_UI_DEBUG").is_some() {
                        crate::log_line!("UI hover enter {:?}", hwnd);
                    }
                    let mut track: TRACKMOUSEEVENT = zeroed();
                    track.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                    track.dwFlags = TME_LEAVE;
                    track.hwndTrack = hwnd;
                    TrackMouseEvent(&mut track);
                    invalidate = true;
                }
            }
            WM_MOUSELEAVE => {
                if std::env::var_os("DROIDLITE_UI_DEBUG").is_some() {
                    crate::log_line!("UI hover leave {:?}", hwnd);
                }
                state.hovered = false;
                invalidate = true;
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN | WM_KEYUP | WM_KILLFOCUS | WM_SETFOCUS => {
                invalidate = true;
            }
            _ => {}
        }
        if invalidate {
            InvalidateRect(hwnd, null(), 1);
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
        with_buffered(item.hwndItem, item.hDC, item.rcItem, |dc, rect| {
            if kind == ButtonKind::Tile {
                let fill = if hovered && !disabled { SURFACE_HOVER } else { BACKGROUND };
                let brush = CreateSolidBrush(fill);
                FillRect(dc, &rect, brush);
                DeleteObject(brush as HGDIOBJ);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, if disabled { TEXT_MUTED } else { TEXT });
                SelectObject(dc, font() as HGDIOBJ);
                let icon_size = 48;
                let top = if !icon.is_null() {
                    let x = rect.left + ((rect.right - rect.left) - icon_size) / 2;
                    let y = rect.top + 8;
                    DrawIconEx(dc, x, y, icon, icon_size, icon_size, 0, null_mut(), DI_NORMAL);
                    y + icon_size + 4
                } else {
                    rect.top + 8
                };
                let mut text_rect = RECT {
                    left: rect.left + 4,
                    top,
                    right: rect.right - 4,
                    bottom: rect.bottom - 4,
                };
                let mut text = [0u16; 256];
                let length = GetWindowTextW(item.hwndItem, text.as_mut_ptr(), text.len() as i32);
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    length,
                    &mut text_rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                if focused {
                    let mut focus = rect;
                    focus.left += 3;
                    focus.top += 3;
                    focus.right -= 3;
                    focus.bottom -= 3;
                    DrawFocusRect(dc, &focus);
                }
                return;
            }
            let fill = if kind == ButtonKind::Push {
                if disabled { SURFACE } else if selected { SURFACE_PRESSED } else if hovered { SURFACE_HOVER } else { SURFACE }
            } else if hovered && !disabled {
                SURFACE_HOVER
            } else {
                BACKGROUND
            };
            let brush = CreateSolidBrush(fill);
            FillRect(dc, &rect, brush);
            DeleteObject(brush as HGDIOBJ);
            if kind == ButtonKind::Push {
                FrameRect(dc, &rect, border_brush());
            }
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, if disabled { TEXT_MUTED } else { TEXT });
            SelectObject(dc, font() as HGDIOBJ);
            let mut text_rect = rect;
            if kind != ButtonKind::Push {
                draw_check_mark(dc, &rect, kind, checked, disabled);
                text_rect.left += 30;
            } else {
                text_rect.left += 8;
                text_rect.right -= 8;
            }
            let mut text = [0u16; 512];
            let length = GetWindowTextW(item.hwndItem, text.as_mut_ptr(), text.len() as i32);
            let format = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX
                | if kind == ButtonKind::Push { DT_CENTER } else { 0 };
            DrawTextW(dc, text.as_ptr(), length, &mut text_rect, format);
            if focused {
                let mut focus = rect;
                focus.left += 3;
                focus.top += 3;
                focus.right -= 3;
                focus.bottom -= 3;
                DrawFocusRect(dc, &focus);
            }
        });
        true
    }
}

unsafe fn draw_check_mark(dc: HDC, rect: &RECT, kind: ButtonKind, checked: bool, disabled: bool) {
    unsafe {
        let size = 14;
        let left = rect.left + 7;
        let top = rect.top + (rect.bottom - rect.top - size) / 2;
        let box_rect = RECT { left, top, right: left + size, bottom: top + size };
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let old_brush = SelectObject(dc, if checked { accent_brush() } else { surface_brush() } as HGDIOBJ);
        if kind == ButtonKind::Radio {
            Ellipse(dc, left, top, left + size, top + size);
        } else {
            Rectangle(dc, left, top, left + size, top + size);
        }
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        if kind == ButtonKind::Radio && !checked {
            let pen = CreatePen(PS_SOLID as i32, 1, if disabled { TEXT_MUTED } else { BORDER });
            let old_pen = SelectObject(dc, pen as HGDIOBJ);
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            Ellipse(dc, left, top, left + size, top + size);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(pen as HGDIOBJ);
        } else if kind == ButtonKind::Check && !checked {
            FrameRect(dc, &box_rect, border_brush());
        }
        if kind == ButtonKind::Check && checked {
            let pen = CreatePen(PS_SOLID as i32, 2, BACKGROUND);
            let old_pen = SelectObject(dc, pen as HGDIOBJ);
            MoveToEx(dc, left + 3, top + 7, null_mut());
            LineTo(dc, left + 6, top + 10);
            LineTo(dc, left + 11, top + 4);
            SelectObject(dc, old_pen);
            DeleteObject(pen as HGDIOBJ);
        }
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
            if !dc.is_null() { DeleteDC(dc); }
            if !bitmap.is_null() { DeleteObject(bitmap as HGDIOBJ); }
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

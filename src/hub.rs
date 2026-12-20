use crate::core::{self, OperationStage, RunState, UiEvent, WM_APP_EVENT};
use crate::theme::{self, ButtonKind};
use crate::{apk, launch, ui};
use std::ffi::{OsStr, OsString};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, HGDIOBJ, InvalidateRect,
    PAINTSTRUCT, UpdateWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLIENT_W: i32 = 520;
const CLIENT_H: i32 = 652;
const GRID_TOP: i32 = 208;
const TILE_W: i32 = 116;
const TILE_H: i32 = 92;
const TILE_GAP_X: i32 = 8;
const TILE_GAP_Y: i32 = 8;
const TILE_COLS: usize = 4;
const VISIBLE_ROWS: usize = 3;

const HUB_BTN_DESKTOP: i32 = 4001;
const HUB_BTN_SETTINGS: i32 = 4002;
const HUB_BTN_INSTALL: i32 = 4003;
const HUB_BTN_STOP: i32 = 4004;
const HUB_STATUS: i32 = 4010;
const HUB_PROGRESS_TEXT: i32 = 4011;
const HUB_PROGRESS_BAR: i32 = 4012;
const HUB_CANCEL: i32 = 4013;
const HUB_EMPTY: i32 = 4014;
const HUB_TILE_BASE: usize = 5000;
const HUB_ICON: i32 = 4050;

const MARQUEE_TIMER: usize = 0xD301;
const MARQUEE_CLASS: &str = "DroidLiteMarquee";
const SS_ICON_STYLE: u32 = 3;

static HUB_HWND: AtomicIsize = AtomicIsize::new(0);
static PROGRESS_BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static PROGRESS_ACTIVE: AtomicBool = AtomicBool::new(false);
static MARQUEE_ACTIVE: AtomicBool = AtomicBool::new(false);
static MARQUEE_PHASE: AtomicU32 = AtomicU32::new(0);
static SCROLL_ROW: AtomicI32 = AtomicI32::new(0);
static TILES: Mutex<Vec<Tile>> = Mutex::new(Vec::new());

struct Tile {
    hwnd: isize,
    package: String,
    index: usize,
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn set_control_text(hwnd: HWND, id: i32, text: &str) {
    unsafe {
        let control = GetDlgItem(hwnd, id);
        if !control.is_null() {
            SetWindowTextW(control, wide(text).as_ptr());
        }
    }
}

pub fn run(
    autostart: bool,
    initial_apks: Vec<PathBuf>,
    initial_launch: Option<String>,
) -> Result<(), String> {
    unsafe {
        theme::init();
        let instance = GetModuleHandleW(null());
        if instance.is_null() {
            return Err("GetModuleHandleW завершился с ошибкой".into());
        }
        let marquee_class = wide(MARQUEE_CLASS);
        let marquee = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(progress_bar_proc),
            lpszClassName: marquee_class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: theme::background_brush(),
            ..zeroed()
        };
        RegisterClassW(&marquee);
        let class_name = wide("DroidLiteHubWindow");
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(hub_proc),
            lpszClassName: class_name.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: theme::app_icon(false),
            hbrBackground: theme::background_brush(),
            ..zeroed()
        };
        if RegisterClassW(&class) == 0 {
            return Err("RegisterClassW завершился с ошибкой".into());
        }
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: CLIENT_W,
            bottom: CLIENT_H,
        };
        AdjustWindowRectEx(&mut rect, style, 0, 0);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide("DroidHub").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW завершился с ошибкой".into());
        }
        HUB_HWND.store(hwnd as isize, Ordering::Release);
        core::global().set_hwnd(hwnd);
        core::global().set_hub_visible(true);
        core::global().notify(UiEvent::StateChanged);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        let mut has_initial = false;
        for path in initial_apks {
            apk::submit(path);
            has_initial = true;
        }
        if let Some(package) = initial_launch {
            launch::submit(package);
            has_initial = true;
        }
        if autostart && !has_initial {
            core::open_desktop();
        }
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, null_mut(), 0, 0);
            if result == -1 {
                return Err("GetMessageW завершился с ошибкой".into());
            }
            if result == 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        Ok(())
    }
}

fn show_hub() {
    let hwnd = HUB_HWND.load(Ordering::Acquire) as HWND;
    if hwnd.is_null() {
        return;
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
    }
    core::global().set_hub_visible(true);
    update_controls(hwnd);
}

fn create_button(
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: i32,
    kind: ButtonKind,
) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE,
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
        theme::register_button(hwnd, kind);
        hwnd
    }
}

fn create_static(
    parent: HWND,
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
            wide("STATIC").as_ptr(),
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
        hwnd
    }
}

fn build_controls(hwnd: HWND) {
    unsafe {
        let instance = GetModuleHandleW(null());
        let icon = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | SS_ICON_STYLE,
            16,
            14,
            44,
            44,
            hwnd,
            HUB_ICON as HMENU,
            instance,
            null(),
        );
        SendMessageW(icon, STM_SETICON, theme::app_icon(false) as WPARAM, 0);

        let title = create_static(hwnd, "DroidHub", 0, 68, 12, 240, 34, 0);
        SendMessageW(title, WM_SETFONT, theme::title_font() as WPARAM, 1);
        create_static(hwnd, "Эмулятор остановлен", 0, 68, 46, 430, 20, HUB_STATUS);

        create_button(hwnd, "Рабочий стол", 16, 80, 122, 32, HUB_BTN_DESKTOP, ButtonKind::Push);
        create_button(hwnd, "Настройки", 146, 80, 94, 32, HUB_BTN_SETTINGS, ButtonKind::Push);
        create_button(hwnd, "Установить APK", 248, 80, 136, 32, HUB_BTN_INSTALL, ButtonKind::Push);
        let stop = create_button(hwnd, "Остановить", 392, 80, 110, 32, HUB_BTN_STOP, ButtonKind::Push);
        EnableWindow(stop, 0);

        create_static(hwnd, "", 0, 16, 120, 396, 42, HUB_PROGRESS_TEXT);
        let cancel = create_button(hwnd, "Отмена", 420, 120, 84, 26, HUB_CANCEL, ButtonKind::Push);
        ShowWindow(cancel, SW_HIDE);

        let bar = CreateWindowExW(
            0,
            wide(MARQUEE_CLASS).as_ptr(),
            null(),
            WS_CHILD,
            16,
            166,
            488,
            10,
            hwnd,
            HUB_PROGRESS_BAR as HMENU,
            instance,
            null(),
        );
        PROGRESS_BAR_HWND.store(bar as isize, Ordering::Release);
        ShowWindow(bar, SW_HIDE);

        create_static(hwnd, "Приложения", 0, 16, 184, 200, 20, 0);
        create_static(
            hwnd,
            "Пока нет приложений.\nПеретащите APK в окно или нажмите «Установить APK».",
            1,
            16,
            230,
            488,
            64,
            HUB_EMPTY,
        );
        create_static(hwnd, "Горячие клавиши в окне приложения:", 0, 16, 506, 488, 18, 0);
        create_static(
            hwnd,
            "Назад — Alt+B / ПКМ / Alt+Backspace\nДомой — Alt+H / СКМ\nНедавние — Alt+S\nПереключение языка — Ctrl+Space",
            0,
            16,
            526,
            488,
            80,
            0,
        );
        create_static(
            hwnd,
            "Установка: перетащите APK / APKM / XAPK / APKS в это окно",
            0,
            16,
            612,
            488,
            18,
            0,
        );
        DragAcceptFiles(hwnd, 1);
    }
}

fn refresh_tiles(hwnd: HWND) {
    unsafe {
        let old_tiles = std::mem::take(&mut *TILES.lock().unwrap());
        for tile in old_tiles {
            DestroyWindow(tile.hwnd as HWND);
        }
        let apps = crate::shortcuts::list();
        let total = apps.len();
        let icons_dir = core::global().root.join("icons");
        let instance = GetModuleHandleW(null());
        let mut tiles = Vec::new();
        for (index, app) in apps.into_iter().enumerate() {
            let id = HUB_TILE_BASE + index;
            let label = app
                .label
                .clone()
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| app.package.clone());
            let hwnd_tile = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(&label).as_ptr(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                TILE_W,
                TILE_H,
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
            SendMessageW(hwnd_tile, WM_SETFONT, theme::font() as WPARAM, 1);
            let icon_path = icons_dir.join(format!("{}.ico", app.package));
            if !icon_path.is_file() {
                let _ = crate::icon::fallback(&icon_path);
            }
            let icon = LoadImageW(
                null_mut(),
                wide(icon_path.as_os_str()).as_ptr(),
                IMAGE_ICON,
                48,
                48,
                LR_LOADFROMFILE | LR_DEFAULTCOLOR,
            ) as HICON;
            theme::register_button_with_icon(hwnd_tile, ButtonKind::Tile, icon);
            tiles.push(Tile {
                hwnd: hwnd_tile as isize,
                package: app.package,
                index,
            });
        }
        *TILES.lock().unwrap() = tiles;
        let rows = total.div_ceil(TILE_COLS);
        let max_scroll = rows.saturating_sub(VISIBLE_ROWS) as i32;
        if SCROLL_ROW.load(Ordering::Relaxed) > max_scroll {
            SCROLL_ROW.store(max_scroll, Ordering::Relaxed);
        }
        layout_tiles();
        let empty = GetDlgItem(hwnd, HUB_EMPTY);
        if !empty.is_null() {
            ShowWindow(empty, if total == 0 { SW_SHOW } else { SW_HIDE });
        }
    }
}

fn layout_tiles() {
    let scroll = SCROLL_ROW.load(Ordering::Relaxed) as usize;
    let tiles = TILES.lock().unwrap();
    for tile in tiles.iter() {
        let row = tile.index / TILE_COLS;
        let col = tile.index % TILE_COLS;
        let hwnd = tile.hwnd as HWND;
        if row < scroll || row >= scroll + VISIBLE_ROWS {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
            continue;
        }
        let x = 16 + (col as i32) * (TILE_W + TILE_GAP_X);
        let y = GRID_TOP + ((row - scroll) as i32) * (TILE_H + TILE_GAP_Y);
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                x,
                y,
                TILE_W,
                TILE_H,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

fn update_controls(hwnd: HWND) {
    let core = core::global();
    let state = core.run_state();
    let status = match state {
        RunState::Stopped => "Эмулятор остановлен",
        RunState::Starting => "Запуск эмулятора…",
        RunState::Running => {
            if core.desktop_visible() {
                "Эмулятор работает · рабочий стол открыт"
            } else {
                "Эмулятор работает"
            }
        }
        RunState::Stopping => "Остановка и сохранение состояния…",
    };
    set_control_text(hwnd, HUB_STATUS, status);
    unsafe {
        let stop = GetDlgItem(hwnd, HUB_BTN_STOP);
        if !stop.is_null() {
            EnableWindow(stop, matches!(state, RunState::Starting | RunState::Running) as i32);
        }
    }
}

fn progress_text(stage: OperationStage, detail: String) -> String {
    if stage == OperationStage::SavingState {
        return format!("Сохранение состояния…\n{detail}");
    }
    let label = match stage {
        OperationStage::Starting => "Запуск эмулятора…",
        OperationStage::WaitingBoot => "Ожидание загрузки Android…",
        OperationStage::Installing => "Установка пакета…",
        OperationStage::Launching => "Запуск приложения…",
        OperationStage::SavingState => unreachable!(),
    };
    let mut text = label.to_string();
    if !detail.is_empty() {
        text.push('\n');
        text.push_str(&detail);
    }
    text
}

fn show_progress(hwnd: HWND, stage: OperationStage, detail: String) {
    PROGRESS_ACTIVE.store(true, Ordering::Release);
    set_control_text(hwnd, HUB_PROGRESS_TEXT, &progress_text(stage, detail));
    let bar = PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND;
    unsafe {
        if !bar.is_null() {
            ShowWindow(bar, SW_SHOW);
        }
        start_marquee(bar);
        let cancel = GetDlgItem(hwnd, HUB_CANCEL);
        let saving = stage == OperationStage::SavingState;
        EnableWindow(cancel, !saving as i32);
        ShowWindow(cancel, SW_SHOW);
    }
}

fn hide_progress(hwnd: HWND) {
    PROGRESS_ACTIVE.store(false, Ordering::Release);
    let bar = PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND;
    stop_marquee(bar);
    unsafe {
        if !bar.is_null() {
            ShowWindow(bar, SW_HIDE);
        }
        let cancel = GetDlgItem(hwnd, HUB_CANCEL);
        if !cancel.is_null() {
            ShowWindow(cancel, SW_HIDE);
        }
    }
    set_control_text(hwnd, HUB_PROGRESS_TEXT, "");
    update_controls(hwnd);
}

fn choose_apk(hwnd: HWND) {
    unsafe {
        let title = wide("Выберите APK или набор сплитов");
        let filter: Vec<u16> = "Пакеты Android (*.apk;*.apkm;*.xapk;*.apks)\0*.apk;*.apkm;*.xapk;*.apks\0Все файлы (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let mut file = vec![0u16; 32768];
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = hwnd;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.lpstrTitle = title.as_ptr();
        dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_EXPLORER;
        if GetOpenFileNameW(&mut dialog) != 0 {
            let length = file.iter().position(|unit| *unit == 0).unwrap_or(file.len());
            let path = PathBuf::from(OsString::from_wide(&file[..length]));
            apk::submit(path);
        }
    }
}

fn handle_drop(hdrop: HDROP) {
    unsafe {
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, null_mut(), 0);
        for index in 0..count {
            let length = DragQueryFileW(hdrop, index, null_mut(), 0) as usize;
            if length == 0 {
                continue;
            }
            let mut buffer = vec![0u16; length + 2];
            let copied = DragQueryFileW(hdrop, index, buffer.as_mut_ptr(), buffer.len() as u32) as usize;
            buffer.truncate(copied);
            let path = PathBuf::from(OsString::from_wide(&buffer));
            apk::submit(path);
        }
        DragFinish(hdrop);
    }
}

fn handle_event(hwnd: HWND, event: UiEvent) {
    match event {
        UiEvent::StateChanged => update_controls(hwnd),
        UiEvent::Progress(stage, detail) => show_progress(hwnd, stage, detail),
        UiEvent::HideProgress => hide_progress(hwnd),
        UiEvent::ApkPath(path) => {
            show_hub();
            apk::submit(path);
        }
        UiEvent::LaunchPackage(package) => {
            show_hub();
            launch::submit(package);
        }
        UiEvent::ShowHub => show_hub(),
        UiEvent::AppsChanged => refresh_tiles(hwnd),
        UiEvent::Error(error) => {
            hide_progress(hwnd);
            ui::fatal(&error);
        }
        UiEvent::Quit => unsafe {
            DestroyWindow(hwnd);
        },
    }
}

unsafe extern "system" fn hub_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CREATE => {
                build_controls(hwnd);
                refresh_tiles(hwnd);
                update_controls(hwnd);
                0
            }
            WM_APP_EVENT => {
                for event in core::global().take_events() {
                    handle_event(hwnd, event);
                }
                0
            }
            WM_COMMAND => {
                let command = wparam & 0xffff;
                match command {
                    x if x == HUB_BTN_DESKTOP as usize => core::open_desktop(),
                    x if x == HUB_BTN_SETTINGS as usize => crate::settings::show(),
                    x if x == HUB_BTN_INSTALL as usize => choose_apk(hwnd),
                    x if x == HUB_BTN_STOP as usize => core::stop(false),
                    x if x == HUB_CANCEL as usize => apk::cancel_operation(),
                    x if (HUB_TILE_BASE..HUB_TILE_BASE + 10_000).contains(&x) => {
                        let index = x - HUB_TILE_BASE;
                        let package = TILES
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|tile| tile.index == index)
                            .map(|tile| tile.package.clone());
                        if let Some(package) = package {
                            launch::submit(package);
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as i16) as i32;
                if delta != 0 {
                    let total = TILES.lock().unwrap().len();
                    let rows = total.div_ceil(TILE_COLS);
                    let max_scroll = rows.saturating_sub(VISIBLE_ROWS) as i32;
                    if max_scroll > 0 {
                        let current = SCROLL_ROW.load(Ordering::Relaxed);
                        let next = (current + if delta < 0 { 1 } else { -1 }).clamp(0, max_scroll);
                        if next != current {
                            SCROLL_ROW.store(next, Ordering::Relaxed);
                            layout_tiles();
                        }
                    }
                }
                0
            }
            WM_DROPFILES => {
                handle_drop(wparam as HDROP);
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
            WM_CLOSE => {
                core::global().set_hub_visible(false);
                ShowWindow(hwnd, SW_HIDE);
                core::maybe_auto_stop();
                0
            }
            WM_DESTROY => {
                stop_marquee(PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND);
                HUB_HWND.store(0, Ordering::Release);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

fn start_marquee(hwnd: HWND) {
    if hwnd.is_null() || MARQUEE_ACTIVE.swap(true, Ordering::AcqRel) {
        return;
    }
    MARQUEE_PHASE.store(0, Ordering::Release);
    unsafe {
        if SetTimer(hwnd, MARQUEE_TIMER, 40, None) == 0 {
            MARQUEE_ACTIVE.store(false, Ordering::Release);
        }
    }
}

fn stop_marquee(hwnd: HWND) {
    if !MARQUEE_ACTIVE.swap(false, Ordering::AcqRel) {
        return;
    }
    unsafe {
        if !hwnd.is_null() {
            KillTimer(hwnd, MARQUEE_TIMER);
            InvalidateRect(hwnd, null(), 1);
        }
    }
}

unsafe extern "system" fn progress_bar_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_TIMER if wparam == MARQUEE_TIMER => {
                let phase = (MARQUEE_PHASE.load(Ordering::Acquire) + 2) % 100;
                MARQUEE_PHASE.store(phase, Ordering::Release);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut rect: RECT = zeroed();
                GetClientRect(hwnd, &mut rect);
                theme::with_buffered(hwnd, dc, rect, |dc, rect| {
                    FillRect(dc, &rect, theme::background_brush());
                    let track = RECT {
                        left: rect.left + 1,
                        top: rect.top + 1,
                        right: rect.right - 1,
                        bottom: rect.bottom - 1,
                    };
                    let surface = CreateSolidBrush(theme::SURFACE);
                    FillRect(dc, &track, surface);
                    DeleteObject(surface as HGDIOBJ);
                    let width = track.right - track.left;
                    let segment_width = (width / 4).max(48);
                    let phase = MARQUEE_PHASE.load(Ordering::Acquire) as i32;
                    let travel = width + segment_width;
                    let start = track.left - segment_width + travel * phase / 100;
                    let segment = RECT {
                        left: start.max(track.left),
                        top: track.top,
                        right: (start + segment_width).min(track.right),
                        bottom: track.bottom,
                    };
                    if segment.right > segment.left {
                        let accent = CreateSolidBrush(theme::ACCENT);
                        FillRect(dc, &segment, accent);
                        DeleteObject(accent as HGDIOBJ);
                    }
                });
                EndPaint(hwnd, &paint);
                0
            }
            WM_NCDESTROY => {
                stop_marquee(hwnd);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

use crate::core::{self, OperationStage, RunState, UiEvent, WM_APP_EVENT};
use crate::gfx;
use crate::theme::{self, rgb, ButtonKind};
use crate::{apk, launch, ui};
use std::ffi::{OsStr, OsString};
use std::mem::zeroed;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP,
    DT_VCENTER, EndPaint, GetMonitorInfoW, InvalidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MonitorFromWindow, PAINTSTRUCT, ScreenToClient, UpdateWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLIENT_W: i32 = 500;
const CONTENT_MAX_W: i32 = 460;
const CONTENT_MARGIN: i32 = 20;
const TITLEBAR_H: i32 = 50;

const STATUS_Y: i32 = 54;
const PRIMARY_Y: i32 = 88;
const PRIMARY_H: i32 = 52;
const SECONDARY_Y: i32 = 150;
const SECONDARY_H: i32 = 42;
const PROGRESS_TEXT_Y: i32 = 206;
const PROGRESS_BAR_Y: i32 = 228;
const PROGRESS_BAR_H: i32 = 4;
const APPS_Y: i32 = 250;
const APPS_PAD: i32 = 16;
const APPS_TITLE_H: i32 = 20;
const APPS_TITLE_GAP: i32 = 12;
const GRID_TOP_OFFSET: i32 = APPS_PAD + APPS_TITLE_H + APPS_TITLE_GAP;
const TILE_H: i32 = 85;
const TILE_GAP: i32 = 8;
const TILE_COLS: usize = 4;
const VISIBLE_MAX_ROWS: usize = 2;
const APPS_DROP_GAP: i32 = 11;
const APPS_DROP_H: i32 = 16;
const APPS_BOTTOM_PAD: i32 = 14;
const KEYS_GAP: i32 = 20;
const KEYS_TITLE_H: i32 = 26;
const KEYS_GRID_H: i32 = 89;
const BOTTOM_PAD: i32 = 20;

const HUB_BTN_DESKTOP: i32 = 4001;
const HUB_BTN_SETTINGS: i32 = 4002;
const HUB_BTN_INSTALL: i32 = 4003;
const HUB_BTN_STOP: i32 = 4004;
const HUB_BTN_MIN: i32 = 4005;
const HUB_BTN_MAX: i32 = 4006;
const HUB_BTN_CLOSE: i32 = 4007;
const HUB_PROGRESS_BAR: i32 = 4012;
const HUB_CANCEL: i32 = 4013;
const HUB_TILE_BASE: usize = 5000;

const PROGRESS_CLASS: &str = "DroidHubProgressBar";
const TRACK: u32 = rgb(36, 51, 43);

static HUB_HWND: AtomicIsize = AtomicIsize::new(0);
static PROGRESS_BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static PROGRESS_ACTIVE: AtomicBool = AtomicBool::new(false);
static CANCEL_ENABLED: AtomicBool = AtomicBool::new(true);
static PROGRESS_PHASE: AtomicI32 = AtomicI32::new(0);
static SCROLL_ROW: AtomicI32 = AtomicI32::new(0);
static PROGRESS_LABEL: Mutex<String> = Mutex::new(String::new());
static TILES: Mutex<Vec<Tile>> = Mutex::new(Vec::new());
static EMPTY_STATE: AtomicBool = AtomicBool::new(true);

struct Tile {
    hwnd: isize,
    package: String,
    index: usize,
}

#[derive(Clone, Copy)]
struct Layout {
    content_x: i32,
    content_w: i32,
    visible_rows: usize,
    scroll: usize,
    grid_h: i32,
    apps_h: i32,
    keys_y: i32,
    height: i32,
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn compute_layout(client_w: i32, app_count: usize, scroll_row: i32) -> Layout {
    let content_w = CONTENT_MAX_W.min((client_w - CONTENT_MARGIN * 2).max(220));
    let content_x = (client_w - content_w) / 2;
    let total_rows = ((app_count + TILE_COLS - 1) / TILE_COLS).max(1);
    let visible_rows = total_rows.min(VISIBLE_MAX_ROWS);
    let max_scroll = total_rows.saturating_sub(visible_rows) as i32;
    let scroll = scroll_row.clamp(0, max_scroll) as usize;
    let grid_h = visible_rows as i32 * TILE_H + (visible_rows as i32 - 1) * TILE_GAP;
    let apps_h = GRID_TOP_OFFSET + grid_h + APPS_DROP_GAP + APPS_DROP_H + APPS_BOTTOM_PAD;
    let keys_y = APPS_Y + apps_h + KEYS_GAP;
    let height = keys_y + KEYS_TITLE_H + KEYS_GRID_H + BOTTOM_PAD;
    Layout {
        content_x,
        content_w,
        visible_rows,
        scroll,
        grid_h,
        apps_h,
        keys_y,
        height,
    }
}

fn current_layout(hwnd: HWND) -> Layout {
    let mut rect: RECT = unsafe { zeroed() };
    unsafe {
        GetClientRect(hwnd, &mut rect);
    }
    let count = TILES.lock().unwrap().len();
    compute_layout(rect.right - rect.left, count, SCROLL_ROW.load(Ordering::Relaxed))
}

fn desired_height(count: usize) -> i32 {
    compute_layout(CLIENT_W, count, 0).height
}

fn status_text() -> String {
    let core = core::global();
    match core.run_state() {
        RunState::Stopped => "Эмулятор остановлен".to_string(),
        RunState::Starting => "Запуск эмулятора…".to_string(),
        RunState::Running => {
            if core.desktop_visible() {
                "Эмулятор работает, рабочий стол открыт".to_string()
            } else {
                "Эмулятор работает".to_string()
            }
        }
        RunState::Stopping => "Остановка и сохранение состояния…".to_string(),
    }
}

fn progress_text(stage: OperationStage, detail: &str) -> String {
    let base = match stage {
        OperationStage::Starting => "Запуск эмулятора…".to_string(),
        OperationStage::WaitingBoot => "Ожидание загрузки Android…".to_string(),
        OperationStage::Installing => "Установка пакета…".to_string(),
        OperationStage::Launching => "Запуск приложения…".to_string(),
        OperationStage::SavingState => "Сохранение состояния…".to_string(),
    };
    let detail = detail.trim();
    if detail.is_empty() || stage == OperationStage::Starting || stage == OperationStage::WaitingBoot {
        base
    } else {
        format!("{base} {detail}")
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
        let progress_class = wide(PROGRESS_CLASS);
        let progress_wc = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(progress_bar_proc),
            lpszClassName: progress_class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: theme::background_brush(),
            ..zeroed()
        };
        RegisterClassW(&progress_wc);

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

        let count = crate::shortcuts::list().len();
        let client_h = desired_height(count);
        let style = WS_POPUP | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
        let ex_style = WS_EX_APPWINDOW | WS_EX_CONTROLPARENT;
        let mut work: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as *mut _, 0);
        let x = work.left + ((work.right - work.left) - CLIENT_W) / 2;
        let y = work.top + ((work.bottom - work.top) - client_h) / 2;
        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide("DroidHub").as_ptr(),
            style,
            x,
            y,
            CLIENT_W,
            client_h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW завершился с ошибкой".into());
        }
        theme::apply(hwnd);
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
            let root = GetAncestor(message.hwnd, GA_ROOT);
            if !root.is_null() && IsDialogMessageW(root, &mut message) != 0 {
                continue;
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
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
        InvalidateRect(hwnd, null(), 0);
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
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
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

fn build_controls(hwnd: HWND) {
    unsafe {
        create_button(hwnd, "Свернуть", 0, 0, 30, 30, HUB_BTN_MIN, ButtonKind::WinMin);
        create_button(hwnd, "Развернуть", 0, 0, 30, 30, HUB_BTN_MAX, ButtonKind::WinMax);
        create_button(hwnd, "Закрыть", 0, 0, 30, 30, HUB_BTN_CLOSE, ButtonKind::WinClose);
        create_button(hwnd, "Рабочий стол", 0, 0, 100, 52, HUB_BTN_DESKTOP, ButtonKind::PrimaryHome);
        create_button(hwnd, "Настройки", 0, 0, 118, 42, HUB_BTN_SETTINGS, ButtonKind::SecondaryTune);
        create_button(hwnd, "Установить APK", 0, 0, 180, 42, HUB_BTN_INSTALL, ButtonKind::SecondaryInstall);
        let stop = create_button(hwnd, "Остановить", 0, 0, 142, 42, HUB_BTN_STOP, ButtonKind::DangerStop);
        EnableWindow(stop, 0);
        let cancel = create_button(hwnd, "Отмена", 0, 0, 64, 20, HUB_CANCEL, ButtonKind::Link);
        ShowWindow(cancel, SW_HIDE);
        let bar = CreateWindowExW(
            0,
            wide(PROGRESS_CLASS).as_ptr(),
            null(),
            WS_CHILD,
            0,
            0,
            100,
            PROGRESS_BAR_H,
            hwnd,
            HUB_PROGRESS_BAR as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        PROGRESS_BAR_HWND.store(bar as isize, Ordering::Release);
        ShowWindow(bar, SW_HIDE);
        DragAcceptFiles(hwnd, 1);
    }
}

fn layout_children(hwnd: HWND) {
    unsafe {
        let mut rect: RECT = zeroed();
        GetClientRect(hwnd, &mut rect);
        let w = rect.right - rect.left;
        let layout = current_layout(hwnd);

        let close = GetDlgItem(hwnd, HUB_BTN_CLOSE);
        let maxb = GetDlgItem(hwnd, HUB_BTN_MAX);
        let minb = GetDlgItem(hwnd, HUB_BTN_MIN);
        let close_x = w - 12 - 30;
        let max_x = close_x - 32;
        let min_x = max_x - 32;
        if !minb.is_null() {
            SetWindowPos(minb, null_mut(), min_x, 10, 30, 30, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if !maxb.is_null() {
            SetWindowPos(maxb, null_mut(), max_x, 10, 30, 30, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if !close.is_null() {
            SetWindowPos(close, null_mut(), close_x, 10, 30, 30, SWP_NOZORDER | SWP_NOACTIVATE);
        }

        let primary = GetDlgItem(hwnd, HUB_BTN_DESKTOP);
        if !primary.is_null() {
            SetWindowPos(
                primary,
                null_mut(),
                layout.content_x,
                PRIMARY_Y,
                layout.content_w,
                PRIMARY_H,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let settings = GetDlgItem(hwnd, HUB_BTN_SETTINGS);
        let install = GetDlgItem(hwnd, HUB_BTN_INSTALL);
        let stop = GetDlgItem(hwnd, HUB_BTN_STOP);
        let settings_w = 118;
        let stop_w = 142;
        let install_w = layout.content_w - settings_w - stop_w - 20;
        if !settings.is_null() {
            SetWindowPos(
                settings,
                null_mut(),
                layout.content_x,
                SECONDARY_Y,
                settings_w,
                SECONDARY_H,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if !install.is_null() {
            SetWindowPos(
                install,
                null_mut(),
                layout.content_x + settings_w + 10,
                SECONDARY_Y,
                install_w,
                SECONDARY_H,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if !stop.is_null() {
            SetWindowPos(
                stop,
                null_mut(),
                layout.content_x + layout.content_w - stop_w,
                SECONDARY_Y,
                stop_w,
                SECONDARY_H,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let cancel = GetDlgItem(hwnd, HUB_CANCEL);
        if !cancel.is_null() {
            SetWindowPos(
                cancel,
                null_mut(),
                layout.content_x + layout.content_w - 64,
                PROGRESS_TEXT_Y + 1,
                64,
                20,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let bar = PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND;
        if !bar.is_null() {
            SetWindowPos(
                bar,
                null_mut(),
                layout.content_x,
                PROGRESS_BAR_Y,
                layout.content_w,
                PROGRESS_BAR_H,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        layout_tiles(hwnd, layout);
    }
}

fn layout_tiles(hwnd: HWND, layout: Layout) {
    unsafe {
        let _ = hwnd;
        let inner_x = layout.content_x + APPS_PAD;
        let inner_w = layout.content_w - APPS_PAD * 2;
        let tile_w = (inner_w - (TILE_COLS as i32 - 1) * TILE_GAP) / TILE_COLS as i32;
        let tiles = TILES.lock().unwrap();
        for tile in tiles.iter() {
            let row = tile.index / TILE_COLS;
            let col = tile.index % TILE_COLS;
            let hwnd_tile = tile.hwnd as HWND;
            if row < layout.scroll || row >= layout.scroll + layout.visible_rows {
                ShowWindow(hwnd_tile, SW_HIDE);
                continue;
            }
            let x = inner_x + col as i32 * (tile_w + TILE_GAP);
            let y = APPS_Y
                + GRID_TOP_OFFSET
                + (row - layout.scroll) as i32 * (TILE_H + TILE_GAP);
            SetWindowPos(
                hwnd_tile,
                null_mut(),
                x,
                y,
                tile_w,
                TILE_H,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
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
        EMPTY_STATE.store(total == 0, Ordering::Release);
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
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                0,
                0,
                100,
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
                50,
                50,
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
        let total_rows = ((total + TILE_COLS - 1) / TILE_COLS).max(1);
        let visible_rows = total_rows.min(VISIBLE_MAX_ROWS);
        let max_scroll = total_rows.saturating_sub(visible_rows) as i32;
        if SCROLL_ROW.load(Ordering::Relaxed) > max_scroll {
            SCROLL_ROW.store(max_scroll, Ordering::Relaxed);
        }
        let h = desired_height(total);
        let mut rect: RECT = zeroed();
        GetClientRect(hwnd, &mut rect);
        if IsZoomed(hwnd) == 0 && (rect.bottom - rect.top) != h {
            let mut window_rect: RECT = zeroed();
            GetWindowRect(hwnd, &mut window_rect);
            SetWindowPos(
                hwnd,
                null_mut(),
                window_rect.left,
                window_rect.top,
                CLIENT_W,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        layout_children(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

fn update_controls(hwnd: HWND) {
    unsafe {
        let state = core::global().run_state();
        let stop = GetDlgItem(hwnd, HUB_BTN_STOP);
        if !stop.is_null() {
            EnableWindow(stop, matches!(state, RunState::Starting | RunState::Running) as i32);
        }
        let primary = GetDlgItem(hwnd, HUB_BTN_DESKTOP);
        if !primary.is_null() {
            EnableWindow(primary, (state != RunState::Stopping) as i32);
        }
        let install = GetDlgItem(hwnd, HUB_BTN_INSTALL);
        if !install.is_null() {
            EnableWindow(install, (state != RunState::Stopping) as i32);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

fn show_progress(hwnd: HWND, stage: OperationStage, detail: String) {
    PROGRESS_ACTIVE.store(true, Ordering::Release);
    let saving = stage == OperationStage::SavingState;
    CANCEL_ENABLED.store(!saving, Ordering::Release);
    *PROGRESS_LABEL.lock().unwrap() = progress_text(stage, &detail);
    unsafe {
        let bar = PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND;
        if !bar.is_null() {
            ShowWindow(bar, SW_SHOW);
            SetTimer(bar, 1, 40, None);
        }
        let cancel = GetDlgItem(hwnd, HUB_CANCEL);
        if !cancel.is_null() {
            EnableWindow(cancel, !saving as i32);
            ShowWindow(cancel, SW_SHOW);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

fn hide_progress(hwnd: HWND) {
    PROGRESS_ACTIVE.store(false, Ordering::Release);
    PROGRESS_LABEL.lock().unwrap().clear();
    unsafe {
        let bar = PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND;
        if !bar.is_null() {
            KillTimer(bar, 1);
            ShowWindow(bar, SW_HIDE);
        }
        let cancel = GetDlgItem(hwnd, HUB_CANCEL);
        if !cancel.is_null() {
            ShowWindow(cancel, SW_HIDE);
        }
        InvalidateRect(hwnd, null(), 0);
    }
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
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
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

const KEY_HINTS: [(&str, &[&str]); 4] = [
    ("Назад", &["Alt+B", "ПКМ", "Alt+Backspace"]),
    ("Домой", &["Alt+H", "СКМ"]),
    ("Недавние", &["Alt+S"]),
    ("Переключение языка", &["Ctrl+Space"]),
];

fn paint_hub(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect: RECT = zeroed();
        GetClientRect(hwnd, &mut rect);
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let layout = current_layout(hwnd);
        let key_font = theme::text_font(11, 500);
        let label_font = theme::text_font(12, 400);

        let col_gap = 18;
        let col_w = (layout.content_w - col_gap) / 2;
        let key_grid_y = layout.keys_y + KEYS_TITLE_H;
        let mut keycaps: Vec<(&str, RECT)> = Vec::new();
        let mut separators: Vec<(i32, i32)> = Vec::new();
        for (index, (_, keys)) in KEY_HINTS.iter().enumerate() {
            let col = index % 2;
            let row = index / 2;
            let mut x = layout.content_x + col as i32 * (col_w + col_gap);
            let y = key_grid_y + row as i32 * 50 + 19;
            for (ki, key) in keys.iter().enumerate() {
                let kw = theme::text_width(hdc, key, key_font) + 14;
                let krect = RECT {
                    left: x,
                    top: y,
                    right: x + kw,
                    bottom: y + 20,
                };
                keycaps.push((key, krect));
                x += kw;
                if ki + 1 < keys.len() {
                    x += 5;
                    separators.push((x + 3, y + 10));
                    x += 11;
                }
            }
        }

        let progress_active = PROGRESS_ACTIVE.load(Ordering::Acquire);
        let _ = progress_active;
        let empty = EMPTY_STATE.load(Ordering::Acquire);
        let icon = theme::app_icon(false);
        gfx::paint(hdc, |c| {
            c.fill_rect(0.0, 0.0, w as f32, h as f32, theme::CANVAS);
            c.stroke_round_rect(0.5, 0.5, (w - 1) as f32, (h - 1) as f32, 21.5, 1.0, theme::OUTLINE);
            c.fill_round_rect(16.0, 11.0, 28.0, 28.0, 9.0, rgb(27, 38, 32));
            c.fill_circle((layout.content_x + 3) as f32, (STATUS_Y + 11) as f32, 3.5, theme::ACCENT);
            c.fill_round_rect(
                layout.content_x as f32,
                APPS_Y as f32,
                layout.content_w as f32,
                layout.apps_h as f32,
                20.0,
                theme::SURFACE,
            );
            for (_, krect) in &keycaps {
                c.fill_round_rect(
                    krect.left as f32,
                    krect.top as f32,
                    (krect.right - krect.left) as f32,
                    (krect.bottom - krect.top) as f32,
                    7.0,
                    theme::RAISED,
                );
            }
        });
        DrawIconEx(hdc, 20, 15, icon, 20, 20, 0, null_mut(), DI_NORMAL);

        let _ = theme::draw_text(
            hdc,
            "DroidHub",
            RECT {
                left: 54,
                top: 0,
                right: 300,
                bottom: TITLEBAR_H,
            },
            theme::text_font(19, 500),
            theme::TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = theme::draw_text(
            hdc,
            &status_text(),
            RECT {
                left: layout.content_x + 14,
                top: STATUS_Y,
                right: layout.content_x + layout.content_w,
                bottom: STATUS_Y + 22,
            },
            theme::text_font(13, 400),
            theme::TEXT_SECONDARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if PROGRESS_ACTIVE.load(Ordering::Acquire) {
            let label = PROGRESS_LABEL.lock().unwrap().clone();
            let _ = theme::draw_text(
                hdc,
                &label,
                RECT {
                    left: layout.content_x,
                    top: PROGRESS_TEXT_Y,
                    right: layout.content_x + layout.content_w - 72,
                    bottom: PROGRESS_TEXT_Y + 22,
                },
                theme::text_font(13, 400),
                theme::TEXT_SECONDARY,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        let _ = theme::draw_text(
            hdc,
            "Приложения",
            RECT {
                left: layout.content_x + APPS_PAD,
                top: APPS_Y + 13,
                right: layout.content_x + layout.content_w - APPS_PAD,
                bottom: APPS_Y + 13 + APPS_TITLE_H,
            },
            theme::text_font(15, 500),
            theme::TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if empty {
            let grid_rect = RECT {
                left: layout.content_x + APPS_PAD,
                top: APPS_Y + GRID_TOP_OFFSET,
                right: layout.content_x + layout.content_w - APPS_PAD,
                bottom: APPS_Y + GRID_TOP_OFFSET + layout.grid_h,
            };
            let _ = theme::draw_text(
                hdc,
                "Приложений пока нет",
                RECT {
                    left: grid_rect.left,
                    top: grid_rect.top + 20,
                    right: grid_rect.right,
                    bottom: grid_rect.top + 40,
                },
                theme::text_font(13, 500),
                theme::TEXT_SECONDARY,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            let _ = theme::draw_text(
                hdc,
                "Перетащите APK в окно или нажмите «Установить APK»",
                RECT {
                    left: grid_rect.left,
                    top: grid_rect.top + 42,
                    right: grid_rect.right,
                    bottom: grid_rect.top + 62,
                },
                theme::text_font(12, 400),
                theme::TEXT_MUTED,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        let drop_y = APPS_Y + GRID_TOP_OFFSET + layout.grid_h + APPS_DROP_GAP;
        let _ = theme::draw_text(
            hdc,
            "Перетащите APK, APKM, XAPK или APKS в окно для установки",
            RECT {
                left: layout.content_x + APPS_PAD,
                top: drop_y,
                right: layout.content_x + layout.content_w - APPS_PAD,
                bottom: drop_y + APPS_DROP_H,
            },
            theme::text_font(12, 400),
            theme::TEXT_MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        let _ = theme::draw_text(
            hdc,
            "Горячие клавиши",
            RECT {
                left: layout.content_x,
                top: layout.keys_y,
                right: layout.content_x + layout.content_w,
                bottom: layout.keys_y + 20,
            },
            theme::text_font(13, 500),
            theme::TEXT_SECONDARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        for (index, (label, _)) in KEY_HINTS.iter().enumerate() {
            let col = index % 2;
            let row = index / 2;
            let x = layout.content_x + col as i32 * (col_w + col_gap);
            let y = key_grid_y + row as i32 * 50;
            let _ = theme::draw_text(
                hdc,
                label,
                RECT {
                    left: x,
                    top: y,
                    right: x + col_w,
                    bottom: y + 14,
                },
                label_font,
                theme::TEXT_MUTED,
                DT_LEFT | DT_TOP | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        for (key, krect) in &keycaps {
            let _ = theme::draw_text(
                hdc,
                key,
                *krect,
                key_font,
                theme::TEXT,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        for (sx, sy) in separators {
            let _ = theme::draw_text(
                hdc,
                "/",
                RECT {
                    left: sx - 6,
                    top: sy - 9,
                    right: sx + 6,
                    bottom: sy + 9,
                },
                key_font,
                theme::TEXT_MUTED,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        EndPaint(hwnd, &ps);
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
            WM_NCCALCSIZE if wparam != 0 => 0,
            WM_NCHITTEST => {
                let mut point = windows_sys::Win32::Foundation::POINT {
                    x: (lparam & 0xFFFF) as i16 as i32,
                    y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
                };
                ScreenToClient(hwnd, &mut point);
                let mut rect: RECT = zeroed();
                GetClientRect(hwnd, &mut rect);
                let width = rect.right - rect.left;
                if point.y >= 0 && point.y < TITLEBAR_H {
                    // Кнопки окна являются дочерними HWND и получают мышь сами.
                    let close_x = width - 12 - 30;
                    let min_x = close_x - 32 - 32;
                    if point.x < min_x {
                        return HTCAPTION as isize;
                    }
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_GETMINMAXINFO => {
                DefWindowProcW(hwnd, message, wparam, lparam);
                let info = &mut *(lparam as *mut MINMAXINFO);
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if !monitor.is_null() {
                    let mut monitor_info: MONITORINFO = zeroed();
                    monitor_info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(monitor, &mut monitor_info) != 0 {
                        info.ptMaxPosition.x = monitor_info.rcWork.left - monitor_info.rcMonitor.left;
                        info.ptMaxPosition.y = monitor_info.rcWork.top - monitor_info.rcMonitor.top;
                        info.ptMaxSize.x = monitor_info.rcWork.right - monitor_info.rcWork.left;
                        info.ptMaxSize.y = monitor_info.rcWork.bottom - monitor_info.rcWork.top;
                    }
                }
                info.ptMinTrackSize.x = CLIENT_W;
                info.ptMinTrackSize.y = 560;
                0
            }
            WM_CREATE => {
                build_controls(hwnd);
                refresh_tiles(hwnd);
                update_controls(hwnd);
                0
            }
            WM_SIZE => {
                layout_children(hwnd);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint_hub(hwnd);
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
                    x if x == HUB_BTN_MIN as usize => {
                        ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    x if x == HUB_BTN_MAX as usize => {
                        if IsZoomed(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        } else {
                            ShowWindow(hwnd, SW_MAXIMIZE);
                        }
                    }
                    x if x == HUB_BTN_CLOSE as usize => {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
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
                    let total_rows = ((total + TILE_COLS - 1) / TILE_COLS).max(1);
                    let visible_rows = total_rows.min(VISIBLE_MAX_ROWS);
                    let max_scroll = total_rows.saturating_sub(visible_rows) as i32;
                    if max_scroll > 0 {
                        let current = SCROLL_ROW.load(Ordering::Relaxed);
                        let next = (current + if delta < 0 { 1 } else { -1 }).clamp(0, max_scroll);
                        if next != current {
                            SCROLL_ROW.store(next, Ordering::Relaxed);
                            layout_children(hwnd);
                            InvalidateRect(hwnd, null(), 0);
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
            WM_CLOSE => {
                core::global().set_hub_visible(false);
                ShowWindow(hwnd, SW_HIDE);
                core::maybe_auto_stop();
                0
            }
            WM_DESTROY => {
                let bar = PROGRESS_BAR_HWND.load(Ordering::Acquire) as HWND;
                if !bar.is_null() {
                    KillTimer(bar, 1);
                }
                HUB_HWND.store(0, Ordering::Release);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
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
            WM_TIMER if wparam == 1 => {
                let phase = (PROGRESS_PHASE.load(Ordering::Acquire) + 2) % 100;
                PROGRESS_PHASE.store(phase, Ordering::Release);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut rect: RECT = zeroed();
                GetClientRect(hwnd, &mut rect);
                let w = (rect.right - rect.left) as f32;
                let h = (rect.bottom - rect.top) as f32;
                gfx::paint(dc, |c| {
                    c.fill_round_rect(0.0, 0.0, w, h, h / 2.0, TRACK);
                    let seg_w = (w * 0.36).max(24.0);
                    let travel = w + seg_w;
                    let phase = PROGRESS_PHASE.load(Ordering::Acquire) as f32 / 100.0;
                    let start = -seg_w + travel * phase;
                    let left = start.max(0.0);
                    let right = (start + seg_w).min(w);
                    if right > left {
                        c.fill_round_rect(left, 0.0, right - left, h, h / 2.0, theme::ACCENT);
                    }
                });
                EndPaint(hwnd, &paint);
                0
            }
            WM_NCDESTROY => {
                KillTimer(hwnd, 1);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

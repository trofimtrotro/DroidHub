use crate::config::Config;
use crate::process::{
    run_capture_cancellable, spawn, spawn_adb_server, Job, Output, Process, StdioMode,
};
use crate::{log_line, PROJECT_NAME};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetClassNameW, GetWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW, SetForegroundWindow,
    ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
};

pub const WM_APP_EVENT: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 10;

static CORE: OnceLock<Arc<Core>> = OnceLock::new();

pub fn install(core: Arc<Core>) -> Result<(), String> {
    CORE.set(core).map_err(|_| "Core уже инициализирован".to_string())
}

pub fn global() -> &'static Arc<Core> {
    CORE.get().expect("Core не инициализирован")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Stopped,
    Starting,
    Running,
    Stopping,
}

pub enum UiEvent {
    StateChanged,
    Progress(OperationStage, String),
    HideProgress,
    ApkPath(PathBuf),
    LaunchPackage(String),
    ShowHub,
    AppsChanged,
    Error(String),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationStage {
    Starting,
    WaitingBoot,
    Installing,
    Launching,
    SavingState,
}

pub(crate) struct State {
    run_state: RunState,
    pub(crate) start_desktop: bool,
    pub(crate) desktop_visible: bool,
    emulator: Option<Process>,
    adb_server: Option<Process>,
    pub(crate) extra_scrcpy: Vec<Process>,
    snapshot_to_clean: Option<PathBuf>,
}

pub struct Core {
    pub root: PathBuf,
    config: Mutex<Config>,
    pub(crate) state: Mutex<State>,
    pub job: Arc<Job>,
    cancel: AtomicBool,
    lifecycle: Mutex<()>,
    hwnd: AtomicIsize,
    hub_visible: AtomicBool,
    events: Mutex<Vec<UiEvent>>,
    pub(crate) pending_apks: Mutex<VecDeque<PathBuf>>,
    pub(crate) pending_launches: Mutex<VecDeque<String>>,
    pub(crate) apk_lock: Mutex<()>,
    pub(crate) apk_cancel: AtomicBool,
    pub(crate) apk_worker_running: AtomicBool,
    pub(crate) display_lock: Mutex<()>,
    pub(crate) launch_lock: Mutex<()>,
    pub(crate) launch_worker_running: AtomicBool,
    pub(crate) known_apps: Mutex<std::collections::BTreeMap<String, crate::shortcuts::AppRecord>>,
    force_cold_boot: AtomicBool,
}

impl Core {
    pub fn new(root: PathBuf, config: Config) -> Result<Self, String> {
        let logs = config.logs(&root);
        for path in [
            config.avd(&root),
            config.userhome(&root),
            config.scrcpy(&root),
            logs.clone(),
            logs.join("tmp"),
        ] {
            fs::create_dir_all(&path)
                .map_err(|e| format!("Не удалось создать {}: {e}", path.display()))?;
        }
        Ok(Self {
            root: root.clone(),
            config: Mutex::new(config),
            state: Mutex::new(State {
                run_state: RunState::Stopped,
                start_desktop: false,
                desktop_visible: false,
                emulator: None,
                adb_server: None,
                extra_scrcpy: Vec::new(),
                snapshot_to_clean: None,
            }),
            job: Arc::new(Job::new()?),
            cancel: AtomicBool::new(false),
            lifecycle: Mutex::new(()),
            hwnd: AtomicIsize::new(0),
            hub_visible: AtomicBool::new(true),
            events: Mutex::new(Vec::new()),
            pending_apks: Mutex::new(VecDeque::new()),
            pending_launches: Mutex::new(VecDeque::new()),
            apk_lock: Mutex::new(()),
            apk_cancel: AtomicBool::new(false),
            apk_worker_running: AtomicBool::new(false),
            display_lock: Mutex::new(()),
            launch_lock: Mutex::new(()),
            launch_worker_running: AtomicBool::new(false),
            known_apps: Mutex::new(crate::shortcuts::load(&root)),
            force_cold_boot: AtomicBool::new(false),
        })
    }

    pub fn config(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub fn update_config(&self, config: Config) -> Result<(), String> {
        crate::config::save(&self.root, &config)?;
        *self.config.lock().unwrap() = config;
        Ok(())
    }

    pub fn set_hwnd(&self, hwnd: windows_sys::Win32::Foundation::HWND) {
        self.hwnd.store(hwnd as isize, Ordering::Release);
    }

    pub fn set_hub_visible(&self, visible: bool) {
        self.hub_visible.store(visible, Ordering::Release);
    }

    pub fn hub_visible(&self) -> bool {
        self.hub_visible.load(Ordering::Acquire)
    }

    pub fn run_state(&self) -> RunState {
        self.state.lock().unwrap().run_state
    }

    pub fn desktop_visible(&self) -> bool {
        self.state.lock().unwrap().desktop_visible
    }

    pub fn force_cold_boot(&self) {
        self.force_cold_boot.store(true, Ordering::Release);
    }

    pub(crate) fn notify(&self, event: UiEvent) {
        self.events.lock().unwrap().push(event);
        let hwnd = self.hwnd.load(Ordering::Acquire) as windows_sys::Win32::Foundation::HWND;
        if !hwnd.is_null() {
            unsafe {
                PostMessageW(hwnd, WM_APP_EVENT, 0, 0);
            }
        }
    }

    pub fn take_events(&self) -> Vec<UiEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    pub fn environment(&self) -> Vec<(OsString, OsString)> {
        let config = self.config();
        let sdk = config.sdk(&self.root);
        let logs = config.logs(&self.root);
        let temp = logs.join("tmp");
        let path = format!(
            "{};{};{}",
            sdk.join("emulator").display(),
            sdk.join("platform-tools").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        vec![
            pair("ANDROID_SDK_ROOT", sdk.as_os_str()),
            pair("ANDROID_HOME", sdk.as_os_str()),
            pair("ANDROID_AVD_HOME", config.avd(&self.root).as_os_str()),
            pair("ANDROID_USER_HOME", config.userhome(&self.root).as_os_str()),
            pair("ANDROID_ADB_SERVER_PORT", &config.adb_server_port.to_string()),
            pair("ADB", config.adb(&self.root).as_os_str()),
            pair("SCRCPY_SERVER_PATH", config.scrcpy_server(&self.root).as_os_str()),
            pair("TEMP", temp.as_os_str()),
            pair("TMP", temp.as_os_str()),
            pair("PATH", &path),
        ]
    }

    fn adb_output(&self, args: &[OsString], timeout: Duration) -> Result<Output, String> {
        self.adb_output_cancellable(args, timeout, None)
    }

    pub(crate) fn adb_output_cancellable(
        &self,
        args: &[OsString],
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Output, String> {
        let config = self.config();
        let mut full = vec![
            OsString::from("-P"),
            OsString::from(config.adb_server_port.to_string()),
        ];
        full.extend_from_slice(args);
        run_capture_cancellable(
            &self.job,
            &config.adb(&self.root),
            &full,
            &self.root,
            &self.environment(),
            timeout,
            cancel,
        )
    }

    pub(crate) fn device_output(
        &self,
        args: &[OsString],
        timeout: Duration,
    ) -> Result<Output, String> {
        self.device_output_cancellable(args, timeout, None)
    }

    pub(crate) fn device_output_cancellable(
        &self,
        args: &[OsString],
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Output, String> {
        let mut full = vec![OsString::from("-s"), OsString::from(self.config().serial())];
        full.extend_from_slice(args);
        self.adb_output_cancellable(&full, timeout, cancel)
    }

    fn set_state(&self, run_state: RunState) {
        self.state.lock().unwrap().run_state = run_state;
        self.notify(UiEvent::StateChanged);
    }

    fn emulator_ui_windows(&self) -> (Option<HWND>, Vec<HWND>) {
        let Some(emulator_pid) = self.state.lock().unwrap().emulator.as_ref().map(|p| p.pid) else {
            return (None, Vec::new());
        };
        let pids = window_processes(emulator_pid);
        let mut search = WindowSearch {
            pids,
            main: null_mut(),
            main_score: -1,
            windows: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(find_window_proc), &mut search as *mut _ as LPARAM);
        }
        if !search.main.is_null() && !search.windows.contains(&search.main) {
            search.windows.push(search.main);
        }
        let main = if search.main.is_null() {
            None
        } else {
            Some(search.main)
        };
        (main, search.windows)
    }
}

fn pair(key: &str, value: impl AsRef<OsStr>) -> (OsString, OsString) {
    (OsString::from(key), value.as_ref().to_os_string())
}

fn strings(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn set_hardware_keyboard(text: &str) -> String {
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            if line
                .split_once('=')
                .is_some_and(|(key, _)| key.trim() == "hw.keyboard")
            {
                "hw.keyboard=yes".to_string()
            } else {
                line.to_string()
            }
        })
        .collect();
    if !lines.iter().any(|line| line == "hw.keyboard=yes") {
        lines.push("hw.keyboard=yes".to_string());
    }
    let mut result = lines.join("\n");
    result.push('\n');
    result
}

pub(crate) fn snapshot_dir(config: &Config, root: &Path) -> PathBuf {
    config
        .avd(root)
        .join(format!("{}.avd", config.avd_name))
        .join("snapshots")
        .join("default_boot")
}

fn remove_snapshot_dir(dir: &Path) {
    if dir.exists() {
        match fs::remove_dir_all(dir) {
            Ok(()) => log_line!("Снапшот default_boot удалён (быстрый запуск выключен)"),
            Err(error) => log_line!("Не удалось удалить снапшот {}: {error}", dir.display()),
        }
    }
}

fn ensure_hardware_keyboard(config: &Config, root: &std::path::Path) -> Result<(), String> {
    let path = config
        .avd(root)
        .join(format!("{}.avd", config.avd_name))
        .join("config.ini");
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", path.display()))?;
    let updated = set_hardware_keyboard(&text);
    if updated != text {
        fs::write(&path, updated)
            .map_err(|e| format!("Не удалось записать {}: {e}", path.display()))?;
        log_line!("В config.ini принудительно установлено hw.keyboard=yes");
    }
    Ok(())
}

fn apply_animation_scale(core: &Arc<Core>, scale: f64) -> Result<(), String> {
    let scale = scale.to_string();
    for setting in [
        "window_animation_scale",
        "transition_animation_scale",
        "animator_duration_scale",
    ] {
        let output = core.device_output(
            &strings(&["shell", "settings", "put", "global", setting, &scale]),
            Duration::from_secs(5),
        )?;
        if output.code != 0 {
            return Err(format!(
                "Не удалось установить {setting}: {}",
                output.stderr_text()
            ));
        }
    }
    Ok(())
}

pub fn open_desktop() {
    let core = global();
    match core.run_state() {
        RunState::Stopped => start_internal(true),
        RunState::Starting => {
            {
                let mut state = core.state.lock().unwrap();
                if state.run_state == RunState::Starting {
                    state.start_desktop = true;
                }
            }
            core.notify(UiEvent::StateChanged);
        }
        RunState::Running => {
            show_desktop_window(core, true);
        }
        RunState::Stopping => {}
    }
}

pub(crate) fn start_for_app() {
    start_internal(false);
}

pub(crate) fn start_for_install() {
    start_internal(false);
}

fn start_internal(desktop: bool) {
    let core = global().clone();
    {
        let mut state = core.state.lock().unwrap();
        if state.run_state != RunState::Stopped {
            return;
        }
        state.run_state = RunState::Starting;
        state.start_desktop = desktop;
        state.desktop_visible = false;
    }
    core.cancel.store(false, Ordering::Release);
    core.apk_cancel.store(false, Ordering::Release);
    core.notify(UiEvent::StateChanged);
    core.notify(UiEvent::Progress(OperationStage::Starting, String::new()));
    thread::spawn(move || {
        let _lifecycle = core.lifecycle.lock().unwrap();
        if core.run_state() != RunState::Starting {
            return;
        }
        log_line!("Запуск эмулятора");
        if let Err(error) = start_blocking(&core) {
            if core.run_state() == RunState::Stopping {
                return;
            }
            log_line!("Ошибка запуска: {error}");
            core.apk_cancel.store(true, Ordering::Release);
            core.pending_apks.lock().unwrap().clear();
            core.pending_launches.lock().unwrap().clear();
            let _ = core.job.terminate();
            if let Some(dir) = core.state.lock().unwrap().snapshot_to_clean.take() {
                remove_snapshot_dir(&dir);
            }
            let mut state = core.state.lock().unwrap();
            state.emulator = None;
            state.adb_server = None;
            state.extra_scrcpy.clear();
            state.desktop_visible = false;
            state.start_desktop = false;
            drop(state);
            core.set_state(RunState::Stopped);
            core.notify(UiEvent::HideProgress);
            core.notify(UiEvent::Error(error));
            maybe_quit_if_hidden(&core);
        }
    });
}

fn start_blocking(core: &Arc<Core>) -> Result<(), String> {
    let config = core.config();
    ensure_hardware_keyboard(&config, &core.root)?;
    for program in [config.adb(&core.root), config.emulator(&core.root)] {
        if !program.is_file() {
            return Err(format!("Не найден {}", program.display()));
        }
    }
    let snapshot = snapshot_dir(&config, &core.root);
    if !config.quick_boot {
        remove_snapshot_dir(&snapshot);
        core.state.lock().unwrap().snapshot_to_clean = Some(snapshot);
    }
    let started = Instant::now();
    let adb_server = spawn_adb_server(
        &core.job,
        &config.adb(&core.root),
        config.adb_server_port,
        &core.root,
        &core.environment(),
        &config.logs(&core.root),
    )?;
    log_line!("adb server PID={}", adb_server.pid);
    core.state.lock().unwrap().adb_server = Some(adb_server);
    if core.run_state() != RunState::Starting {
        return Ok(());
    }

    let mut args = strings(&[
        "-avd",
        &config.avd_name,
        "-gpu",
        &config.gpu_mode,
        "-no-boot-anim",
        "-no-metrics",
        "-crash-report-mode",
        "disabled",
        "-ports",
        &format!("{},{}", config.console_port, config.console_port + 1),
        "-memory",
        &config.ram_mb.to_string(),
        "-cores",
        &config.cpu_cores.to_string(),
    ]);
    if core.force_cold_boot.swap(false, Ordering::AcqRel) {
        args.push(OsString::from("-no-snapshot-load"));
    }
    if !config.quick_boot {
        args.push(OsString::from("-no-snapshot"));
    }
    if let Some(dns_servers) = &config.dns_servers {
        args.extend(strings(&["-dns-server", dns_servers]));
    }
    let logs = config.logs(&core.root);
    if core.run_state() != RunState::Starting {
        return Ok(());
    }
    let spawned = spawn(
        &core.job,
        &config.emulator(&core.root),
        &args,
        &core.root,
        &core.environment(),
        StdioMode::Files {
            stdout: logs.join("emulator.stdout.log"),
            stderr: logs.join("emulator.stderr.log"),
        },
    )?;
    log_line!("emulator.exe PID={}", spawned.process.pid);
    let monitor = spawned.process.try_clone()?;
    core.state.lock().unwrap().emulator = Some(spawned.process);

    let deadline = Instant::now() + Duration::from_secs(180);
    core.notify(UiEvent::Progress(OperationStage::WaitingBoot, String::new()));
    loop {
        if core.cancel.load(Ordering::Acquire) {
            log_line!("Ожидание загрузки отменено");
            return Ok(());
        }
        {
            let state = core.state.lock().unwrap();
            if let Some(emulator) = &state.emulator {
                if emulator.is_finished()? {
                    return Err(format!(
                        "Эмулятор завершился во время запуска (код {}). Подробности: {}",
                        emulator.exit_code().unwrap_or(1),
                        logs.join("emulator.stdout.log").display()
                    ));
                }
            }
        }
        if Instant::now() >= deadline {
            let mut message = "Таймаут ожидания sys.boot_completed (180 с)".to_string();
            if config.quick_boot && snapshot_dir(&config, &core.root).is_dir() {
                message.push_str(". Если эмулятор завис на снапшоте, удалите снапшот в настройках.");
            }
            return Err(message);
        }
        let output = core.device_output(
            &strings(&["shell", "getprop", "sys.boot_completed"]),
            Duration::from_secs(5),
        );
        if let Ok(output) = output {
            if output.code == 0 && output.stdout_text() == "1" {
                break;
            }
        }
        let desktop_wanted = core.state.lock().unwrap().start_desktop;
        if !desktop_wanted {
            hide_desktop_window(core);
        }
        thread::sleep(Duration::from_millis(700));
    }
    if core.run_state() != RunState::Starting {
        return Ok(());
    }
    log_line!(
        "Эмулятор загружен за {:.1} с",
        started.elapsed().as_secs_f64()
    );
    apply_animation_scale(core, config.animation_scale)?;
    core.set_state(RunState::Running);
    let desktop = core.state.lock().unwrap().start_desktop;
    if desktop {
        show_desktop_window(core, true);
    } else {
        hide_desktop_window(core);
    }
    if core.pending_apks.lock().unwrap().is_empty()
        && core.pending_launches.lock().unwrap().is_empty()
    {
        core.notify(UiEvent::HideProgress);
    }
    crate::apk::spawn_drain();
    crate::launch::spawn_drain();
    crate::shortcuts::refresh_installed();
    let core_for_monitor = core.clone();
    thread::spawn(move || monitor_process(core_for_monitor, monitor));
    Ok(())
}

fn show_desktop_window(core: &Arc<Core>, send_home: bool) {
    let (main, windows) = core.emulator_ui_windows();
    for hwnd in windows {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
        }
    }
    if let Some(hwnd) = main {
        unsafe {
            SetForegroundWindow(hwnd);
        }
    }
    let was_visible = {
        let mut state = core.state.lock().unwrap();
        let was = state.desktop_visible;
        state.desktop_visible = true;
        was
    };
    if !was_visible {
        core.notify(UiEvent::StateChanged);
    }
    if send_home {
        let core = core.clone();
        thread::spawn(move || {
            match core.device_output(
                &strings(&["shell", "input", "keyevent", "3"]),
                Duration::from_secs(5),
            ) {
                Ok(output) if output.code == 0 => {}
                Ok(output) => log_line!("Не удалось отправить HOME: {}", output.stderr_text()),
                Err(error) => log_line!("Не удалось отправить HOME: {error}"),
            }
        });
    }
}

fn hide_desktop_window(core: &Arc<Core>) {
    let (_, windows) = core.emulator_ui_windows();
    for hwnd in windows {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
    let was_visible = {
        let mut state = core.state.lock().unwrap();
        let was = state.desktop_visible;
        state.desktop_visible = false;
        was
    };
    if was_visible {
        core.notify(UiEvent::StateChanged);
    }
}

pub fn maybe_auto_stop() {
    let core = global();
    if core.hub_visible() {
        return;
    }
    let (should_stop, should_quit) = {
        let state = core.state.lock().unwrap();
        match state.run_state {
            RunState::Stopped => (false, true),
            RunState::Running => {
                let no_windows = state.extra_scrcpy.is_empty() && !state.desktop_visible;
                let no_pending = core.pending_launches.lock().unwrap().is_empty()
                    && core.pending_apks.lock().unwrap().is_empty();
                (no_windows && no_pending, false)
            }
            RunState::Starting | RunState::Stopping => (false, false),
        }
    };
    if should_stop {
        log_line!("Закрыты все окна DroidHub: сохранение и остановка эмулятора");
        stop(true);
    } else if should_quit {
        core.notify(UiEvent::Quit);
    }
}

fn maybe_quit_if_hidden(core: &Arc<Core>) {
    if !core.hub_visible() {
        core.notify(UiEvent::Quit);
    }
}

#[cfg(test)]
mod tests {
    use super::set_hardware_keyboard;

    #[test]
    fn hardware_keyboard_is_enabled_without_touching_other_values() {
        assert_eq!(
            set_hardware_keyboard("hw.ramSize=4096\nhw.keyboard=no\n"),
            "hw.ramSize=4096\nhw.keyboard=yes\n"
        );
        assert_eq!(
            set_hardware_keyboard("hw.cpu.ncore=4"),
            "hw.cpu.ncore=4\nhw.keyboard=yes\n"
        );
    }
}

fn monitor_process(core: Arc<Core>, process: Process) {
    match process.wait_forever() {
        Ok(()) => log_line!("Эмулятор завершил работу"),
        Err(error) => log_line!("Ошибка монитора эмулятора: {error}"),
    }
    if core.run_state() == RunState::Running {
        core.set_state(RunState::Stopping);
        core.apk_cancel.store(true, Ordering::Release);
        core.pending_apks.lock().unwrap().clear();
        core.pending_launches.lock().unwrap().clear();
        let _lifecycle = core.lifecycle.lock().unwrap();
        cleanup_adb_and_job(&core);
        if let Some(dir) = core.state.lock().unwrap().snapshot_to_clean.take() {
            remove_snapshot_dir(&dir);
        }
        let _apk = core.apk_lock.lock().unwrap();
        let mut state = core.state.lock().unwrap();
        state.emulator = None;
        state.adb_server = None;
        state.extra_scrcpy.clear();
        state.desktop_visible = false;
        state.start_desktop = false;
        drop(state);
        core.set_state(RunState::Stopped);
        core.notify(UiEvent::HideProgress);
        maybe_quit_if_hidden(&core);
    }
}

fn cleanup_adb_and_job(core: &Arc<Core>) {
    let _ = core.adb_output(&strings(&["kill-server"]), Duration::from_secs(5));
    if let Err(error) = core.job.terminate() {
        log_line!("Ошибка очистки Job Object: {error}");
    }
}

pub fn stop(exit_after: bool) {
    let core = global().clone();
    {
        let mut state = core.state.lock().unwrap();
        if state.run_state == RunState::Stopping {
            return;
        }
        if state.run_state == RunState::Stopped {
            drop(state);
            if exit_after {
                core.notify(UiEvent::Quit);
            }
            return;
        }
        state.run_state = RunState::Stopping;
        state.start_desktop = false;
    }
    core.cancel.store(true, Ordering::Release);
    core.apk_cancel.store(true, Ordering::Release);
    core.pending_apks.lock().unwrap().clear();
    core.pending_launches.lock().unwrap().clear();
    core.notify(UiEvent::StateChanged);
    let exit_timeout = core.config().exit_timeout_secs;
    core.notify(UiEvent::Progress(
        OperationStage::SavingState,
        format!("Ожидание сохранения снапшота: до {exit_timeout} с."),
    ));
    thread::spawn(move || {
        let _lifecycle = core.lifecycle.lock().unwrap();
        log_line!("Остановка: грациозное завершение");
        let emulator = core
            .state
            .lock()
            .unwrap()
            .emulator
            .as_ref()
            .and_then(|process| process.try_clone().ok());
        let deadline = Instant::now() + Duration::from_secs(exit_timeout);
        if let Some(process) = emulator {
            if !process.is_finished().unwrap_or(true) {
                let _ = core.device_output(&strings(&["emu", "kill"]), Duration::from_secs(5));
                while !process.is_finished().unwrap_or(true) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(100));
                }
                if !process.is_finished().unwrap_or(true) {
                    log_line!(
                        "Грациозный таймаут {exit_timeout} с: жёсткая очистка Job Object"
                    );
                }
            }
        }
        cleanup_adb_and_job(&core);
        if let Some(dir) = core.state.lock().unwrap().snapshot_to_clean.take() {
            remove_snapshot_dir(&dir);
        }
        let _apk = core.apk_lock.lock().unwrap();
        let mut state = core.state.lock().unwrap();
        state.emulator = None;
        state.adb_server = None;
        state.extra_scrcpy.clear();
        state.desktop_visible = false;
        state.start_desktop = false;
        drop(state);
        core.cancel.store(false, Ordering::Release);
        core.set_state(RunState::Stopped);
        core.notify(UiEvent::HideProgress);
        log_line!("Остановка завершена");
        if exit_after {
            core.notify(UiEvent::Quit);
        } else {
            maybe_auto_stop();
        }
    });
}

pub fn show_project_info() {
    log_line!("{PROJECT_NAME}: {}", global().root.display());
}

struct WindowSearch {
    pids: Vec<u32>,
    main: HWND,
    main_score: i32,
    windows: Vec<HWND>,
}

unsafe extern "system" fn find_window_proc(hwnd: HWND, param: LPARAM) -> i32 {
    let search = unsafe { &mut *(param as *mut WindowSearch) };
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if !search.pids.contains(&pid) || IsWindow(hwnd) == 0 {
            return 1;
        }
        let titled = GetWindowTextLengthW(hwnd) > 0;
        let mut title_units = [0u16; 256];
        let title_len = GetWindowTextW(hwnd, title_units.as_mut_ptr(), title_units.len() as i32);
        let title = String::from_utf16_lossy(&title_units[..title_len.max(0) as usize]);
        let mut class_units = [0u16; 128];
        let class_len = GetClassNameW(hwnd, class_units.as_mut_ptr(), class_units.len() as i32);
        let class = String::from_utf16_lossy(&class_units[..class_len.max(0) as usize]);
        if !class.starts_with("Qt") {
            return 1;
        }
        let is_main = title.contains("Android Emulator");
        let is_toolbar = class.contains("ToolSaveBits") || title == "Emulator";
        if is_toolbar && !search.windows.contains(&hwnd) {
            search.windows.push(hwnd);
        }
        if is_main && GetWindow(hwnd, GW_OWNER).is_null() {
            let score = (if IsWindowVisible(hwnd) != 0 { 10 } else { 5 })
                + (if titled { 2 } else { 0 });
            if score > search.main_score {
                search.main_score = score;
                search.main = hwnd;
            }
            if !search.windows.contains(&hwnd) {
                search.windows.push(hwnd);
            }
        }
    }
    1
}

fn window_processes(emulator_pid: u32) -> Vec<u32> {
    let mut all: Vec<(u32, u32)> = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot.is_null() || snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return vec![emulator_pid];
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                all.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }
    let mut pids = vec![emulator_pid];
    let mut index = 0;
    while index < pids.len() {
        let parent = pids[index];
        for (pid, ppid) in &all {
            if *ppid == parent && !pids.contains(pid) {
                pids.push(*pid);
            }
        }
        index += 1;
    }
    pids
}

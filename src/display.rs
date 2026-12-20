use crate::core::{Core, RunState};
use crate::log_line;
use crate::process::{spawn, StdioMode};
use std::ffi::OsString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

static SHORTCUT_LOG_GENERATION: AtomicU64 = AtomicU64::new(1);

pub fn start_shortcut(core: &Arc<Core>, package: &str) -> Result<(), String> {
    let _display = core.display_lock.lock().unwrap();
    let config = core.config();
    let program = config.scrcpy_exe(&core.root);
    if !program.is_file() {
        return Err(format!("Не найден {}", program.display()));
    }
    let label = crate::shortcuts::display_name(package);
    let mut args = vec![
        OsString::from(format!("--serial={}", config.serial())),
        OsString::from("--no-audio"),
        OsString::from("--no-terminal-title"),
        OsString::from("--new-display"),
        OsString::from("--no-vd-system-decorations"),
        OsString::from(format!("--start-app={package}")),
        OsString::from(format!("--window-title={label} — DroidHub")),
    ];
    if config.keyboard_mode == "uhid" {
        args.push(OsString::from("--keyboard=uhid"));
    }
    let logs = config.logs(&core.root);
    let generation = SHORTCUT_LOG_GENERATION.fetch_add(1, Ordering::AcqRel);
    let stderr = logs.join(format!("scrcpy.app-{generation}.stderr.log"));
    let spawned = spawn(
        &core.job,
        &program,
        &args,
        &core.root,
        &core.environment(),
        StdioMode::Files {
            stdout: logs.join(format!("scrcpy.app-{generation}.stdout.log")),
            stderr: stderr.clone(),
        },
    )?;
    let process = spawned.process;
    log_line!("scrcpy приложения PID={} пакет={package}", process.pid);
    if process.wait(Duration::from_secs(2))? {
        return Err(format!(
            "scrcpy для {package} завершился с кодом {}. Подробности: {}",
            process.exit_code().unwrap_or(1),
            stderr.display()
        ));
    }
    if core.run_state() != RunState::Running {
        process.terminate();
        let _ = process.wait(Duration::from_secs(2));
        return Ok(());
    }
    let pid = process.pid;
    let monitor = process.try_clone()?;
    core.state.lock().unwrap().extra_scrcpy.push(process);
    let core = core.clone();
    thread::spawn(move || {
        match monitor.wait_forever() {
            Ok(()) => log_line!("Окно приложения PID={pid} закрыто"),
            Err(error) => log_line!("Ошибка монитора окна приложения: {error}"),
        }
        core.state
            .lock()
            .unwrap()
            .extra_scrcpy
            .retain(|process| process.pid != pid);
        crate::core::maybe_auto_stop();
    });
    Ok(())
}

use crate::core::{self, Core, OperationStage, RunState, UiEvent};
use crate::log_line;
use apk_info::Apk;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

pub fn submit(path: PathBuf) {
    let core = core::global().clone();
    if !path.is_file()
        || !(path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
            || crate::bundle::is_bundle(&path))
    {
        core.notify(UiEvent::Error(format!(
            "APK/APKM/XAPK/APKS-файл не найден или имеет неверное расширение: {}",
            path.display()
        )));
        return;
    }
    if core.run_state() == RunState::Stopping {
        core.notify(UiEvent::Error(
            "Дождитесь завершения остановки и повторите открытие APK.".into(),
        ));
        return;
    }
    core.apk_cancel.store(false, Ordering::Release);
    core.pending_apks.lock().unwrap().push_back(path);
    match core.run_state() {
        RunState::Stopped => core::start_for_install(),
        RunState::Starting => {}
        RunState::Running => spawn_drain(),
        RunState::Stopping => {
            core.notify(UiEvent::Error(
                "Дождитесь завершения остановки и повторите открытие APK.".into(),
            ));
        }
    }
}

pub fn spawn_drain() {
    let core = core::global().clone();
    if core
        .apk_worker_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    thread::spawn(move || {
        let _operation = core.apk_lock.lock().unwrap();
        loop {
            if core.apk_cancel.load(Ordering::Acquire) {
                core.pending_apks.lock().unwrap().clear();
                break;
            }
            let path = core.pending_apks.lock().unwrap().pop_front();
            let Some(path) = path else {
                break;
            };
            if core.run_state() != RunState::Running {
                core.notify(UiEvent::Error(
                    "Эмулятор остановлен до начала установки APK.".into(),
                ));
                continue;
            }
            match install_one(&core, &path) {
                Ok(true) => log_line!("APK обработан: {}", path.display()),
                Ok(false) => log_line!("Обработка APK отменена: {}", path.display()),
                Err(error) => {
                    log_line!("Ошибка APK {}: {error}", path.display());
                    core.notify(UiEvent::Error(error));
                }
            }
        }
        core.apk_worker_running.store(false, Ordering::Release);
        core.notify(UiEvent::HideProgress);
        if !core.pending_apks.lock().unwrap().is_empty()
            && core.run_state() == RunState::Running
            && !core.apk_cancel.load(Ordering::Acquire)
        {
            spawn_drain();
        } else {
            crate::core::maybe_auto_stop();
        }
    });
}

fn install_one(core: &Arc<Core>, path: &Path) -> Result<bool, String> {
    let bundle = crate::bundle::is_bundle(path);
    let mut package = if bundle {
        None
    } else {
        match Apk::new(path) {
            Ok(apk) => match apk.get_package_name() {
                Some(package) if !package.trim().is_empty() => Some(package),
                _ => None,
            },
            Err(error) => {
                log_line!("Парсер APK отклонён ({}): {error}", path.display());
                None
            }
        }
    };
    let before = if package.is_none() && !bundle {
        Some(list_third_party(core)?)
    } else {
        None
    };
    let filename = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    core.notify(UiEvent::Progress(OperationStage::Installing, filename));
    let output;
    if bundle {
        let prepared = match crate::bundle::prepare(core, path) {
            Ok(prepared) => prepared,
            Err(_error) if core.apk_cancel.load(Ordering::Acquire) => return Ok(false),
            Err(error) => return Err(error),
        };
        package = Some(prepared.package.clone());
        let mut arguments = vec![OsString::from("install-multiple"), OsString::from("-r")];
        arguments.extend(
            prepared
                .paths
                .iter()
                .map(|path| path.as_os_str().to_os_string()),
        );
        output = core.device_output_cancellable(
            &arguments,
            Duration::from_secs(300),
            Some(&core.apk_cancel),
        )?;
    } else {
        output = core.device_output_cancellable(
            &[
                OsString::from("install"),
                OsString::from("-r"),
                path.as_os_str().to_os_string(),
            ],
            Duration::from_secs(180),
            Some(&core.apk_cancel),
        )?;
    }
    if output.cancelled {
        log_line!("Установка APK отменена");
        return Ok(false);
    }
    if core.apk_cancel.load(Ordering::Acquire) {
        return Ok(false);
    }
    if output.timed_out || output.code != 0 {
        return Err(format!(
            "adb install/install-multiple завершился с ошибкой (код {}, таймаут {}):\n{}\n{}",
            output.code,
            output.timed_out,
            output.stdout_text(),
            output.stderr_text()
        ));
    }
    if package.is_none() {
        let after = list_third_party(core)?;
        let before = before.unwrap_or_default();
        let added: Vec<String> = after.difference(&before).cloned().collect();
        if added.len() == 1 {
            package = added.first().cloned();
        } else {
            return Err(format!(
                "Не удалось определить имя пакета: бинарный Manifest не разобран, а pm diff дал {} новых пакетов.",
                added.len()
            ));
        }
    }
    let package = package.ok_or_else(|| "APK не содержит имени пакета".to_string())?;
    crate::shortcuts::remember_install(core, &package, path);
    log_line!("Установлено приложение: {package}");
    Ok(true)
}

pub(crate) fn list_third_party(core: &Arc<Core>) -> Result<BTreeSet<String>, String> {
    let output = core.device_output_cancellable(
        &["shell".into(), "pm".into(), "list".into(), "packages".into(), "-3".into()],
        Duration::from_secs(15),
        Some(&core.apk_cancel),
    )?;
    if output.code != 0 || output.timed_out || output.cancelled {
        return Err(format!(
            "pm list packages -3 завершился с ошибкой: {}",
            output.stderr_text()
        ));
    }
    Ok(output
        .stdout_text()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:").map(str::to_string))
        .collect())
}

pub fn cancel_operation() {
    let core = core::global();
    core.apk_cancel.store(true, Ordering::Release);
    core.pending_apks.lock().unwrap().clear();
    if core.run_state() == RunState::Starting {
        core::stop(false);
    } else {
        core.notify(UiEvent::HideProgress);
    }
}

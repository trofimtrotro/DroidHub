use crate::core::{self, OperationStage, RunState, UiEvent};
use crate::log_line;
use std::sync::atomic::Ordering;
use std::thread;

pub fn valid_package(package: &str) -> bool {
    let mut parts = package.split('.');
    package.len() <= 256
        && parts.clone().count() >= 2
        && parts.all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

pub fn submit(package: String) {
    let core = core::global().clone();
    if !valid_package(&package) {
        core.notify(UiEvent::Error(format!(
            "Некорректное имя Android-пакета: {package}"
        )));
        return;
    }
    if core.run_state() == RunState::Stopping {
        core.notify(UiEvent::Error(
            "Дождитесь завершения остановки и повторите запуск приложения.".into(),
        ));
        return;
    }
    core.pending_launches.lock().unwrap().push_back(package);
    match core.run_state() {
        RunState::Stopped => core::start_for_app(),
        RunState::Starting => {}
        RunState::Running => spawn_drain(),
        RunState::Stopping => unreachable!(),
    }
}

pub fn spawn_drain() {
    let core = core::global().clone();
    if core
        .launch_worker_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    thread::spawn(move || {
        let _operation = core.launch_lock.lock().unwrap();
        loop {
            let package = core.pending_launches.lock().unwrap().pop_front();
            let Some(package) = package else {
                break;
            };
            if core.run_state() != RunState::Running {
                core.notify(UiEvent::Error(
                    "Эмулятор остановлен до запуска приложения.".into(),
                ));
                continue;
            }
            core.notify(UiEvent::Progress(
                OperationStage::Launching,
                package.clone(),
            ));
            match crate::display::start_shortcut(&core, &package) {
                Ok(()) => log_line!("Приложение {package} открыто в отдельном окне"),
                Err(error) => {
                    log_line!("Ошибка запуска {package}: {error}");
                    core.notify(UiEvent::Error(error));
                }
            }
        }
        core.launch_worker_running.store(false, Ordering::Release);
        core.notify(UiEvent::HideProgress);
        if !core.pending_launches.lock().unwrap().is_empty()
            && core.run_state() == RunState::Running
        {
            spawn_drain();
        } else {
            crate::core::maybe_auto_stop();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::valid_package;

    #[test]
    fn package_names_are_validated_at_the_cli_boundary() {
        assert!(valid_package("com.example.app"));
        assert!(valid_package("com.example.game"));
        assert!(!valid_package("settings"));
        assert!(!valid_package("com.example.app;calc"));
        assert!(!valid_package("com..example"));
        assert!(!valid_package("com.example.app/activity"));
    }
}

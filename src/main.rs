#![windows_subsystem = "windows"]

mod config;
mod core;
mod display;
mod gfx;
mod hub;
mod apk;
mod bundle;
mod launch;
mod shortcuts;
mod icon;
mod theme;
mod logging;
mod process;
mod instance;
mod registry;
mod settings;
mod ui;
mod uninstall;

use std::sync::Arc;

pub const PROJECT_NAME: &str = "DroidHub";

enum Command {
    Run {
        autostart: bool,
        apks: Vec<std::path::PathBuf>,
        cold_start: bool,
        launch: Option<String>,
    },
    Register,
    Unregister,
    Uninstall,
}

fn main() {
    if let Err(error) = run() {
        logging::write(&error);
        ui::fatal(&error);
    }
}

fn run() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("Не удалось определить путь к droidlite.exe: {e}"))?;
    let root = exe
        .parent()
        .ok_or_else(|| "Не удалось определить папку droidlite.exe".to_string())?
        .to_path_buf();
    let config = config::load_or_create(&root)?;
    let logs = config.logs(&root);
    std::fs::create_dir_all(&logs)
        .map_err(|e| format!("Не удалось создать {}: {e}", logs.display()))?;
    logging::init(&logs.join("droidlite.log"))?;
    std::panic::set_hook(Box::new(|info| {
        crate::log_line!("Паника: {info}");
    }));
    log_line!("{PROJECT_NAME} запущен из {}", root.display());
    let command = parse_args()?;
    match command {
        Command::Register => {
            registry::register(&exe)?;
            ui::information(
                "DroidHub добавлен в «Открыть с помощью» для .apk, .apkm, .xapk и .apks с base.apk + config.*.\n\nВ Windows 11 выберите файл → «Открыть с помощью» → «Выбрать приложение» → DroidHub → «Всегда». Ключи UserChoice не изменялись.",
            );
            return Ok(());
        }
        Command::Unregister => {
            registry::unregister()?;
            ui::information("Ассоциации DroidHub с APK и наборами сплитов удалены. Ключи UserChoice не изменялись.");
            return Ok(());
        }
        Command::Run { .. } | Command::Uninstall => {}
    }
    let _instance = match instance::acquire()? {
        instance::Acquisition::Primary(instance) => instance,
        instance::Acquisition::Secondary => {
            match command {
                Command::Run { apks, launch, autostart, .. } => {
                    let mut sent = false;
                    for path in apks {
                        instance::send_to_primary(instance::Message::Apk(path))?;
                        sent = true;
                    }
                    if let Some(package) = launch {
                        instance::send_to_primary(instance::Message::Launch(package))?;
                        sent = true;
                    }
                    if !sent || autostart {
                        instance::send_to_primary(instance::Message::ShowHub)?;
                    }
                }
                Command::Uninstall => {
                    return Err("Сначала закройте работающий DroidHub и повторите --uninstall.".into());
                }
                _ => {}
            }
            return Ok(());
        }
    };
    if matches!(command, Command::Uninstall) {
        uninstall::run(&root)?;
        return Ok(());
    }
    let core = Arc::new(core::Core::new(root, config)?);
    if let Command::Run { cold_start: true, .. } = command {
        core.force_cold_boot();
    }
    core::install(core)?;
    core::show_project_info();
    instance::spawn_server();
    let Command::Run { autostart, apks, launch, .. } = command else {
        unreachable!()
    };
    hub::run(autostart, apks, launch)
}

fn parse_args() -> Result<Command, String> {
    let mut autostart = false;
    let mut cold_start = false;
    let mut apks = Vec::new();
    let mut launch = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--start" {
            autostart = true;
        } else if argument == "--cold-start" {
            autostart = true;
            cold_start = true;
        } else if argument == "--register" {
            return Ok(Command::Register);
        } else if argument == "--unregister" {
            return Ok(Command::Unregister);
        } else if argument == "--uninstall" {
            return Ok(Command::Uninstall);
        } else if argument == "--launch" {
            let package = arguments
                .next()
                .ok_or_else(|| "После --launch укажите имя пакета.".to_string())?
                .to_string_lossy()
                .into_owned();
            if launch.replace(package).is_some() {
                return Err("За один запуск можно передать только один --launch.".into());
            }
        } else if argument.to_string_lossy().starts_with('-') {
            return Err(format!("Неизвестный аргумент: {}", argument.to_string_lossy()));
        } else {
            let path = std::fs::canonicalize(&argument).map_err(|e| {
                format!("Не удалось открыть пакет {}: {e}", argument.to_string_lossy())
            })?;
            apks.push(path);
        }
    }
    if !apks.is_empty() && launch.is_some() {
        return Err("APK/набор и --launch нельзя передавать одновременно.".into());
    }
    Ok(Command::Run { autostart, apks, cold_start, launch })
}

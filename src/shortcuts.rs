use crate::core::{self, Core, RunState, UiEvent};
use crate::{icon, launch, log_line};
use apk_info::Apk;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppRecord {
    pub package: String,
    pub label: Option<String>,
    pub source_apk: Option<PathBuf>,
    pub shortcut: Option<PathBuf>,
}

#[derive(Default, Serialize, Deserialize)]
struct AppStore {
    #[serde(default)]
    apps: BTreeMap<String, AppRecord>,
}

fn store_path(root: &Path) -> PathBuf {
    root.join("apps.toml")
}

pub fn load(root: &Path) -> BTreeMap<String, AppRecord> {
    let path = store_path(root);
    match fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<AppStore>(&text) {
            Ok(store) => store.apps,
            Err(error) => {
                log_line!("Не удалось разобрать {}: {error}", path.display());
                BTreeMap::new()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(error) => {
            log_line!("Не удалось прочитать {}: {error}", path.display());
            BTreeMap::new()
        }
    }
}

fn save(core: &Core, apps: &BTreeMap<String, AppRecord>) -> Result<(), String> {
    let store = AppStore { apps: apps.clone() };
    let text = toml::to_string_pretty(&store)
        .map_err(|e| format!("Не удалось сериализовать apps.toml: {e}"))?;
    let path = store_path(&core.root);
    fs::write(&path, text).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))
}

fn label_from_apk(path: &Path) -> Option<String> {
    Apk::new(path)
        .ok()?
        .get_application_label()
        .map(|label| label.trim().to_string())
        .filter(|label| !label.is_empty())
}

pub fn remember_install(core: &Arc<Core>, package: &str, source: &Path) {
    let label = label_from_apk(source);
    {
        let mut apps = core.known_apps.lock().unwrap();
        let record = apps.entry(package.to_string()).or_insert_with(|| AppRecord {
            package: package.to_string(),
            ..AppRecord::default()
        });
        record.label = label.or_else(|| record.label.clone());
        record.source_apk = Some(source.to_path_buf());
        if let Err(error) = save(core, &apps) {
            log_line!("Не удалось сохранить список приложений: {error}");
        }
    }
    let icon_path = core.root.join("icons").join(format!("{package}.ico"));
    if let Some(parent) = icon_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match icon::from_apk(source, &icon_path) {
        Ok(extracted) => log_line!(
            "Иконка {package}: {}",
            if extracted { "PNG из APK" } else { "DroidLite" }
        ),
        Err(error) => {
            log_line!("Не удалось сохранить иконку {package}: {error}");
            let _ = icon::fallback(&icon_path);
        }
    }
    core.notify(UiEvent::AppsChanged);
}

pub fn list() -> Vec<AppRecord> {
    let mut apps: Vec<_> = core::global().known_apps.lock().unwrap().values().cloned().collect();
    apps.sort_by_key(|app| {
        app.label
            .as_deref()
            .unwrap_or(&app.package)
            .to_lowercase()
    });
    apps
}

pub fn display_name(package: &str) -> String {
    core::global()
        .known_apps
        .lock()
        .unwrap()
        .get(package)
        .and_then(|app| app.label.clone())
        .filter(|label| !label.trim().is_empty())
        .unwrap_or_else(|| package.to_string())
}

pub fn refresh_installed() {
    let core = core::global().clone();
    if core.run_state() != RunState::Running {
        return;
    }
    thread::spawn(move || {
        let packages = match crate::apk::list_third_party(&core) {
            Ok(packages) => packages,
            Err(error) => {
                log_line!("Не удалось обновить список приложений: {error}");
                return;
            }
        };
        let mut apps = core.known_apps.lock().unwrap();
        let mut changed = false;
        for package in packages {
            if !launch::valid_package(&package) {
                continue;
            }
            if !apps.contains_key(&package) {
                apps.insert(
                    package.clone(),
                    AppRecord {
                        package,
                        ..AppRecord::default()
                    },
                );
                changed = true;
            }
        }
        drop(apps);
        if changed {
            let apps = core.known_apps.lock().unwrap();
            if let Err(error) = save(&core, &apps) {
                log_line!("Не удалось сохранить список приложений: {error}");
            }
            drop(apps);
            core.notify(UiEvent::AppsChanged);
        }
    });
}


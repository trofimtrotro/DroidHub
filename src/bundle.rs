use crate::core::Core;
use crate::{launch, log_line};
use apk_info::{apk::find_base_apk, models::XAPKManifest, Apk, ZipEntry};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MAX_ENTRY_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn is_bundle(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["apkm", "xapk", "apks"]
            .iter()
            .any(|expected| extension.eq_ignore_ascii_case(expected))
    })
}

struct TempDirectory {
    path: PathBuf,
}

impl TempDirectory {
    fn create(parent: &Path) -> Result<Self, String> {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать {}: {e}", parent.display()))?;
        for _ in 0..100 {
            let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "bundle-{}-{sequence}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "Не удалось создать временную папку {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        Err("Не удалось выделить уникальную временную папку для набора APK".into())
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        // Удаляется только новая папка, созданная этим экземпляром для распаковки.
        if let Err(error) = fs::remove_dir_all(&self.path) {
            log_line!(
                "Не удалось удалить временную папку набора {}: {error}",
                self.path.display()
            );
        }
    }
}

pub struct PreparedBundle {
    pub package: String,
    pub paths: Vec<PathBuf>,
    _temporary: TempDirectory,
}

fn device_text(core: &Arc<Core>, args: &[&str], operation: &str) -> Result<String, String> {
    let arguments: Vec<_> = args.iter().map(|value| value.into()).collect();
    let output = core.device_output_cancellable(
        &arguments,
        Duration::from_secs(15),
        Some(&core.apk_cancel),
    )?;
    if output.cancelled {
        return Err(format!("{operation}: операция отменена"));
    }
    if output.timed_out || output.code != 0 {
        return Err(format!(
            "{operation}: код {}, таймаут {}\n{}\n{}",
            output.code,
            output.timed_out,
            output.stdout_text(),
            output.stderr_text()
        ));
    }
    Ok(output.stdout_text())
}

fn validate_abilist(text: &str) -> Result<(), String> {
    let abis: Vec<_> = text
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect();
    if abis.contains(&"x86_64") {
        log_line!("ABI гостя: {}; выбран x86_64", abis.join(","));
        Ok(())
    } else {
        Err(format!(
            "В ro.product.cpu.abilist нет x86_64 (получено: {}). Автоматический выбор другого ABI запрещён.",
            text.trim()
        ))
    }
}

fn parse_density(text: &str) -> Result<u32, String> {
    for prefix in ["Override density:", "Physical density:"] {
        if let Some(value) = text.lines().rev().find_map(|line| {
            line.trim()
                .strip_prefix(prefix)
                .and_then(|value| value.trim().parse::<u32>().ok())
        }) {
            if value > 0 {
                return Ok(value);
            }
        }
    }
    Err(format!("Не удалось определить плотность из wm density: {}", text.trim()))
}

fn config_token(name: &str) -> Option<String> {
    let filename = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let stem = filename.strip_suffix(".apk")?;
    stem.strip_prefix("config.")
        .or_else(|| stem.strip_prefix("split_config."))
        .map(str::to_lowercase)
}

fn density_value(token: &str) -> Option<u32> {
    match token {
        "ldpi" => Some(120),
        "mdpi" => Some(160),
        "tvdpi" => Some(213),
        "hdpi" => Some(240),
        "xhdpi" => Some(320),
        "xxhdpi" => Some(480),
        "xxxhdpi" => Some(640),
        _ => None,
    }
}

fn is_other_abi(token: &str) -> bool {
    [
        "armeabi",
        "armeabi_v7a",
        "armeabi-v7a",
        "arm64_v8a",
        "arm64-v8a",
        "x86",
        "mips",
        "mips64",
        "riscv64",
    ]
    .contains(&token)
}

fn is_language(token: &str) -> bool {
    let language = token
        .split_once("-r")
        .map_or(token, |(language, _)| language);
    (2..=3).contains(&language.len()) && language.bytes().all(|value| value.is_ascii_alphabetic())
}

fn select_entries(names: &[String], base: &str, density: u32) -> Result<Vec<String>, String> {
    if names.iter().filter(|name| name.as_str() == base).count() != 1 {
        return Err("Базовый APK отсутствует или встречается в наборе несколько раз.".into());
    }
    let mut abi = Vec::new();
    let mut densities = Vec::new();
    let mut russian = Vec::new();
    let mut english = Vec::new();
    let mut unknown = Vec::new();
    for name in names {
        if name == base {
            continue;
        }
        if !name.to_ascii_lowercase().ends_with(".apk") {
            continue;
        }
        let Some(token) = config_token(name) else {
            unknown.push(name.clone());
            continue;
        };
        match token.as_str() {
            "x86_64" => abi.push(name.clone()),
            "ru" => russian.push(name.clone()),
            "en" => english.push(name.clone()),
            "nodpi" | "anydpi" => {}
            _ if is_other_abi(&token) => {}
            _ if density_value(&token).is_some() => {
                densities.push((density_value(&token).unwrap(), name.clone()));
            }
            _ if is_language(&token) => {}
            _ => unknown.push(name.clone()),
        }
    }
    if !unknown.is_empty() {
        return Err(format!(
            "В наборе есть неподдерживаемые или неоднозначные APK: {}. Установка остановлена, одиночный base.apk не устанавливался.",
            unknown.join(", ")
        ));
    }
    if abi.len() != 1 {
        return Err(format!(
            "Ожидался ровно один config.x86_64.apk, найдено: {}. Установка одиночного base.apk запрещена.",
            abi.len()
        ));
    }
    let mut selected = vec![base.to_string(), abi.remove(0)];
    if !densities.is_empty() {
        let best_distance = densities
            .iter()
            .map(|(value, _)| value.abs_diff(density))
            .min()
            .unwrap();
        let mut best: Vec<_> = densities
            .into_iter()
            .filter(|(value, _)| value.abs_diff(density) == best_distance)
            .collect();
        if best.len() != 1 {
            return Err(format!(
                "Несколько сплитов одинаково близки к плотности {density}: {}. Выбор остановлен.",
                best.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        selected.push(best.remove(0).1);
    }
    for (language, candidates) in [("ru", russian), ("en", english)] {
        if candidates.len() > 1 {
            return Err(format!("Языковой сплит {language} встречается несколько раз."));
        }
        selected.extend(candidates);
    }
    Ok(selected)
}

fn explicit_base(zip: &ZipEntry) -> Result<String, String> {
    let mut candidates = Vec::new();
    if zip.contains("base.apk") {
        candidates.push("base.apk".to_string());
    }
    if zip.contains("manifest.json") {
        let (json, _) = zip
            .read("manifest.json")
            .map_err(|error| format!("Не удалось прочитать manifest.json: {error}"))?;
        let manifest = XAPKManifest::from_json(&json)
            .map_err(|error| format!("Не удалось разобрать manifest.json: {error}"))?;
        candidates.extend(
            manifest
                .base_apk_names()
                .filter(|name| zip.contains(name)),
        );
    }
    candidates.sort();
    candidates.dedup();
    if candidates.len() != 1 {
        return Err(format!(
            "Базовый APK должен быть задан явно как base.apk или в XAPK manifest; найдено кандидатов: {}. Автоматическое угадывание запрещено.",
            candidates.len()
        ));
    }
    Ok(candidates.remove(0))
}

fn check_entry_header(zip: &ZipEntry, name: &str) -> Result<u64, String> {
    let info = zip
        .entry_info(name)
        .ok_or_else(|| format!("Нет метаданных ZIP для {name}"))?;
    if info.tampered {
        return Err(format!("Повреждённые ZIP-заголовки у {name}; установка остановлена."));
    }
    if info.uncompressed_size > MAX_ENTRY_BYTES {
        return Err(format!("APK {name} превышает безопасный предел 1 ГиБ."));
    }
    Ok(info.uncompressed_size)
}

pub fn prepare(core: &Arc<Core>, path: &Path) -> Result<PreparedBundle, String> {
    let zip = ZipEntry::open(path)
        .map_err(|error| format!("Не удалось открыть ZIP набора {}: {error}", path.display()))?;
    let base = explicit_base(&zip)?;
    check_entry_header(&zip, &base)?;
    let metadata = Apk::new(path)
        .map_err(|error| format!("Не удалось разобрать набор {}: {error}", path.display()))?;
    let package = metadata
        .get_package_name()
        .filter(|package| launch::valid_package(package))
        .ok_or_else(|| "Базовый APK набора не содержит корректного имени пакета".to_string())?;
    let expected_version = metadata.get_version_code();

    let abilist = device_text(
        core,
        &["shell", "getprop", "ro.product.cpu.abilist"],
        "Чтение ABI гостя",
    )?;
    validate_abilist(&abilist)?;
    let density_text = device_text(core, &["shell", "wm", "density"], "Чтение плотности гостя")?;
    let density = parse_density(&density_text)?;

    let (parsed_base, _) = find_base_apk(&zip)
        .map_err(|error| format!("Не удалось найти базовый APK: {error}"))?
        .ok_or_else(|| "Файл является одиночным APK, а не набором сплитов".to_string())?;
    if parsed_base != base {
        return Err(format!(
            "Парсер выбрал другой базовый APK ({parsed_base} вместо {base}); установка остановлена."
        ));
    }
    let names: Vec<String> = zip.namelist().map(str::to_owned).collect();
    if names.iter().any(|name| {
        name.to_ascii_lowercase().ends_with(".obb") || name.to_ascii_lowercase().contains("/obb/")
    }) {
        return Err("Набор содержит OBB-данные; их автоматическая установка не поддерживается.".into());
    }
    let selected = select_entries(&names, &base, density)?;
    let mut total = 0u64;
    for name in &selected {
        let uncompressed_size = check_entry_header(&zip, name)?;
        total = total
            .checked_add(uncompressed_size)
            .ok_or("Переполнение размера выбранных APK")?;
    }
    if total > MAX_TOTAL_BYTES {
        return Err("Выбранные APK превышают безопасный общий предел 2 ГиБ.".into());
    }

    let temporary = TempDirectory::create(&core.config().logs(&core.root).join("tmp"))?;
    let mut paths = Vec::new();
    for (index, name) in selected.iter().enumerate() {
        if core.apk_cancel.load(Ordering::Acquire) {
            return Err("Распаковка набора отменена".into());
        }
        let (bytes, _) = zip
            .read(name)
            .map_err(|error| format!("Не удалось извлечь {name}: {error}"))?;
        let expected = zip.entry_info(name).unwrap().uncompressed_size;
        if bytes.len() as u64 != expected {
            return Err(format!("Размер извлечённого {name} не совпадает с ZIP-метаданными."));
        }
        // Имя формируем сами: путь из ZIP никогда не попадает в файловую систему.
        let local = temporary.path.join(format!("{index:02}.apk"));
        fs::write(&local, bytes)
            .map_err(|error| format!("Не удалось записать {}: {error}", local.display()))?;
        let parsed = Apk::new(&local)
            .map_err(|error| format!("Извлечённый {name} не является корректным APK: {error}"))?;
        if parsed.get_package_name().as_deref() != Some(package.as_str()) {
            return Err(format!("Имя пакета в {name} не совпадает с базовым APK."));
        }
        if expected_version.is_some()
            && parsed.get_version_code().is_some()
            && parsed.get_version_code() != expected_version
        {
            return Err(format!("Версия {name} не совпадает с базовым APK."));
        }
        paths.push(local);
    }
    log_line!(
        "Набор {}: пакет={package}, density={density}, файлы={}, байт={total}",
        path.display(),
        selected.join(", ")
    );
    Ok(PreparedBundle {
        package,
        paths,
        _temporary: temporary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn bundle_selects_x86_64_nearest_density_and_russian() {
        let entries = names(&[
            "config.ldpi.apk",
            "config.ru.apk",
            "config.x86_64.apk",
            "base.apk",
            "config.mdpi.apk",
            "config.hdpi.apk",
            "config.x86.apk",
            "config.xxhdpi.apk",
            "config.xhdpi.apk",
            "config.xxxhdpi.apk",
        ]);
        assert_eq!(
            select_entries(&entries, "base.apk", 420).unwrap(),
            names(&[
                "base.apk",
                "config.x86_64.apk",
                "config.xxhdpi.apk",
                "config.ru.apk"
            ])
        );
    }

    #[test]
    fn xapk_names_and_english_are_supported() {
        let entries = names(&[
            "manifest.json",
            "com.example.apk",
            "split_config.x86_64.apk",
            "split_config.xhdpi.apk",
            "split_config.en.apk",
            "split_config.ru.apk",
            "split_config.de.apk",
        ]);
        assert_eq!(
            select_entries(&entries, "com.example.apk", 320).unwrap(),
            names(&[
                "com.example.apk",
                "split_config.x86_64.apk",
                "split_config.xhdpi.apk",
                "split_config.ru.apk",
                "split_config.en.apk"
            ])
        );
    }

    #[test]
    fn base_is_never_installed_without_exactly_one_abi_split() {
        let entries = names(&["base.apk", "config.ru.apk"]);
        assert!(select_entries(&entries, "base.apk", 420).is_err());
        let duplicate = names(&[
            "base.apk",
            "config.x86_64.apk",
            "nested/config.x86_64.apk",
        ]);
        assert!(select_entries(&duplicate, "base.apk", 420).is_err());
    }

    #[test]
    fn density_ties_and_unknown_features_stop_selection() {
        let tie = names(&[
            "base.apk",
            "config.x86_64.apk",
            "config.hdpi.apk",
            "config.xhdpi.apk",
        ]);
        assert!(select_entries(&tie, "base.apk", 280).is_err());
        let feature = names(&["base.apk", "config.x86_64.apk", "dynamic_feature.apk"]);
        assert!(select_entries(&feature, "base.apk", 420).is_err());
    }

    #[test]
    fn density_prefers_override_and_abi_requires_x86_64() {
        assert_eq!(parse_density("Physical density: 420\nOverride density: 320\n").unwrap(), 320);
        assert!(validate_abilist("x86_64,x86,arm64-v8a\n").is_ok());
        assert!(validate_abilist("arm64-v8a,armeabi-v7a\n").is_err());
    }
}

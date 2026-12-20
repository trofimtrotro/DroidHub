use crate::{log_line, registry, ui};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn run(root: &Path) -> Result<(), String> {
    registry::unregister()?;
    if !ui::confirm_delete(&format!(
        "Ключи ассоциации DroidLite удалены.\n\nУдалить всю папку {}?\n\nБудут удалены портативные SDK, AVD, снапшоты и настройки внутри этой папки. Исходники в C:\\dev\\droidlite и прежние файлы в C:\\android не затрагиваются.\n\n«Нет» оставляет все файлы и выбрано по умолчанию.",
        root.display()
    )) {
        log_line!("Удаление папки отменено пользователем; удалены только ключи реестра");
        return Ok(());
    }
    let root = validate_root(root)?;
    schedule_delete(&root)
}

fn validate_root(root: &Path) -> Result<PathBuf, String> {
    if !root.to_string_lossy().eq_ignore_ascii_case(r"C:\DroidLite") {
        return Err("Удаление разрешено только для C:\\DroidLite".into());
    }
    if !root.is_absolute() || root.file_name().is_none() {
        return Err("Удаление отклонено: небезопасный корневой путь".into());
    }
    if !root.join("droidlite.exe").is_file() || !root.join("config.toml").is_file() {
        return Err("Удаление отклонено: в папке нет droidlite.exe и config.toml".into());
    }
    let text = root.to_string_lossy();
    if text.contains(['%', '"', '\r', '\n']) {
        return Err("Удаление отклонено: специальные символы в пути".into());
    }
    let canonical = std::fs::canonicalize(root)
        .map_err(|e| format!("Не удалось проверить путь удаления: {e}"))?;
    let canonical_text = canonical.to_string_lossy().into_owned();
    let canonical_text = canonical_text.strip_prefix("\\\\?\\").unwrap_or(&canonical_text);
    if !canonical_text.eq_ignore_ascii_case(&text) {
        return Err("Удаление отклонено: путь содержит ссылку или junction".into());
    }
    let uppercase = text.to_uppercase();
    for variable in ["WINDIR", "USERPROFILE", "PROGRAMFILES", "PROGRAMFILES(X86)"] {
        if let Ok(reserved) = std::env::var(variable) {
            if uppercase == reserved.to_uppercase() {
                return Err(format!("Удаление системной папки {reserved} запрещено"));
            }
        }
    }
    Ok(root.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::validate_root;
    use std::path::Path;

    #[test]
    fn old_or_disposable_roots_are_rejected() {
        assert!(validate_root(Path::new(r"C:\android")).is_err());
        assert!(validate_root(Path::new(r"C:\DroidLite-test")).is_err());
    }
}

fn schedule_delete(root: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x00000008;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let script = format!(
        "timeout /t 2 /nobreak >nul & rd /s /q \"{}\"",
        root.to_string_lossy()
    );
    Command::new("cmd.exe")
        .args(["/C", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Не удалось запланировать удаление папки: {e}"))?;
    log_line!("Удаление {} запланировано после выхода", root.display());
    Ok(())
}

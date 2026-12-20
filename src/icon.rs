use apk_info::Apk;
use std::fs;
use std::path::Path;

const FALLBACK_PNG: &[u8] = include_bytes!("../assets/droidlite.png");
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || bytes.get(..8)? != PNG_SIGNATURE || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn write_ico(path: &Path, png: &[u8]) -> Result<(), String> {
    let (width, height) = png_dimensions(png).ok_or("Иконка не является корректным PNG")?;
    let length = u32::try_from(png.len()).map_err(|_| "PNG иконки слишком большой")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать {}: {e}", parent.display()))?;
    }
    let mut ico = Vec::with_capacity(22 + png.len());
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.push(if width >= 256 { 0 } else { width as u8 });
    ico.push(if height >= 256 { 0 } else { height as u8 });
    ico.extend_from_slice(&[0, 0]);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&length.to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(png);
    fs::write(path, ico).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))
}

pub fn fallback(path: &Path) -> Result<(), String> {
    write_ico(path, FALLBACK_PNG)
}

pub fn from_apk(apk_path: &Path, destination: &Path) -> Result<bool, String> {
    let apk = match Apk::new(apk_path) {
        Ok(apk) => apk,
        Err(error) => {
            crate::log_line!("Не удалось разобрать APK для иконки {}: {error}", apk_path.display());
            fallback(destination)?;
            return Ok(false);
        }
    };
    let declared = apk.get_application_icon();
    if declared.as_deref().is_some_and(|name| name.ends_with(".xml")) {
        fallback(destination)?;
        return Ok(false);
    }
    let stem = declared.as_deref().and_then(|name| {
        Path::new(name)
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
    });
    let zip = match apk.get_base_zip() {
        Ok(zip) => zip,
        Err(error) => {
            crate::log_line!("Не удалось открыть базовый APK для иконки {}: {error}", apk_path.display());
            fallback(destination)?;
            return Ok(false);
        }
    };
    let names: Vec<String> = zip
        .namelist()
        .filter(|name| {
            name.starts_with("res/")
                && (name.contains("/mipmap") || name.contains("/drawable") || name.starts_with("res/mipmap") || name.starts_with("res/drawable"))
                && name.ends_with(".png")
                && stem.as_ref().is_none_or(|stem| {
                    Path::new(name)
                        .file_stem()
                        .is_some_and(|value| value.to_string_lossy() == stem.as_str())
                })
        })
        .map(str::to_owned)
        .collect();
    let mut best: Option<(u64, usize, Vec<u8>)> = None;
    for name in names {
        let Ok((bytes, _)) = zip.read(&name) else {
            continue;
        };
        let Some((width, height)) = png_dimensions(&bytes) else {
            continue;
        };
        let area = u64::from(width) * u64::from(height);
        if best.as_ref().is_none_or(|(best_area, best_size, _)| {
            (area, bytes.len()) > (*best_area, *best_size)
        }) {
            best = Some((area, bytes.len(), bytes));
        }
    }
    if let Some((_, _, png)) = best {
        write_ico(destination, &png)?;
        Ok(true)
    } else {
        fallback(destination)?;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_is_a_png_backed_ico() {
        let path = std::env::temp_dir().join(format!("droidlite-icon-{}.ico", std::process::id()));
        fallback(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(&bytes[22..30], PNG_SIGNATURE);
        assert_eq!(png_dimensions(&bytes[22..]), Some((256, 256)));
    }
}

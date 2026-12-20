use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sdk_dir: PathBuf,
    pub avd_home: PathBuf,
    pub user_home: PathBuf,
    pub scrcpy_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub avd_name: String,
    pub adb_server_port: u16,
    pub console_port: u16,
    pub ram_mb: u32,
    pub cpu_cores: u32,
    pub quick_boot: bool,
    pub exit_timeout_secs: u64,
    pub gpu_mode: String,
    pub animation_scale: f64,
    pub keyboard_mode: String,
    pub dns_servers: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sdk_dir: "sdk".into(),
            avd_home: "avd".into(),
            user_home: "userhome".into(),
            scrcpy_dir: "scrcpy".into(),
            logs_dir: "logs".into(),
            avd_name: "droid".into(),
            adb_server_port: 5038,
            console_port: 5554,
            ram_mb: 4096,
            cpu_cores: 4,
            quick_boot: true,
            exit_timeout_secs: 60,
            gpu_mode: "host".into(),
            animation_scale: 1.0,
            keyboard_mode: "sdk".into(),
            dns_servers: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.avd_name.trim().is_empty() {
            return Err("avd_name не может быть пустым".into());
        }
        if self.avd_home.as_os_str().is_empty() {
            return Err("avd_home не может быть пустым".into());
        }
        if self.adb_server_port == 5037 {
            return Err("adb_server_port должен отличаться от стандартного 5037".into());
        }
        if self.console_port < 5554 || self.console_port > 5682 || self.console_port % 2 != 0 {
            return Err("console_port должен быть чётным числом от 5554 до 5682".into());
        }
        if !(512..=16384).contains(&self.ram_mb) {
            return Err("ram_mb должен быть в диапазоне 512…16384".into());
        }
        if !(1..=16).contains(&self.cpu_cores) {
            return Err("cpu_cores должен быть в диапазоне 1…16".into());
        }
        if !(5..=300).contains(&self.exit_timeout_secs) {
            return Err("exit_timeout_secs должен быть в диапазоне 5…300".into());
        }
        if !["auto", "host", "software", "lavapipe", "swiftshader", "swangle"]
            .contains(&self.gpu_mode.as_str())
        {
            return Err("gpu_mode должен быть одним из режимов emulator -help-gpu".into());
        }
        if ![0.0, 0.5, 1.0].contains(&self.animation_scale) {
            return Err("animation_scale должен быть 0.0, 0.5 или 1.0".into());
        }
        if !["sdk", "uhid"].contains(&self.keyboard_mode.as_str()) {
            return Err("keyboard_mode должен быть sdk или uhid".into());
        }
        if self.dns_servers.as_ref().is_some_and(|value| {
            value.trim().is_empty() || value.split(',').count() > 4
        }) {
            return Err("dns_servers должен содержать от 1 до 4 серверов через запятую".into());
        }
        Ok(())
    }

    pub fn resolve(root: &Path, value: &Path) -> PathBuf {
        if value.is_absolute() {
            value.to_path_buf()
        } else {
            root.join(value)
        }
    }

    pub fn sdk(&self, root: &Path) -> PathBuf {
        Self::resolve(root, &self.sdk_dir)
    }

    pub fn avd(&self, root: &Path) -> PathBuf {
        Self::resolve(root, &self.avd_home)
    }

    pub fn userhome(&self, root: &Path) -> PathBuf {
        Self::resolve(root, &self.user_home)
    }

    pub fn scrcpy(&self, root: &Path) -> PathBuf {
        Self::resolve(root, &self.scrcpy_dir)
    }

    pub fn scrcpy_exe(&self, root: &Path) -> PathBuf {
        self.scrcpy(root).join("scrcpy.exe")
    }

    pub fn logs(&self, root: &Path) -> PathBuf {
        Self::resolve(root, &self.logs_dir)
    }

    pub fn adb(&self, root: &Path) -> PathBuf {
        self.sdk(root).join("platform-tools").join("adb.exe")
    }

    pub fn emulator(&self, root: &Path) -> PathBuf {
        self.sdk(root).join("emulator").join("emulator.exe")
    }

    pub fn serial(&self) -> String {
        format!("emulator-{}", self.console_port)
    }

    pub fn scrcpy_server(&self, root: &Path) -> PathBuf {
        self.scrcpy(root).join("scrcpy-server")
    }
}

pub fn load_or_create(root: &Path) -> Result<Config, String> {
    let path = root.join("config.toml");
    if !path.exists() {
        let config = Config::default();
        let text = toml::to_string_pretty(&config)
            .map_err(|e| format!("Не удалось сериализовать config.toml: {e}"))?;
        fs::write(&path, text).map_err(|e| format!("Не удалось создать {}: {e}", path.display()))?;
        return Ok(config);
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", path.display()))?;
    let config: Config = toml::from_str(&text)
        .map_err(|e| format!("Ошибка в {}: {e}", path.display()))?;
    config.validate()?;
    Ok(config)
}

pub fn save(root: &Path, config: &Config) -> Result<(), String> {
    config.validate()?;
    let path = root.join("config.toml");
    let text = toml::to_string_pretty(config)
        .map_err(|e| format!("Не удалось сериализовать config.toml: {e}"))?;
    fs::write(&path, text).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_portable_and_isolated() {
        let config = Config::default();
        assert_eq!(config.adb_server_port, 5038);
        assert_eq!(config.avd_name, "droid");
        assert_eq!(config.ram_mb, 4096);
        assert!(config.quick_boot);
        assert_eq!(config.exit_timeout_secs, 60);
        assert_eq!(config.gpu_mode, "host");
        assert_eq!(config.animation_scale, 1.0);
        assert!(config.validate().is_ok());
        assert_eq!(config.sdk(Path::new("C:\\portable")), PathBuf::from("C:\\portable\\sdk"));
        assert_eq!(config.avd(Path::new("C:\\portable")), PathBuf::from("C:\\portable\\avd"));
    }

    #[test]
    fn invalid_paths_and_ports_are_rejected() {
        let mut config = Config::default();
        config.avd_home = PathBuf::new();
        assert!(config.validate().is_err());
        let mut config = Config::default();
        config.adb_server_port = 5037;
        assert!(config.validate().is_err());
        let mut config = Config::default();
        config.cpu_cores = 17;
        assert!(config.validate().is_err());
    }
}

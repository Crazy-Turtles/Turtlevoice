use std::fs;
use std::path::PathBuf;

use crate::config::AppConfig;

pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new() -> Self {
        let dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("turtlevoice");
        let _ = fs::create_dir_all(&dir);
        Self {
            path: dir.join("config.json"),
        }
    }

    pub fn load(&self) -> AppConfig {
        if let Ok(data) = fs::read_to_string(&self.path) {
            match serde_json::from_str(&data) {
                Ok(cfg) => cfg,
                Err(e) => {
                    log::warn!("Failed to parse config, using defaults: {}", e);
                    AppConfig::default()
                }
            }
        } else {
            AppConfig::default()
        }
    }

    pub fn save(&self, config: &AppConfig) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(config)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        tmp.write_all(json.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}

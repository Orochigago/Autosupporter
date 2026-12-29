use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::models::{PrinterSpec, ResinSpec, ValidationError};
use crate::core::validators::{validate_printer, validate_resin};

pub const SUPPORTED_SCHEMA_VERSION: &str = "1.0.0";
pub const USER_PRESETS_FILENAME: &str = "user_presets.json";

#[derive(Debug, Deserialize)]
struct PrintersFile {
    schema_version: String,
    printers: Vec<PrinterSpec>,
}

#[derive(Debug, Deserialize)]
struct ResinsFile {
    schema_version: String,
    resins: Vec<ResinSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserPresetsFile {
    #[serde(default)]
    pub printers: Vec<PrinterSpec>,
    #[serde(default)]
    pub resins: Vec<ResinSpec>,
}

#[derive(Debug, Error)]
pub enum DbError {
    #[error("I/O error reading {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("JSON parse error in {path}: {source}")]
    Parse {
        path: String,
        source: serde_json::Error,
    },
    #[error("unsupported schema_version '{found}' in {path} (expected '{SUPPORTED_SCHEMA_VERSION}')")]
    SchemaVersion { path: String, found: String },
    #[error("validation error in {path}: {source}")]
    Validation {
        path: String,
        source: ValidationError,
    },
}

#[derive(Debug, Clone)]
pub struct DatabaseRegistry {
    pub printers: Vec<PrinterSpec>,
    pub resins: Vec<ResinSpec>,
}

impl DatabaseRegistry {
    pub fn load_from_dir(data_dir: impl AsRef<Path>) -> Result<Self, DbError> {
        let dir = data_dir.as_ref();
        let mut printers = load_printers(dir.join("printers_db.json"))?;
        let mut resins = load_resins(dir.join("resins_db.json"))?;

        let user_path = dir.join(USER_PRESETS_FILENAME);
        if user_path.exists() {
            let user = load_user_presets(&user_path)?;
            for mut p in user.printers {
                if !printers.iter().any(|existing| existing.id == p.id) {
                    p.is_user_preset = true;
                    printers.push(p);
                }
            }
            for mut r in user.resins {
                if !resins.iter().any(|existing| existing.id == r.id) {
                    r.is_user_preset = true;
                    resins.push(r);
                }
            }
        }
        Ok(Self { printers, resins })
    }

    pub fn find_printer(&self, id: &str) -> Option<&PrinterSpec> {
        self.printers.iter().find(|p| p.id == id)
    }

    pub fn find_resin(&self, id: &str) -> Option<&ResinSpec> {
        self.resins.iter().find(|r| r.id == id)
    }

    pub fn save_user_resin_preset(
        &mut self,
        data_dir: impl AsRef<Path>,
        mut resin: ResinSpec,
    ) -> Result<ResinSpec, DbError> {
        resin.is_user_preset = true;
        if resin.color_hex.trim().is_empty() {
            resin.color_hex = resin.color.optical_profile().hex.to_string();
        }
        let user_path = data_dir.as_ref().join(USER_PRESETS_FILENAME);
        let path_str = user_path.display().to_string();
        validate_resin(&resin).map_err(|source| DbError::Validation {
            path: path_str.clone(),
            source,
        })?;
        let mut user = if user_path.exists() {
            load_user_presets(&user_path)?
        } else {
            UserPresetsFile::default()
        };
        if let Some(slot) = user.resins.iter_mut().find(|r| r.id == resin.id) {
            *slot = resin.clone();
        } else {
            user.resins.push(resin.clone());
        }
        save_user_presets(&user_path, &user)?;

        if let Some(slot) = self.resins.iter_mut().find(|r| r.id == resin.id && r.is_user_preset) {
            *slot = resin.clone();
        } else if !self.resins.iter().any(|r| r.id == resin.id) {
            self.resins.push(resin.clone());
        }
        Ok(resin)
    }

    pub fn save_user_printer_preset(
        &mut self,
        data_dir: impl AsRef<Path>,
        mut printer: PrinterSpec,
    ) -> Result<PrinterSpec, DbError> {
        printer.is_user_preset = true;
        let user_path = data_dir.as_ref().join(USER_PRESETS_FILENAME);
        let path_str = user_path.display().to_string();
        validate_printer(&printer).map_err(|source| DbError::Validation {
            path: path_str.clone(),
            source,
        })?;
        let mut user = if user_path.exists() {
            load_user_presets(&user_path)?
        } else {
            UserPresetsFile::default()
        };
        if let Some(slot) = user.printers.iter_mut().find(|p| p.id == printer.id) {
            *slot = printer.clone();
        } else {
            user.printers.push(printer.clone());
        }
        save_user_presets(&user_path, &user)?;

        if let Some(slot) = self
            .printers
            .iter_mut()
            .find(|p| p.id == printer.id && p.is_user_preset)
        {
            *slot = printer.clone();
        } else if !self.printers.iter().any(|p| p.id == printer.id) {
            self.printers.push(printer.clone());
        }
        Ok(printer)
    }
}

fn load_user_presets(path: &Path) -> Result<UserPresetsFile, DbError> {
    let path_str = path.display().to_string();
    let raw = fs::read_to_string(path).map_err(|source| DbError::Io {
        path: path_str.clone(),
        source,
    })?;
    let parsed: UserPresetsFile = serde_json::from_str(&raw).map_err(|source| DbError::Parse {
        path: path_str.clone(),
        source,
    })?;
    for p in &parsed.printers {
        validate_printer(p).map_err(|source| DbError::Validation {
            path: path_str.clone(),
            source,
        })?;
    }
    for r in &parsed.resins {
        validate_resin(r).map_err(|source| DbError::Validation {
            path: path_str.clone(),
            source,
        })?;
    }
    Ok(parsed)
}

fn save_user_presets(path: &Path, user: &UserPresetsFile) -> Result<(), DbError> {
    let path_str = path.display().to_string();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let raw = serde_json::to_string_pretty(user).map_err(|source| DbError::Parse {
        path: path_str.clone(),
        source,
    })?;
    fs::write(path, raw).map_err(|source| DbError::Io {
        path: path_str,
        source,
    })
}

pub fn load_printers(path: impl AsRef<Path>) -> Result<Vec<PrinterSpec>, DbError> {
    let path_str = path.as_ref().display().to_string();
    let raw = fs::read_to_string(path.as_ref()).map_err(|source| DbError::Io {
        path: path_str.clone(),
        source,
    })?;
    let parsed: PrintersFile = serde_json::from_str(&raw).map_err(|source| DbError::Parse {
        path: path_str.clone(),
        source,
    })?;
    if parsed.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(DbError::SchemaVersion {
            path: path_str,
            found: parsed.schema_version,
        });
    }
    for p in &parsed.printers {
        validate_printer(p).map_err(|source| DbError::Validation {
            path: path_str.clone(),
            source,
        })?;
    }
    Ok(parsed.printers)
}

pub fn load_resins(path: impl AsRef<Path>) -> Result<Vec<ResinSpec>, DbError> {
    let path_str = path.as_ref().display().to_string();
    let raw = fs::read_to_string(path.as_ref()).map_err(|source| DbError::Io {
        path: path_str.clone(),
        source,
    })?;
    let parsed: ResinsFile = serde_json::from_str(&raw).map_err(|source| DbError::Parse {
        path: path_str.clone(),
        source,
    })?;
    if parsed.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(DbError::SchemaVersion {
            path: path_str,
            found: parsed.schema_version,
        });
    }
    for r in &parsed.resins {
        validate_resin(r).map_err(|source| DbError::Validation {
            path: path_str.clone(),
            source,
        })?;
    }
    Ok(parsed.resins)
}

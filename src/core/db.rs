use std::fs;
use std::path::Path;

use serde::Deserialize;
use thiserror::Error;

use crate::core::models::{PrinterSpec, ResinSpec, ValidationError};
use crate::core::validators::{validate_printer, validate_resin};

pub const SUPPORTED_SCHEMA_VERSION: &str = "1.0.0";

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
        let printers = load_printers(dir.join("printers_db.json"))?;
        let resins = load_resins(dir.join("resins_db.json"))?;
        Ok(Self { printers, resins })
    }

    pub fn find_printer(&self, id: &str) -> Option<&PrinterSpec> {
        self.printers.iter().find(|p| p.id == id)
    }

    pub fn find_resin(&self, id: &str) -> Option<&ResinSpec> {
        self.resins.iter().find(|r| r.id == id)
    }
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

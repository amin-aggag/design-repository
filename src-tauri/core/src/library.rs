use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::id;
use crate::metadata::DesignMetadata;

pub const DESIGNS_DIR: &str = "designs";
pub const SNAPSHOTS_DIR: &str = "snapshots";
pub const LIBRARY_FILE: &str = "library.json";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryMarker {
    schema_version: u32,
    created_at: DateTime<Utc>,
}

/// What to do with the existing library when the user picks a new location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RelocateMode {
    /// Move the current library to the new location.
    Move,
    /// Copy the current library to the new location and leave the old one in place.
    Copy,
    /// Use a library that already exists at the new location.
    UseExisting,
}

#[derive(Debug)]
pub struct ScannedDesign {
    pub folder: PathBuf,
    pub metadata: DesignMetadata,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub designs: Vec<ScannedDesign>,
    /// Folders inside `designs/` that could not be read as a design.
    pub unreadable: Vec<(PathBuf, String)>,
}

/// The user-chosen folder that holds the design folders and DB snapshots.
/// This folder may live inside Dropbox, iCloud or similar, so it never holds the live database.
#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn is_library(path: &Path) -> bool {
        path.join(LIBRARY_FILE).is_file()
    }

    /// Opens an existing library.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if !Self::is_library(&root) {
            return Err(Error::InvalidLibrary {
                path: root,
                reason: format!("it has no {LIBRARY_FILE}"),
            });
        }
        let library = Self { root };
        library.ensure_dirs()?;
        Ok(library)
    }

    /// Creates a library at `root`, which must not exist or be an empty folder.
    /// Opens it instead if it is already a library.
    pub fn init(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if Self::is_library(&root) {
            return Self::open(root);
        }
        ensure_empty_or_missing(&root)?;
        fs::create_dir_all(&root)?;
        let marker = LibraryMarker {
            schema_version: 1,
            created_at: Utc::now(),
        };
        fs::write(root.join(LIBRARY_FILE), serde_json::to_vec_pretty(&marker)?)?;
        let library = Self { root };
        library.ensure_dirs()?;
        Ok(library)
    }

    fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(self.designs_dir())?;
        fs::create_dir_all(self.snapshots_dir())?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn designs_dir(&self) -> PathBuf {
        self.root.join(DESIGNS_DIR)
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        self.root.join(SNAPSHOTS_DIR)
    }

    pub fn design_folder(&self, folder_name: &str) -> PathBuf {
        self.designs_dir().join(folder_name)
    }

    pub fn scan(&self) -> Result<Scan> {
        let mut scan = Scan::default();
        for entry in fs::read_dir(self.designs_dir())? {
            let folder = entry?.path();
            if !folder.is_dir() || is_hidden(&folder) {
                continue;
            }
            match DesignMetadata::read(&folder) {
                Ok(metadata) => scan.designs.push(ScannedDesign { folder, metadata }),
                Err(error) => scan.unreadable.push((folder, error.to_string())),
            }
        }
        Ok(scan)
    }

    /// Finds a design's folder. Checks folders whose name ends in the design's short ID first,
    /// then falls back to reading every folder in case the user renamed one by hand.
    pub fn find_folder(&self, id: &Uuid) -> Result<PathBuf> {
        let short = id::short_id(id);
        let mut others = Vec::new();
        for entry in fs::read_dir(self.designs_dir())? {
            let folder = entry?.path();
            if !folder.is_dir() || is_hidden(&folder) {
                continue;
            }
            let name = folder.file_name().and_then(|name| name.to_str()).unwrap_or_default();
            if id::short_id_from_folder_name(name) == Some(short.as_str()) {
                if DesignMetadata::read(&folder).is_ok_and(|metadata| metadata.id == *id) {
                    return Ok(folder);
                }
            } else {
                others.push(folder);
            }
        }
        others
            .into_iter()
            .find(|folder| DesignMetadata::read(folder).is_ok_and(|metadata| metadata.id == *id))
            .ok_or(Error::DesignNotFound(*id))
    }

    pub fn create_design(&self, metadata: &DesignMetadata) -> Result<PathBuf> {
        let folder = self.design_folder(&id::folder_name(&metadata.title, &metadata.id));
        fs::create_dir(&folder)?;
        metadata.write(&folder)?;
        Ok(folder)
    }

    /// Writes the metadata and renames the folder if the title changed. Returns the folder's path.
    pub fn save_design(&self, folder: &Path, metadata: &DesignMetadata) -> Result<PathBuf> {
        metadata.write(folder)?;
        let expected = self.design_folder(&id::folder_name(&metadata.title, &metadata.id));
        if folder == expected {
            return Ok(expected);
        }
        if expected.exists() {
            return Err(Error::InvalidInput(format!(
                "cannot rename design folder, {} already exists",
                expected.display()
            )));
        }
        fs::rename(folder, &expected)?;
        Ok(expected)
    }

    pub fn delete_design(&self, folder: &Path) -> Result<()> {
        if !folder.starts_with(self.designs_dir()) {
            return Err(Error::InvalidInput(format!(
                "{} is not inside the library",
                folder.display()
            )));
        }
        fs::remove_dir_all(folder)?;
        Ok(())
    }

    /// Copies a file into a design folder and returns its file name inside the folder.
    pub fn import_file(&self, folder: &Path, source: &Path) -> Result<String> {
        if !source.is_file() {
            return Err(Error::InvalidInput(format!("{} is not a file", source.display())));
        }
        let stem = source
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(id::slugify)
            .unwrap_or_else(|| "file".to_string());
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| format!(".{}", extension.to_lowercase()))
            .unwrap_or_default();

        let mut name = format!("{stem}{extension}");
        let mut counter = 2;
        while folder.join(&name).exists() {
            name = format!("{stem}-{counter}{extension}");
            counter += 1;
        }
        fs::copy(source, folder.join(&name))?;
        Ok(name)
    }

    /// Moves or copies this library to `target`, or opens the library already at `target`.
    pub fn relocate(current: Option<&Library>, target: &Path, mode: RelocateMode) -> Result<Self> {
        if mode == RelocateMode::UseExisting {
            return Self::open(target);
        }
        let Some(current) = current else {
            return Self::init(target);
        };
        if target.starts_with(&current.root) || current.root.starts_with(target) {
            return Err(Error::InvalidLibrary {
                path: target.to_path_buf(),
                reason: "it overlaps the current library location".to_string(),
            });
        }
        ensure_empty_or_missing(target)?;

        match mode {
            RelocateMode::Copy => copy_dir(&current.root, target)?,
            RelocateMode::Move => {
                if target.exists() {
                    fs::remove_dir(target)?;
                }
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                // Renaming fails across drives, so fall back to copy + delete.
                if fs::rename(&current.root, target).is_err() {
                    copy_dir(&current.root, target)?;
                    fs::remove_dir_all(&current.root)?;
                }
            }
            RelocateMode::UseExisting => unreachable!(),
        }
        Self::open(target)
    }
}

fn ensure_empty_or_missing(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if !path.is_dir() {
        return Err(Error::InvalidLibrary {
            path: path.to_path_buf(),
            reason: "it is not a folder".to_string(),
        });
    }
    if fs::read_dir(path)?.next().is_some() {
        return Err(Error::InvalidLibrary {
            path: path.to_path_buf(),
            reason: "the folder is not empty".to_string(),
        });
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &destination)?;
        } else {
            fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

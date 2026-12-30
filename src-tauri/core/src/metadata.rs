use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{Error, Result};

pub const METADATA_FILE: &str = "metadata.json";
pub const SCHEMA_VERSION: u32 = 1;

/// Fractions of the rendered image: `x` is the horizontal center and `y` is the top.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnnotationPosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: String,
    pub text: String,
    pub position: AnnotationPosition,
}

/// Contents of a design folder's `metadata.json`, the source of truth for that design.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignMetadata {
    pub schema_version: u32,
    pub id: Uuid,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// File name of the design's image, relative to the design folder.
    #[serde(default)]
    pub image: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl DesignMetadata {
    pub fn read(folder: &Path) -> Result<Self> {
        let metadata: Self = serde_json::from_slice(&fs::read(folder.join(METADATA_FILE))?)?;
        if metadata.schema_version > SCHEMA_VERSION {
            return Err(Error::InvalidInput(format!(
                "{} was written by a newer version of Design Repository (schema {})",
                folder.display(),
                metadata.schema_version
            )));
        }
        Ok(metadata)
    }

    /// Writes to a temporary file first so a crash or sync tool never sees a half-written file.
    pub fn write(&self, folder: &Path) -> Result<()> {
        let tmp = folder.join(format!(".{METADATA_FILE}.tmp"));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(&tmp, folder.join(METADATA_FILE))?;
        Ok(())
    }

    /// The text that represents this design for search and embeddings.
    pub fn searchable_text(&self) -> String {
        let mut parts = vec![self.title.clone()];
        if !self.description.is_empty() {
            parts.push(self.description.clone());
        }
        if !self.tags.is_empty() {
            parts.push(format!("Tags: {}", self.tags.join(", ")));
        }
        parts.extend(
            self.annotations
                .iter()
                .filter(|annotation| !annotation.text.is_empty())
                .map(|annotation| annotation.text.clone()),
        );
        parts.join("\n")
    }
}

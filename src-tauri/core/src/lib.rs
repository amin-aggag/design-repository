//! Storage, indexing and search for Design Repository.
//!
//! Kept free of Tauri so it can be built and tested anywhere. See SPEC.md for the storage model:
//! design folders in a user-chosen library are the source of truth, and the local SQLite database
//! (with sqlite-vec for semantic search) is a rebuildable index over them.

pub mod embed;
pub mod error;
pub mod id;
pub mod index;
pub mod library;
pub mod metadata;
pub mod repository;
pub mod settings;

pub use embed::Embedder;
pub use error::{Error, Result};
pub use index::{DesignSort, IndexedDesign};
pub use library::{Library, RelocateMode};
pub use metadata::{Annotation, AnnotationPosition, DesignMetadata};
pub use repository::{
    Design, DesignSummary, DesignUpdate, EmbeddingStatus, LibraryStatus, NewDesign,
    RebuildReport, Repository, RepositoryPaths, SearchMode, SearchOptions, SearchResult,
};
pub use settings::Settings;
pub use uuid::Uuid;

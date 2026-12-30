use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::embed::Embedder;
use crate::error::{Error, Result};
use crate::id;
use crate::index::{DesignSort, Index, IndexedDesign};
use crate::library::{Library, RelocateMode};
use crate::metadata::{Annotation, DesignMetadata, SCHEMA_VERSION};
use crate::settings::Settings;

const EMBEDDING_BATCH_SIZE: usize = 32;
/// Standard constant for reciprocal rank fusion; dampens the advantage of the very top ranks.
const RRF_K: f64 = 60.0;

/// Where the per-device files live. Both belong in the OS app-local data folder, not the library.
#[derive(Debug, Clone)]
pub struct RepositoryPaths {
    pub database: PathBuf,
    pub settings: PathBuf,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDesign {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Image to copy into the design's folder.
    #[serde(default)]
    pub image_path: Option<PathBuf>,
}

/// Fields left as `None` are unchanged.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignUpdate {
    pub title: Option<String>,
    pub description: Option<String>,
    pub tags: Option<Vec<String>>,
    pub annotations: Option<Vec<Annotation>>,
}

/// A design's full data, read from its folder.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Design {
    #[serde(flatten)]
    pub metadata: DesignMetadata,
    pub folder_path: PathBuf,
    pub image_path: Option<PathBuf>,
    pub last_opened_at: Option<DateTime<Utc>>,
}

/// A design as stored in the index, for listings and search results.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignSummary {
    #[serde(flatten)]
    pub design: IndexedDesign,
    pub folder_path: PathBuf,
    pub image_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchMode {
    /// Keyword and semantic results combined. Falls back to keyword-only without an embedder.
    #[default]
    Hybrid,
    Keyword,
    Semantic,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchOptions {
    pub limit: usize,
    pub mode: SearchMode,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            limit: 20,
            mode: SearchMode::Hybrid,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub design: DesignSummary,
    /// Higher is better. Only meaningful for ordering results of the same search.
    pub score: f64,
    pub matched_keywords: bool,
    /// Cosine distance from the query, if the design was found by semantic search.
    pub semantic_distance: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryStatus {
    pub root: Option<PathBuf>,
    /// Set when a library was configured but could not be opened (e.g. an unplugged drive).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingStatus {
    pub model: Option<String>,
    pub pending: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RebuildReport {
    pub indexed: usize,
    pub removed: usize,
    pub embedded: usize,
    pub unreadable: Vec<UnreadableFolder>,
    /// Designs found in more than one folder, e.g. sync conflict copies.
    /// The most recently updated folder is indexed; the others are left on disk untouched.
    pub duplicates: Vec<DuplicateDesign>,
    pub embedding_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableFolder {
    pub folder: PathBuf,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateDesign {
    pub id: Uuid,
    pub indexed_folder: PathBuf,
    pub ignored_folders: Vec<PathBuf>,
}

/// The back end's entry point: keeps the design folders (source of truth), the SQLite index and
/// the vector embeddings in step.
pub struct Repository {
    paths: RepositoryPaths,
    settings: Settings,
    index: Index,
    library: Option<Library>,
    library_error: Option<String>,
    embedder: Option<Arc<dyn Embedder>>,
}

impl Repository {
    pub fn open(paths: RepositoryPaths, embedder: Option<Arc<dyn Embedder>>) -> Result<Self> {
        let settings = Settings::load(&paths.settings)?;
        let mut index = Index::open(&paths.database)?;
        if let Some(embedder) = &embedder {
            index.configure_embeddings(embedder.model_id(), embedder.dimensions())?;
        }

        let (library, library_error) = match &settings.library_root {
            None => (None, None),
            Some(root) => match Library::open(root) {
                Ok(library) => (Some(library), None),
                Err(error) => (None, Some(error.to_string())),
            },
        };

        Ok(Self {
            paths,
            settings,
            index,
            library,
            library_error,
            embedder,
        })
    }

    pub fn library_status(&self) -> LibraryStatus {
        LibraryStatus {
            root: self.settings.library_root.clone(),
            error: self.library_error.clone(),
        }
    }

    fn library(&self) -> Result<&Library> {
        self.library.as_ref().ok_or(Error::NoLibrary)
    }

    /// Points the app at a new library location, moving or copying the current one if asked,
    /// then rebuilds the index from the new location.
    pub fn set_library(&mut self, target: &Path, mode: RelocateMode) -> Result<RebuildReport> {
        let library = Library::relocate(self.library.as_ref(), target, mode)?;
        self.settings.library_root = Some(library.root().to_path_buf());
        self.settings.save(&self.paths.settings)?;
        self.library = Some(library);
        self.library_error = None;
        self.rebuild_index()
    }

    pub fn create_design(&mut self, input: NewDesign) -> Result<Design> {
        let library = self.library()?.clone();
        let now = Utc::now();
        let mut metadata = DesignMetadata {
            schema_version: SCHEMA_VERSION,
            id: id::new_id(),
            title: clean_title(&input.title)?,
            description: input.description,
            tags: clean_tags(input.tags),
            annotations: Vec::new(),
            image: None,
            created_at: now,
            updated_at: now,
        };
        let folder = library.create_design(&metadata)?;
        if let Some(image_path) = &input.image_path {
            match library.import_file(&folder, image_path) {
                Ok(image) => {
                    metadata.image = Some(image);
                    metadata.write(&folder)?;
                }
                Err(error) => {
                    library.delete_design(&folder)?;
                    return Err(error);
                }
            }
        }
        self.index.upsert(&folder_name(&folder), &metadata)?;
        self.embed_pending_quietly();
        self.get_design(&metadata.id)
    }

    pub fn get_design(&self, id: &Uuid) -> Result<Design> {
        let folder = self.folder_of(id)?;
        let metadata = DesignMetadata::read(&folder)?;
        let last_opened_at = self.index.get(id)?.and_then(|design| design.last_opened_at);
        Ok(Design {
            image_path: metadata.image.as_ref().map(|image| folder.join(image)),
            metadata,
            folder_path: folder,
            last_opened_at,
        })
    }

    pub fn list_designs(&self, sort: DesignSort) -> Result<Vec<DesignSummary>> {
        let library = self.library()?;
        Ok(self
            .index
            .list(sort)?
            .into_iter()
            .map(|design| summarize(library, design))
            .collect())
    }

    pub fn update_design(&mut self, id: &Uuid, update: DesignUpdate) -> Result<Design> {
        let library = self.library()?.clone();
        let folder = self.folder_of(id)?;
        let mut metadata = DesignMetadata::read(&folder)?;
        if let Some(title) = update.title {
            metadata.title = clean_title(&title)?;
        }
        if let Some(description) = update.description {
            metadata.description = description;
        }
        if let Some(tags) = update.tags {
            metadata.tags = clean_tags(tags);
        }
        if let Some(annotations) = update.annotations {
            metadata.annotations = annotations;
        }
        metadata.updated_at = Utc::now();

        let folder = library.save_design(&folder, &metadata)?;
        self.index.upsert(&folder_name(&folder), &metadata)?;
        self.embed_pending_quietly();
        self.get_design(id)
    }

    /// Copies an image into the design's folder and replaces the previous image.
    pub fn set_design_image(&mut self, id: &Uuid, source: &Path) -> Result<Design> {
        let library = self.library()?.clone();
        let folder = self.folder_of(id)?;
        let mut metadata = DesignMetadata::read(&folder)?;
        let previous = metadata.image.take();
        metadata.image = Some(library.import_file(&folder, source)?);
        metadata.updated_at = Utc::now();
        metadata.write(&folder)?;
        if let Some(previous) = previous {
            let _ = fs::remove_file(folder.join(previous));
        }
        self.index.upsert(&folder_name(&folder), &metadata)?;
        self.get_design(id)
    }

    pub fn delete_design(&mut self, id: &Uuid) -> Result<()> {
        let library = self.library()?.clone();
        let folder = self.folder_of(id)?;
        library.delete_design(&folder)?;
        self.index.remove(id)
    }

    pub fn mark_opened(&mut self, id: &Uuid) -> Result<()> {
        self.index.mark_opened(id)
    }

    pub fn search(&self, query: &str, options: &SearchOptions) -> Result<Vec<SearchResult>> {
        let library = self.library()?;
        if query.trim().is_empty() || options.limit == 0 {
            return Ok(Vec::new());
        }
        let candidates = options.limit * 2;
        let use_keywords = options.mode != SearchMode::Semantic;
        let use_semantic = match options.mode {
            SearchMode::Keyword => false,
            SearchMode::Semantic => true,
            SearchMode::Hybrid => self.embedder.is_some(),
        };

        let keyword_hits = if use_keywords {
            self.index.keyword_search(query, candidates)?
        } else {
            Vec::new()
        };
        let semantic_hits = if use_semantic {
            let embedder = self.embedder.as_ref().ok_or(Error::NoEmbedder)?;
            let embedding = embedder
                .embed(&[query.to_string()])?
                .into_iter()
                .next()
                .ok_or_else(|| Error::Embedding("the model returned no embedding".into()))?;
            self.index.semantic_search(&embedding, candidates)?
        } else {
            Vec::new()
        };

        let mut merged: HashMap<Uuid, (f64, bool, Option<f64>)> = HashMap::new();
        for (rank, (id, _)) in keyword_hits.iter().enumerate() {
            let entry = merged.entry(*id).or_default();
            entry.0 += 1.0 / (RRF_K + rank as f64 + 1.0);
            entry.1 = true;
        }
        for (rank, (id, distance)) in semantic_hits.iter().enumerate() {
            let entry = merged.entry(*id).or_default();
            entry.0 += 1.0 / (RRF_K + rank as f64 + 1.0);
            entry.2 = Some(*distance);
        }

        let mut results = Vec::new();
        for (id, (score, matched_keywords, semantic_distance)) in merged {
            if let Some(design) = self.index.get(&id)? {
                results.push(SearchResult {
                    design: summarize(library, design),
                    score,
                    matched_keywords,
                    semantic_distance,
                });
            }
        }
        results.sort_by(|a, b| b.score.total_cmp(&a.score));
        results.truncate(options.limit);
        Ok(results)
    }

    pub fn record_search(&mut self, query: &str) -> Result<()> {
        self.index.record_search(query)
    }

    pub fn recent_searches(&self, limit: usize) -> Result<Vec<String>> {
        self.index.recent_searches(limit)
    }

    pub fn clear_search_history(&mut self) -> Result<()> {
        self.index.clear_search_history()
    }

    pub fn embedding_status(&self) -> Result<EmbeddingStatus> {
        Ok(EmbeddingStatus {
            model: self.embedder.as_ref().map(|embedder| embedder.model_id().to_string()),
            pending: if self.embedder.is_some() {
                self.index.pending_embeddings()?.len()
            } else {
                0
            },
        })
    }

    /// Embeds every design whose text changed since it was last embedded. Returns how many.
    pub fn embed_pending(&mut self) -> Result<usize> {
        let Some(embedder) = self.embedder.clone() else {
            return Ok(0);
        };
        let pending = self.index.pending_embeddings()?;
        for batch in pending.chunks(EMBEDDING_BATCH_SIZE) {
            let texts: Vec<String> = batch.iter().map(|item| item.text.clone()).collect();
            let embeddings = embedder.embed(&texts)?;
            if embeddings.len() != batch.len() {
                return Err(Error::Embedding(format!(
                    "expected {} embeddings, got {}",
                    batch.len(),
                    embeddings.len()
                )));
            }
            for (item, embedding) in batch.iter().zip(embeddings) {
                self.index.set_embedding(&item.id, &embedding, &item.content_hash)?;
            }
        }
        Ok(pending.len())
    }

    /// Saving a design must not fail because the model did; failed designs stay pending
    /// and are retried on the next save or rebuild.
    fn embed_pending_quietly(&mut self) {
        let _ = self.embed_pending();
    }

    /// Re-reads every design folder and brings the index in line with it.
    pub fn rebuild_index(&mut self) -> Result<RebuildReport> {
        let library = self.library()?.clone();
        let scan = library.scan()?;
        let mut report = RebuildReport {
            unreadable: scan
                .unreadable
                .into_iter()
                .map(|(folder, error)| UnreadableFolder { folder, error })
                .collect(),
            ..Default::default()
        };

        let mut by_id: HashMap<Uuid, Vec<_>> = HashMap::new();
        for design in scan.designs {
            by_id.entry(design.metadata.id).or_default().push(design);
        }
        for (id, mut copies) in by_id {
            copies.sort_by_key(|copy| std::cmp::Reverse(copy.metadata.updated_at));
            let newest = copies.remove(0);
            if !copies.is_empty() {
                report.duplicates.push(DuplicateDesign {
                    id,
                    indexed_folder: newest.folder.clone(),
                    ignored_folders: copies.into_iter().map(|copy| copy.folder).collect(),
                });
            }
            self.index.upsert(&folder_name(&newest.folder), &newest.metadata)?;
            report.indexed += 1;
        }

        let missing: Vec<Uuid> = self
            .index
            .ids()?
            .into_iter()
            .filter(|id| !self.index_has_folder(&library, id))
            .collect();
        for id in missing {
            self.index.remove(&id)?;
            report.removed += 1;
        }

        match self.embed_pending() {
            Ok(embedded) => report.embedded = embedded,
            Err(error) => report.embedding_error = Some(error.to_string()),
        }
        Ok(report)
    }

    fn index_has_folder(&self, library: &Library, id: &Uuid) -> bool {
        self.index
            .get(id)
            .ok()
            .flatten()
            .is_some_and(|design| {
                DesignMetadata::read(&library.design_folder(&design.folder))
                    .is_ok_and(|metadata| metadata.id == *id)
            })
    }

    /// Saves a copy of the database into the library's `snapshots/` folder.
    pub fn export_snapshot(&self) -> Result<PathBuf> {
        let library = self.library()?;
        let name = format!(
            "design-repository-{}.db",
            Utc::now().format("%Y%m%dT%H%M%S%.3fZ")
        );
        let path = library.snapshots_dir().join(name);
        self.index.export_snapshot(&path)?;
        Ok(path)
    }

    /// Replaces the local database with a snapshot, then reconciles it with the design folders,
    /// which stay the source of truth. Useful to bring over embeddings, recents and search history.
    pub fn import_snapshot(&mut self, snapshot: &Path) -> Result<RebuildReport> {
        self.library()?;
        validate_snapshot(snapshot)?;

        self.index = Index::open_in_memory()?;
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", self.paths.database.display()));
            if sidecar.exists() {
                fs::remove_file(sidecar)?;
            }
        }
        fs::copy(snapshot, &self.paths.database)?;
        self.index = Index::open(&self.paths.database)?;
        if let Some(embedder) = &self.embedder {
            self.index
                .configure_embeddings(embedder.model_id(), embedder.dimensions())?;
        }
        self.rebuild_index()
    }

    /// The design's folder, from the index when possible, otherwise by searching the library.
    fn folder_of(&self, id: &Uuid) -> Result<PathBuf> {
        let library = self.library()?;
        if let Some(design) = self.index.get(id)? {
            let folder = library.design_folder(&design.folder);
            if DesignMetadata::read(&folder).is_ok_and(|metadata| metadata.id == *id) {
                return Ok(folder);
            }
        }
        library.find_folder(id)
    }
}

fn validate_snapshot(path: &Path) -> Result<()> {
    let invalid = |reason: &str| Error::InvalidInput(format!("{} {reason}", path.display()));
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| invalid("is not a SQLite database"))?;
    let has_designs: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'designs')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| invalid("is not a SQLite database"))?;
    if !has_designs {
        return Err(invalid("is not a Design Repository snapshot"));
    }
    Ok(())
}

fn summarize(library: &Library, design: IndexedDesign) -> DesignSummary {
    let folder_path = library.design_folder(&design.folder);
    DesignSummary {
        image_path: design.image.as_ref().map(|image| folder_path.join(image)),
        folder_path,
        design,
    }
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn clean_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Error::InvalidInput("a design needs a title".into()));
    }
    Ok(title.to_string())
}

/// Trims tags and drops empty and duplicate ones (case-insensitively), keeping the first spelling.
fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    tags.into_iter()
        .map(|tag| tag.trim().to_string())
        .filter(|tag| !tag.is_empty() && seen.insert(tag.to_lowercase()))
        .collect()
}

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use design_repository_core::{
    Design, DesignSort, DesignSummary, DesignUpdate, EmbeddingStatus, Error, LibraryStatus,
    NewDesign, RebuildReport, RelocateMode, Repository, SearchOptions, SearchResult, Uuid,
};
use serde::Serialize;
use tauri::State;

pub struct AppState(pub Mutex<Repository>);

impl AppState {
    fn repo(&self) -> MutexGuard<'_, Repository> {
        // A panic mid-operation leaves the folders as the source of truth, so the repository is
        // still usable; recover instead of failing every later command.
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Error sent to the front end. `kind` is stable for branching on, `message` is for display.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    kind: &'static str,
    message: String,
}

impl From<Error> for CommandError {
    fn from(error: Error) -> Self {
        let kind = match &error {
            Error::Io(_) => "io",
            Error::Database(_) => "database",
            Error::Json(_) => "json",
            Error::DesignNotFound(_) => "designNotFound",
            Error::NoLibrary => "noLibrary",
            Error::InvalidLibrary { .. } => "invalidLibrary",
            Error::InvalidInput(_) => "invalidInput",
            Error::NoEmbedder => "noEmbedder",
            Error::Embedding(_) => "embedding",
        };
        Self {
            kind,
            message: error.to_string(),
        }
    }
}

type CommandResult<T> = Result<T, CommandError>;

// `async` runs these on Tauri's thread pool instead of the main thread, so file and
// database work never freezes the window.

#[tauri::command(async)]
pub fn library_status(state: State<AppState>) -> LibraryStatus {
    state.repo().library_status()
}

#[tauri::command(async)]
pub fn set_library(
    state: State<AppState>,
    path: PathBuf,
    mode: RelocateMode,
) -> CommandResult<RebuildReport> {
    Ok(state.repo().set_library(&path, mode)?)
}

#[tauri::command(async)]
pub fn create_design(state: State<AppState>, design: NewDesign) -> CommandResult<Design> {
    Ok(state.repo().create_design(design)?)
}

#[tauri::command(async)]
pub fn get_design(state: State<AppState>, id: Uuid) -> CommandResult<Design> {
    Ok(state.repo().get_design(&id)?)
}

#[tauri::command(async)]
pub fn list_designs(
    state: State<AppState>,
    sort: Option<DesignSort>,
) -> CommandResult<Vec<DesignSummary>> {
    Ok(state.repo().list_designs(sort.unwrap_or_default())?)
}

#[tauri::command(async)]
pub fn update_design(
    state: State<AppState>,
    id: Uuid,
    update: DesignUpdate,
) -> CommandResult<Design> {
    Ok(state.repo().update_design(&id, update)?)
}

#[tauri::command(async)]
pub fn set_design_image(state: State<AppState>, id: Uuid, path: PathBuf) -> CommandResult<Design> {
    Ok(state.repo().set_design_image(&id, &path)?)
}

#[tauri::command(async)]
pub fn delete_design(state: State<AppState>, id: Uuid) -> CommandResult<()> {
    Ok(state.repo().delete_design(&id)?)
}

#[tauri::command(async)]
pub fn mark_design_opened(state: State<AppState>, id: Uuid) -> CommandResult<()> {
    Ok(state.repo().mark_opened(&id)?)
}

#[tauri::command(async)]
pub fn search_designs(
    state: State<AppState>,
    query: String,
    options: Option<SearchOptions>,
) -> CommandResult<Vec<SearchResult>> {
    Ok(state.repo().search(&query, &options.unwrap_or_default())?)
}

#[tauri::command(async)]
pub fn record_search(state: State<AppState>, query: String) -> CommandResult<()> {
    Ok(state.repo().record_search(&query)?)
}

#[tauri::command(async)]
pub fn recent_searches(state: State<AppState>, limit: Option<usize>) -> CommandResult<Vec<String>> {
    Ok(state.repo().recent_searches(limit.unwrap_or(10))?)
}

#[tauri::command(async)]
pub fn clear_search_history(state: State<AppState>) -> CommandResult<()> {
    Ok(state.repo().clear_search_history()?)
}

#[tauri::command(async)]
pub fn rebuild_index(state: State<AppState>) -> CommandResult<RebuildReport> {
    Ok(state.repo().rebuild_index()?)
}

#[tauri::command(async)]
pub fn embedding_status(state: State<AppState>) -> CommandResult<EmbeddingStatus> {
    Ok(state.repo().embedding_status()?)
}

#[tauri::command(async)]
pub fn export_snapshot(state: State<AppState>) -> CommandResult<PathBuf> {
    Ok(state.repo().export_snapshot()?)
}

#[tauri::command(async)]
pub fn import_snapshot(state: State<AppState>, path: PathBuf) -> CommandResult<RebuildReport> {
    Ok(state.repo().import_snapshot(&path)?)
}

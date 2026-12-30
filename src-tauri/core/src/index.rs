use std::path::Path;
use std::sync::Once;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::metadata::DesignMetadata;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS designs (
    id TEXT PRIMARY KEY,
    folder TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    tags TEXT NOT NULL,
    image TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    search_text TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    embedded_hash TEXT,
    last_opened_at TEXT
);

CREATE VIRTUAL TABLE IF NOT EXISTS designs_fts USING fts5(
    id UNINDEXED,
    title,
    body,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE IF NOT EXISTS search_history (
    query TEXT PRIMARY KEY,
    searched_at TEXT NOT NULL
);
";

const EMBEDDING_MODEL_KEY: &str = "embedding_model";
const EMBEDDING_DIMENSIONS_KEY: &str = "embedding_dimensions";

/// Row of the `designs` table, as returned by listing and search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedDesign {
    pub id: Uuid,
    /// Folder name inside the library's `designs/` folder.
    pub folder: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub image: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_opened_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesignSort {
    #[default]
    RecentlyCreated,
    RecentlyUpdated,
    RecentlyOpened,
    Title,
}

pub struct PendingEmbedding {
    pub id: Uuid,
    pub text: String,
    pub content_hash: String,
}

/// The SQLite database. It is an index over the library's design folders (plus per-device data
/// like recents and search history), so it can always be rebuilt from the folders.
pub struct Index {
    conn: Connection,
    embedding_dimensions: Option<usize>,
}

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        register_sqlite_vec();
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        register_sqlite_vec();
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.execute_batch(SCHEMA)?;
        let embedding_dimensions = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [EMBEDDING_DIMENSIONS_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|value| value.parse().ok());
        Ok(Self {
            conn,
            embedding_dimensions,
        })
    }

    pub fn sqlite_vec_version(&self) -> Result<String> {
        Ok(self.conn.query_row("SELECT vec_version()", [], |row| row.get(0))?)
    }

    /// Prepares the vector table for a model. If the model or its dimensions changed, existing
    /// embeddings are dropped and every design is marked for re-embedding. Returns true if so.
    pub fn configure_embeddings(&mut self, model_id: &str, dimensions: usize) -> Result<bool> {
        if dimensions == 0 {
            return Err(Error::InvalidInput("embedding dimensions must be positive".into()));
        }
        let current_model = self.meta(EMBEDDING_MODEL_KEY)?;
        let unchanged = current_model.as_deref() == Some(model_id)
            && self.embedding_dimensions == Some(dimensions);
        if unchanged {
            return Ok(false);
        }

        let tx = self.conn.transaction()?;
        tx.execute_batch("DROP TABLE IF EXISTS design_embeddings")?;
        tx.execute_batch(&format!(
            "CREATE VIRTUAL TABLE design_embeddings USING vec0(
                design_id TEXT PRIMARY KEY,
                embedding float[{dimensions}] distance_metric=cosine
            )"
        ))?;
        tx.execute("UPDATE designs SET embedded_hash = NULL", [])?;
        set_meta(&tx, EMBEDDING_MODEL_KEY, model_id)?;
        set_meta(&tx, EMBEDDING_DIMENSIONS_KEY, &dimensions.to_string())?;
        tx.commit()?;
        self.embedding_dimensions = Some(dimensions);
        Ok(true)
    }

    fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0))
            .optional()?)
    }

    /// Inserts or updates a design. Keeps per-device data like `last_opened_at`, and keeps the
    /// existing embedding if the searchable text didn't change.
    pub fn upsert(&mut self, folder: &str, metadata: &DesignMetadata) -> Result<()> {
        let search_text = metadata.searchable_text();
        let content_hash = hash(&search_text);
        let body = search_text
            .strip_prefix(&metadata.title)
            .unwrap_or(&search_text)
            .trim_start()
            .to_string();
        let id = metadata.id.to_string();

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO designs (
                id, folder, title, description, tags, image, created_at, updated_at,
                search_text, content_hash
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(id) DO UPDATE SET
                folder = excluded.folder,
                title = excluded.title,
                description = excluded.description,
                tags = excluded.tags,
                image = excluded.image,
                created_at = excluded.created_at,
                updated_at = excluded.updated_at,
                search_text = excluded.search_text,
                content_hash = excluded.content_hash",
            params![
                id,
                folder,
                metadata.title,
                metadata.description,
                serde_json::to_string(&metadata.tags)?,
                metadata.image,
                metadata.created_at.to_rfc3339(),
                metadata.updated_at.to_rfc3339(),
                search_text,
                content_hash,
            ],
        )?;
        tx.execute("DELETE FROM designs_fts WHERE id = ?1", [&id])?;
        tx.execute(
            "INSERT INTO designs_fts (id, title, body) VALUES (?1, ?2, ?3)",
            params![id, metadata.title, body],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove(&mut self, id: &Uuid) -> Result<()> {
        let id = id.to_string();
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM designs WHERE id = ?1", [&id])?;
        tx.execute("DELETE FROM designs_fts WHERE id = ?1", [&id])?;
        if self.embedding_dimensions.is_some() {
            tx.execute("DELETE FROM design_embeddings WHERE design_id = ?1", [&id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn ids(&self) -> Result<Vec<Uuid>> {
        let mut statement = self.conn.prepare("SELECT id FROM designs")?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids.iter().filter_map(|id| Uuid::parse_str(id).ok()).collect())
    }

    pub fn get(&self, id: &Uuid) -> Result<Option<IndexedDesign>> {
        Ok(self
            .conn
            .query_row(
                &format!("{SELECT_DESIGN} WHERE id = ?1"),
                [id.to_string()],
                read_design,
            )
            .optional()?)
    }

    pub fn list(&self, sort: DesignSort) -> Result<Vec<IndexedDesign>> {
        let order = match sort {
            DesignSort::RecentlyCreated => "created_at DESC",
            DesignSort::RecentlyUpdated => "updated_at DESC",
            DesignSort::RecentlyOpened => {
                "last_opened_at IS NULL, last_opened_at DESC, created_at DESC"
            }
            DesignSort::Title => "title COLLATE NOCASE ASC",
        };
        let mut statement = self
            .conn
            .prepare(&format!("{SELECT_DESIGN} ORDER BY {order}"))?;
        let designs = statement
            .query_map([], read_design)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(designs)
    }

    pub fn mark_opened(&mut self, id: &Uuid) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE designs SET last_opened_at = ?2 WHERE id = ?1",
            params![id.to_string(), Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(Error::DesignNotFound(*id));
        }
        Ok(())
    }

    /// Designs whose searchable text changed since they were last embedded.
    pub fn pending_embeddings(&self) -> Result<Vec<PendingEmbedding>> {
        let mut statement = self.conn.prepare(
            "SELECT id, search_text, content_hash FROM designs
             WHERE embedded_hash IS NULL OR embedded_hash != content_hash",
        )?;
        let pending = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(pending
            .into_iter()
            .filter_map(|(id, text, content_hash)| {
                Some(PendingEmbedding {
                    id: Uuid::parse_str(&id).ok()?,
                    text,
                    content_hash,
                })
            })
            .collect())
    }

    pub fn set_embedding(&mut self, id: &Uuid, embedding: &[f32], content_hash: &str) -> Result<()> {
        self.check_dimensions(embedding)?;
        let id = id.to_string();
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM design_embeddings WHERE design_id = ?1", [&id])?;
        tx.execute(
            "INSERT INTO design_embeddings (design_id, embedding) VALUES (?1, ?2)",
            params![id, vector_bytes(embedding)],
        )?;
        tx.execute(
            "UPDATE designs SET embedded_hash = ?2 WHERE id = ?1",
            params![id, content_hash],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn check_dimensions(&self, embedding: &[f32]) -> Result<()> {
        match self.embedding_dimensions {
            None => Err(Error::NoEmbedder),
            Some(expected) if expected != embedding.len() => Err(Error::Embedding(format!(
                "expected {expected} dimensions, got {}",
                embedding.len()
            ))),
            Some(_) => Ok(()),
        }
    }

    /// Full-text search over titles, descriptions, tags and annotations.
    /// Returns design IDs with their BM25 score (lower is better), best first.
    pub fn keyword_search(&self, query: &str, limit: usize) -> Result<Vec<(Uuid, f64)>> {
        let Some(fts_query) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut statement = self.conn.prepare(
            "SELECT id, bm25(designs_fts, 0.0, 5.0, 1.0) AS score FROM designs_fts
             WHERE designs_fts MATCH ?1 ORDER BY score LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![fts_query, limit as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(parse_ids(rows))
    }

    /// Nearest neighbours by cosine distance (lower is closer), best first.
    pub fn semantic_search(&self, embedding: &[f32], limit: usize) -> Result<Vec<(Uuid, f64)>> {
        self.check_dimensions(embedding)?;
        let mut statement = self.conn.prepare(
            "SELECT design_id, distance FROM design_embeddings
             WHERE embedding MATCH ?1 AND k = ?2 ORDER BY distance",
        )?;
        let rows = statement
            .query_map(params![vector_bytes(embedding), limit as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(parse_ids(rows))
    }

    pub fn record_search(&mut self, query: &str) -> Result<()> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO search_history (query, searched_at) VALUES (?1, ?2)
             ON CONFLICT(query) DO UPDATE SET searched_at = excluded.searched_at",
            params![query, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn recent_searches(&self, limit: usize) -> Result<Vec<String>> {
        let mut statement = self
            .conn
            .prepare("SELECT query FROM search_history ORDER BY searched_at DESC LIMIT ?1")?;
        let queries = statement
            .query_map([limit as i64], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(queries)
    }

    pub fn clear_search_history(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM search_history", [])?;
        Ok(())
    }

    /// Writes a consistent copy of the database to `path`, which must not exist.
    pub fn export_snapshot(&self, path: &Path) -> Result<()> {
        self.conn
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])?;
        Ok(())
    }
}

const SELECT_DESIGN: &str = "SELECT id, folder, title, description, tags, image, created_at,
    updated_at, last_opened_at FROM designs";

fn read_design(row: &rusqlite::Row) -> rusqlite::Result<IndexedDesign> {
    let id: String = row.get(0)?;
    let tags: String = row.get(4)?;
    Ok(IndexedDesign {
        id: Uuid::parse_str(&id).map_err(|error| conversion_error(0, error))?,
        folder: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        tags: serde_json::from_str(&tags).map_err(|error| conversion_error(4, error))?,
        image: row.get(5)?,
        created_at: parse_time(row, 6)?,
        updated_at: parse_time(row, 7)?,
        last_opened_at: row
            .get::<_, Option<String>>(8)?
            .map(|_| parse_time(row, 8))
            .transpose()?,
    })
}

fn parse_time(row: &rusqlite::Row, index: usize) -> rusqlite::Result<DateTime<Utc>> {
    let value: String = row.get(index)?;
    DateTime::parse_from_rfc3339(&value)
        .map(|time| time.with_timezone(&Utc))
        .map_err(|error| conversion_error(index, error))
}

fn conversion_error(
    index: usize,
    error: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(error))
}

fn parse_ids(rows: Vec<(String, f64)>) -> Vec<(Uuid, f64)> {
    rows.into_iter()
        .filter_map(|(id, score)| Some((Uuid::parse_str(&id).ok()?, score)))
        .collect()
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn vector_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|value| value.to_le_bytes()).collect()
}

/// Turns user input into an FTS5 query that matches every word as a prefix,
/// so "pixel grid" matches "Pixelated grids". Quoting each word keeps FTS5 syntax out of user input.
fn fts_query(query: &str) -> Option<String> {
    let terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| format!("\"{word}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// Must run before a connection is opened: auto extensions only load into new connections.
fn register_sqlite_vec() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        // SAFETY: `sqlite3_vec_init` is the extension entry point with the signature that
        // `sqlite3_auto_extension` expects. Registering it makes every new connection load sqlite-vec.
        unsafe {
            rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                *const (),
                unsafe extern "C" fn(
                    *mut rusqlite::ffi::sqlite3,
                    *mut *mut std::ffi::c_char,
                    *const rusqlite::ffi::sqlite3_api_routines,
                ) -> std::ffi::c_int,
            >(sqlite_vec::sqlite3_vec_init as *const ())));
        }
    });
}

# Design Repository — SPEC

Living document. Decisions and ideas go here, including tangents that aren't part of the current task.

## Goals

- Turn Design Repository into a production desktop app with a real back end, database and semantic search.
- **Local-first.** Single user, single device. No cloud for now; it may be added later.

## Stack

| Layer | Choice | Notes |
| --- | --- | --- |
| Front end | React 19 + TypeScript + Vite | Existing code stays in place. |
| Shell / back end | Tauri 2 (added in place with `tauri init`, no template) | Rust code lives in `src-tauri/`. |
| Database | SQLite via `rusqlite` (bundled) | Owned by Rust. FTS5 for keyword search. |
| Vector search | `sqlite-vec` (`vec0` virtual tables), statically linked via the `sqlite-vec` crate | Pre-v1, so expect breaking changes. `vec1` (sqlite.org) is an alternative. |
| Embeddings | TBD, behind the `Embedder` trait | A local model (e.g. ONNX / `fastembed`). SQLite only stores and searches vectors. |

### Findings behind these choices

- SQLite has no built-in vector search. An extension is required.
- The official `@tauri-apps/plugin-sql` cannot load SQLite extensions (open issues
  [#1705](https://github.com/tauri-apps/plugins-workspace/issues/1705),
  [#2622](https://github.com/tauri-apps/plugins-workspace/issues/2622)).
- So the database lives in Rust, and the React app talks to it through Tauri commands (`invoke()`).
  The SQL plugin may still be used for plain CRUD, but a single Rust-owned connection is preferred.

## Storage model

- **User-chosen data location.** The user picks where the design folders live (e.g. inside a
  Dropbox / iCloud / Syncthing folder). This is the "sync" story without building any cloud: the app never syncs
  anything itself.
- **One folder per design**, named `<slug>-<short-id>`, in the spirit of Notion URLs.
  - Example: "Example Page Title" becomes `Example-Page-Title-<short-id>`.
  - The ID is the identity. The slug is cosmetic and can change when the design is renamed.
  - The folder holds that design's files and assets.
- **Layout:**

```
<data-root>/                      # user-chosen, may be a synced folder
  designs/
    Example-Page-Title-<id>/
      metadata.json               # source of truth for this design
      ...files and assets
  snapshots/
    design-repository-<timestamp>.db   # exported DB snapshots

<app-local-data-dir>/             # NOT synced, OS app data dir
  design-repository.db            # live SQLite DB + vectors (a rebuildable index)
```

## Decisions

- **ID format:** UUIDv7 (time-sortable). The folder name uses a shortened form (first 12 chars of the
  hex, no dashes); the full UUID is stored in `metadata.json` and the DB. Folder name is `<slug>-<short-id>`.
- **Rename:** the folder's slug is renamed to match the new title; the ID suffix never changes.
  The ID, not the path, is the identity, so renames are safe.
- **Sync safety:** the live SQLite DB is kept in app-local storage, never in the synced folder, so file-sync
  tools can't corrupt it. The synced folder holds `designs/` (plain files, safe to sync) and exported
  DB snapshots in `snapshots/` (import/export).
- **Changing the data location:** the app asks every time: move, copy, or point to an existing library.
  The new path is validated (writable, empty or a valid library) before anything happens.
- **Rebuildable DB:** every design folder has a `metadata.json` (id, title, tags, timestamps, etc.). The DB
  is an index that can be rebuilt by scanning `designs/`, which also covers sync conflicts and a lost DB.
  Embeddings can be regenerated from the files, so they are not the source of truth either.

### Still open

- `metadata.json` schema v1 exists (with `schemaVersion`); the migration strategy for future versions is open.
- Embedding model choice. Snapshots currently include embeddings, which are reused if the model and text match.
- Conflict copies are detected during index rebuilds (the newest copy is indexed and the rest are reported).
  How the user resolves them in the UI is open.

## Back end (implemented)

Two Rust crates in a Cargo workspace under `src-tauri/`:

- **`src-tauri/core`** (`design-repository-core`): all storage, indexing and search logic. No Tauri dependency,
  so it builds and tests anywhere (`cargo test -p design-repository-core`).
  - `id`: UUIDv7, 12-char short IDs, slugs, `<slug>-<short-id>` folder names.
  - `metadata`: `metadata.json` (schema version, id, title, description, tags, annotations, image, timestamps).
    Written atomically (temp file + rename).
  - `library`: the user-chosen folder (`library.json` marker, `designs/`, `snapshots/`). Create, find, rename,
    delete design folders, import files, and move / copy / use-existing relocation.
  - `index`: the SQLite database. `designs` table, FTS5 `designs_fts`, `vec0` `design_embeddings`
    (cosine distance), `search_history`, plus per-device `last_opened_at`. Snapshots use `VACUUM INTO`.
  - `embed`: the `Embedder` trait. Changing model or dimensions drops and regenerates all embeddings.
  - `repository`: the facade that keeps folders, index and embeddings in step. Search is hybrid:
    FTS5 keyword results and vector results merged with reciprocal rank fusion. Without an embedder,
    hybrid search falls back to keywords only.
  - `settings`: per-device `settings.json` (library location).
- **`src-tauri`** (the app): opens the `Repository` with the DB and settings in the OS app-local data folder,
  rebuilds the index in the background on startup (to pick up synced changes), and exposes Tauri commands:
  `library_status`, `set_library`, `create_design`, `get_design`, `list_designs`, `update_design`,
  `set_design_image`, `delete_design`, `mark_design_opened`, `search_designs`, `record_search`,
  `recent_searches`, `clear_search_history`, `rebuild_index`, `embedding_status`, `export_snapshot`,
  `import_snapshot`. Errors are `{ kind, message }`.

### Back-end follow-ups

- Pick and plug in an embedding model (currently `None`, so search is keyword-only in the app).
- Consider image embeddings (e.g. CLIP) so designs are searchable by what they look like, not only by text.
- Embedding currently runs synchronously after each save; move it to a background worker once a real model is in.
- Front-end wiring (not started): `@tauri-apps/api` `invoke()`, the dialog plugin for picking the library folder
  and images, and the asset protocol (`convertFileSrc`) to display images from design folders.

## Tangents / ideas parking lot

- Cloud sync/multi-user is a possible future step (e.g. Postgres + `pgvector` behind an API). Not now.

## Dev environment notes

- Running in a WSL2 devcontainer. `tauri dev` needs Rust plus the Linux WebKitGTK libraries and WSLg to show a window.
  WebKitGTK is not installed in the container, so the app crate can be type-checked but not built or run there.
- `vite.config.ts` already sets `strictPort` and port 5173 for Tauri.

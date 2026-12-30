use std::fs;
use std::path::Path;
use std::sync::Arc;

use design_repository_core::{
    Annotation, AnnotationPosition, DesignSort, DesignUpdate, Embedder, Error, NewDesign,
    RelocateMode, Repository, RepositoryPaths, Result, SearchMode, SearchOptions, id,
};
use tempfile::TempDir;

/// Maps words to concepts so synonyms land on the same dimension, which lets tests tell
/// semantic matches apart from keyword matches.
struct ConceptEmbedder;

const CONCEPTS: &[&[&str]] = &[
    &["green", "emerald", "lime", "olive"],
    &["grid", "grids", "squares", "tiles", "pixelated", "pixel"],
    &["serif", "font", "typography", "lettering"],
    &["dark", "night", "black", "moody"],
];

impl Embedder for ConceptEmbedder {
    fn model_id(&self) -> &str {
        "test-concepts-v1"
    }

    fn dimensions(&self) -> usize {
        CONCEPTS.len() + 1
    }

    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts
            .iter()
            .map(|text| {
                let mut vector = vec![0.0; self.dimensions()];
                vector[CONCEPTS.len()] = 0.01;
                for word in text.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
                    for (dimension, words) in CONCEPTS.iter().enumerate() {
                        if words.contains(&word) {
                            vector[dimension] += 1.0;
                        }
                    }
                }
                vector
            })
            .collect())
    }
}

struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: TempDir::new().unwrap(),
        }
    }

    fn paths(&self) -> RepositoryPaths {
        RepositoryPaths {
            database: self.dir.path().join("app-data/design-repository.db"),
            settings: self.dir.path().join("app-data/settings.json"),
        }
    }

    fn library_path(&self) -> std::path::PathBuf {
        self.dir.path().join("Dropbox/Designs")
    }

    fn open(&self, embedder: bool) -> Repository {
        let embedder: Option<Arc<dyn Embedder>> = embedder.then(|| Arc::new(ConceptEmbedder) as _);
        Repository::open(self.paths(), embedder).unwrap()
    }

    fn open_with_library(&self) -> Repository {
        let mut repo = self.open(true);
        repo.set_library(&self.library_path(), RelocateMode::Move).unwrap();
        repo
    }
}

fn design(title: &str, description: &str, tags: &[&str]) -> NewDesign {
    NewDesign {
        title: title.into(),
        description: description.into(),
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        image_path: None,
    }
}

fn folder_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn needs_a_library_before_storing_designs() {
    let fixture = Fixture::new();
    let mut repo = fixture.open(true);
    assert!(matches!(
        repo.create_design(design("A", "", &[])),
        Err(Error::NoLibrary)
    ));
    assert_eq!(repo.library_status().root, None);
}

#[test]
fn creates_design_folder_with_metadata_and_image() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let image = fixture.dir.path().join("Screen Shot 1.PNG");
    fs::write(&image, b"fake png").unwrap();

    let created = repo
        .create_design(NewDesign {
            image_path: Some(image),
            ..design("Example Page Title", "A description", &["Green", " green ", "Grids", ""])
        })
        .unwrap();

    let expected_folder = format!("Example-Page-Title-{}", id::short_id(&created.metadata.id));
    assert_eq!(
        folder_names(&fixture.library_path().join("designs")),
        vec![expected_folder.clone()]
    );
    assert_eq!(created.metadata.tags, vec!["Green", "Grids"]);
    assert_eq!(created.metadata.image.as_deref(), Some("Screen-Shot-1.png"));
    assert_eq!(fs::read(created.image_path.unwrap()).unwrap(), b"fake png");

    let on_disk: serde_json::Value = serde_json::from_slice(
        &fs::read(created.folder_path.join("metadata.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(on_disk["id"], created.metadata.id.to_string());
    assert_eq!(on_disk["schemaVersion"], 1);
}

#[test]
fn renaming_renames_folder_but_keeps_id() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let created = repo.create_design(design("Old Name", "", &[])).unwrap();
    let id = created.metadata.id;

    let updated = repo
        .update_design(
            &id,
            DesignUpdate {
                title: Some("New Name".into()),
                annotations: Some(vec![Annotation {
                    id: "1".into(),
                    text: "Nice squares".into(),
                    position: AnnotationPosition { x: 0.3, y: 0.25 },
                }]),
                ..Default::default()
            },
        )
        .unwrap();

    assert_eq!(updated.metadata.id, id);
    assert_eq!(
        updated.folder_path.file_name().unwrap().to_string_lossy(),
        format!("New-Name-{}", id::short_id(&id))
    );
    assert!(!created.folder_path.exists());
    assert_eq!(repo.get_design(&id).unwrap().metadata.annotations.len(), 1);
    assert!(matches!(
        repo.update_design(&id, DesignUpdate { title: Some("  ".into()), ..Default::default() }),
        Err(Error::InvalidInput(_))
    ));
}

#[test]
fn keyword_search_matches_prefixes_across_fields() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let grid = repo
        .create_design(design("Terminal UI", "Monospace layout", &["Pixelated"]))
        .unwrap();
    repo.create_design(design("Wedding invite", "Elegant serif", &[]))
        .unwrap();

    let options = SearchOptions { mode: SearchMode::Keyword, ..Default::default() };
    let results = repo.search("pixel mono", &options).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].design.design.id, grid.metadata.id);
    assert!(results[0].matched_keywords);

    // FTS5 syntax in user input must not break the query.
    assert!(repo.search("\"unbalanced AND (", &options).is_ok());
}

#[test]
fn semantic_search_finds_designs_without_shared_words() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let green = repo
        .create_design(design("Forest poster", "", &["Green", "Squares"]))
        .unwrap();
    repo.create_design(design("Wedding invite", "Elegant serif lettering", &[]))
        .unwrap();
    assert_eq!(repo.embedding_status().unwrap().pending, 0);

    let semantic = SearchOptions { mode: SearchMode::Semantic, ..Default::default() };
    let results = repo.search("emerald tiles", &semantic).unwrap();
    assert_eq!(results[0].design.design.id, green.metadata.id);
    assert!(!results[0].matched_keywords);
    assert!(results[0].semantic_distance.unwrap() < 0.01);

    let hybrid = repo.search("emerald tiles", &SearchOptions::default()).unwrap();
    assert_eq!(hybrid[0].design.design.id, green.metadata.id);
}

#[test]
fn hybrid_search_without_embedder_falls_back_to_keywords() {
    let fixture = Fixture::new();
    let mut repo = fixture.open(false);
    repo.set_library(&fixture.library_path(), RelocateMode::Move).unwrap();
    repo.create_design(design("Green grid", "", &[])).unwrap();

    assert_eq!(repo.search("green", &SearchOptions::default()).unwrap().len(), 1);
    assert!(matches!(
        repo.search(
            "green",
            &SearchOptions { mode: SearchMode::Semantic, ..Default::default() }
        ),
        Err(Error::NoEmbedder)
    ));
}

#[test]
fn rebuilds_lost_database_from_folders() {
    let fixture = Fixture::new();
    let id = {
        let mut repo = fixture.open_with_library();
        repo.create_design(design("Kept design", "", &["Green"])).unwrap().metadata.id
    };
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", fixture.paths().database.display()));
    }

    let mut repo = fixture.open(true);
    assert_eq!(repo.library_status().root, Some(fixture.library_path()));
    assert!(repo.list_designs(DesignSort::Title).unwrap().is_empty());

    let report = repo.rebuild_index().unwrap();
    assert_eq!((report.indexed, report.embedded), (1, 1));
    assert_eq!(repo.list_designs(DesignSort::Title).unwrap()[0].design.id, id);
    let semantic = SearchOptions { mode: SearchMode::Semantic, ..Default::default() };
    assert_eq!(repo.search("lime", &semantic).unwrap()[0].design.design.id, id);
}

#[test]
fn rebuild_reports_sync_conflict_copies_and_removes_deleted_folders() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let kept = repo.create_design(design("Kept", "", &[])).unwrap();
    let deleted = repo.create_design(design("Deleted outside app", "", &[])).unwrap();

    let conflict = kept
        .folder_path
        .with_file_name(format!("{} (conflicted copy)", kept.folder_path.file_name().unwrap().to_string_lossy()));
    fs::create_dir(&conflict).unwrap();
    let mut older = kept.metadata.clone();
    older.updated_at -= chrono::Duration::days(1);
    older.write(&conflict).unwrap();
    fs::remove_dir_all(&deleted.folder_path).unwrap();
    fs::create_dir(fixture.library_path().join("designs/not a design")).unwrap();

    let report = repo.rebuild_index().unwrap();
    assert_eq!(report.removed, 1);
    assert_eq!(report.unreadable.len(), 1);
    assert_eq!(report.duplicates.len(), 1);
    assert_eq!(report.duplicates[0].indexed_folder, kept.folder_path);
    assert_eq!(report.duplicates[0].ignored_folders, vec![conflict]);
    assert_eq!(repo.list_designs(DesignSort::Title).unwrap().len(), 1);
}

#[test]
fn relocating_moves_copies_or_adopts_libraries() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let id = repo.create_design(design("Portable", "", &[])).unwrap().metadata.id;

    let copied_to = fixture.dir.path().join("Copy");
    repo.set_library(&copied_to, RelocateMode::Copy).unwrap();
    assert!(fixture.library_path().exists());
    assert_eq!(repo.get_design(&id).unwrap().folder_path.parent().unwrap(), copied_to.join("designs"));

    let moved_to = fixture.dir.path().join("Moved");
    repo.set_library(&moved_to, RelocateMode::Move).unwrap();
    assert!(!copied_to.exists());
    assert!(repo.get_design(&id).is_ok());

    repo.set_library(&fixture.library_path(), RelocateMode::UseExisting).unwrap();
    assert!(repo.get_design(&id).unwrap().folder_path.starts_with(fixture.library_path()));

    let not_empty = fixture.dir.path().join("NotEmpty");
    fs::create_dir_all(&not_empty).unwrap();
    fs::write(not_empty.join("file.txt"), "x").unwrap();
    assert!(matches!(
        repo.set_library(&not_empty, RelocateMode::Copy),
        Err(Error::InvalidLibrary { .. })
    ));
    assert!(matches!(
        repo.set_library(&fixture.library_path().join("designs"), RelocateMode::Copy),
        Err(Error::InvalidLibrary { .. })
    ));
}

#[test]
fn snapshots_round_trip() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let id = repo.create_design(design("Snapshot me", "", &[])).unwrap().metadata.id;
    repo.mark_opened(&id).unwrap();
    repo.record_search("snapshot").unwrap();

    let snapshot = repo.export_snapshot().unwrap();
    assert!(snapshot.starts_with(fixture.library_path().join("snapshots")));

    repo.clear_search_history().unwrap();
    let report = repo.import_snapshot(&snapshot).unwrap();
    assert_eq!(report.indexed, 1);
    assert_eq!(repo.recent_searches(10).unwrap(), vec!["snapshot"]);
    assert!(repo.get_design(&id).unwrap().last_opened_at.is_some());

    let not_a_db = fixture.dir.path().join("notes.db");
    fs::write(&not_a_db, "hello").unwrap();
    assert!(matches!(repo.import_snapshot(&not_a_db), Err(Error::InvalidInput(_))));
}

#[test]
fn deleting_removes_folder_and_index_entry() {
    let fixture = Fixture::new();
    let mut repo = fixture.open_with_library();
    let created = repo.create_design(design("Temporary", "", &["Green"])).unwrap();
    repo.delete_design(&created.metadata.id).unwrap();

    assert!(!created.folder_path.exists());
    assert!(repo.list_designs(DesignSort::RecentlyCreated).unwrap().is_empty());
    assert!(repo.search("green", &SearchOptions::default()).unwrap().is_empty());
    assert!(matches!(
        repo.get_design(&created.metadata.id),
        Err(Error::DesignNotFound(_))
    ));
}

#[test]
fn changing_embedding_model_reembeds_everything() {
    struct OtherModel;
    impl Embedder for OtherModel {
        fn model_id(&self) -> &str {
            "other"
        }
        fn dimensions(&self) -> usize {
            3
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            Ok(texts.iter().map(|_| vec![1.0, 0.0, 0.0]).collect())
        }
    }

    let fixture = Fixture::new();
    {
        let mut repo = fixture.open_with_library();
        repo.create_design(design("One", "", &[])).unwrap();
    }
    let mut repo = Repository::open(fixture.paths(), Some(Arc::new(OtherModel))).unwrap();
    assert_eq!(repo.embedding_status().unwrap().pending, 1);
    assert_eq!(repo.embed_pending().unwrap(), 1);
    let semantic = SearchOptions { mode: SearchMode::Semantic, ..Default::default() };
    assert_eq!(repo.search("anything", &semantic).unwrap().len(), 1);
}

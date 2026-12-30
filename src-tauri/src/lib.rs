mod commands;

use std::sync::Mutex;

use design_repository_core::{Repository, RepositoryPaths};
use tauri::Manager;

use commands::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }

      // The live database stays in the OS app-local data folder, never in the user's
      // (possibly synced) library folder. See SPEC.md.
      let data_dir = app.path().app_local_data_dir()?;
      let paths = RepositoryPaths {
        database: data_dir.join("design-repository.db"),
        settings: data_dir.join("settings.json"),
      };
      // No embedding model is chosen yet, so search is keyword-only until one is plugged in.
      let repository = Repository::open(paths, None)?;
      if let Some(error) = &repository.library_status().error {
        log::warn!("library could not be opened: {error}");
      }
      app.manage(AppState(Mutex::new(repository)));

      // Pick up designs that were added, changed or deleted by a sync tool while the app was closed.
      let handle = app.handle().clone();
      std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let mut repository = state.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if repository.library_status().root.is_none() {
          return;
        }
        match repository.rebuild_index() {
          Ok(report) => log::info!("index rebuilt: {report:?}"),
          Err(error) => log::warn!("index rebuild failed: {error}"),
        }
      });
      Ok(())
    })
    .invoke_handler(tauri::generate_handler![
      commands::library_status,
      commands::set_library,
      commands::create_design,
      commands::get_design,
      commands::list_designs,
      commands::update_design,
      commands::set_design_image,
      commands::delete_design,
      commands::mark_design_opened,
      commands::search_designs,
      commands::record_search,
      commands::recent_searches,
      commands::clear_search_history,
      commands::rebuild_index,
      commands::embedding_status,
      commands::export_snapshot,
      commands::import_snapshot,
    ])
    .run(tauri::generate_context!())
    .expect("error while building tauri application");
}

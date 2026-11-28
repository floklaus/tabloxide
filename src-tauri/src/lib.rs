//! Application wiring for Tabloxide. This crate contains no business logic.

mod commands;
mod credentials;
mod error;
mod state;

use commands::{
    ai_connections, app, assistant, connections, console, edits, engines, files, git, images,
    local, plan, queries, schema, sessions, updates, workspace,
};
use tauri::Manager;
use tauri_specta::{Builder, ErrorHandlingMode, collect_commands};

/// Builds the typed command set. The TypeScript bindings come from this builder.
fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .error_handling(ErrorHandlingMode::Result)
        .commands(collect_commands![
            app::app_info,
            updates::update_check,
            updates::update_install,
            plan::plan_check,
            plan::plan_read,
            workspace::workspace_open,
            workspace::workspace_current,
            workspace::workspace_close,
            workspace::workspace_recent,
            workspace::workspace_recent_remove,
            workspace::workspace_watch,
            connections::connection_template,
            connections::connection_save,
            connections::connection_delete,
            connections::connection_duplicate,
            connections::connection_test,
            engines::engine_list,
            engines::connector_download,
            engines::connector_inspect_file,
            engines::connector_install_file,
            engines::connector_remove,
            sessions::session_open,
            sessions::session_close,
            queries::query_preview,
            queries::query_run,
            queries::query_cancel,
            queries::result_fetch,
            queries::result_close,
            queries::result_export_csv,
            edits::result_edit_check,
            edits::result_edit_statements,
            edits::result_edit_apply,
            schema::schema_list,
            schema::schema_relations,
            schema::schema_relation_detail,
            schema::schema_sample,
            files::file_list,
            files::file_read,
            files::file_write,
            files::file_relative_path,
            images::view_image_save,
            git::git_overview,
            git::git_set_enabled,
            git::git_init,
            git::git_clone,
            git::git_stage,
            git::git_unstage,
            git::git_discard,
            git::git_diff,
            git::git_commit,
            git::git_branch_create,
            git::git_branch_switch,
            git::git_branch_rename,
            git::git_branch_delete,
            git::git_log,
            git::git_commit_files,
            git::git_commit_diff,
            git::git_conflict,
            git::git_resolve_text,
            git::git_resolve_delete,
            git::git_merge_abort,
            git::git_fetch,
            git::git_pull,
            git::git_push,
            console::git_console_run,
            console::git_console_cancel,
            console::git_console_history,
            console::git_console_names,
            git::git_credential_answer,
            local::history_search,
            local::history_clear,
            local::preferences_load,
            local::preferences_save,
            local::ui_state_load,
            local::ui_state_save,
            assistant::assistant_status,
            assistant::assistant_key_set,
            assistant::assistant_key_delete,
            assistant::assistant_ask,
            assistant::assistant_cancel,
            assistant::assistant_explain,
            ai_connections::assistant_models,
            ai_connections::ai_connections_load,
            ai_connections::ai_connection_save,
            ai_connections::ai_connection_delete,
            ai_connections::ai_connection_test,
        ])
}

/// Starts the application.
///
/// # Panics
///
/// Panics if the Tauri runtime cannot start.
pub fn run() {
    // Git starts this executable as its helper program when it needs a credential.
    // Then the process sends the prompt to the application that runs, and stops.
    if let Some(exit_code) = tabloxide_git::run_askpass_helper() {
        std::process::exit(exit_code);
    }
    let builder = specta_builder();
    let context = tauri::generate_context!();
    let mut app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_window_state::Builder::default().build());
    // The updater plugin stops the start if its settings are missing. Only a release
    // build with the signing key has them. Refer to `commands::updates`.
    if updates::is_configured(context.config()) {
        app = app.plugin(tauri_plugin_updater::Builder::new().build());
    }

    app.invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            let connectors = app.path().app_data_dir()?.join("connectors");
            app.manage(state::AppState::new(connectors));
            builder.mount_events(app);
            Ok(())
        })
        .run(context)
        .expect("the Tauri runtime must start");
}

#[cfg(test)]
mod tests {
    use super::*;
    use specta_typescript::Typescript;
    use std::path::Path;

    /// Writes `ui/src/bindings.ts`. Run it with `pnpm bindings`.
    /// CI fails if the committed file is different from the generated file.
    #[test]
    fn export_bindings() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/bindings.ts");

        specta_builder()
            .export(Typescript::default(), path)
            .expect("the TypeScript bindings must export");
    }
}

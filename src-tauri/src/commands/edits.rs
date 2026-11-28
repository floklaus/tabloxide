//! The changes of the rows of a result in the grid: the check, the statements, and the commit.

use crate::error::CommandError;
use crate::state::{AppState, SessionEntry, SessionId};
use tabloxide_core::{EditCheck, EditDialect, EditOutcome, EditTarget, RowChange, edit_statements};
use tauri::State;

/// The dialect of the session, or the cause that its rows cannot change.
fn edit_dialect(
    state: &AppState,
    entry: &SessionEntry,
) -> Result<Result<EditDialect, String>, CommandError> {
    let dialect =
        EditDialect::for_engine(&entry.info.engine).filter(|_| entry.info.capabilities.row_edit);
    let Some(dialect) = dialect else {
        return Ok(Err(format!(
            "Changes in the grid are not available for {}.",
            entry.info.display_name
        )));
    };
    let is_read_only = state
        .workspace()?
        .connections()
        .iter()
        .find(|profile| profile.id == entry.connection_id)
        .is_some_and(|profile| profile.read_only);
    if is_read_only {
        return Ok(Err("The connection is read-only.".to_owned()));
    }
    Ok(Ok(dialect))
}

/// Tells if the grid can change the rows of the result of `statement`. `columns`
/// are the names of the result columns. The check can read the catalog, and then
/// it closes the open result of the session.
#[tauri::command]
#[specta::specta]
pub async fn result_edit_check(
    state: State<'_, AppState>,
    session_id: SessionId,
    statement: String,
    columns: Vec<String>,
) -> Result<EditCheck, CommandError> {
    let entry = state.session_entry(session_id)?;
    match edit_dialect(&state, &entry)? {
        Ok(dialect) => Ok(entry
            .session
            .check_edit(dialect, &statement, &columns)
            .await),
        Err(reason) => Ok(EditCheck::ReadOnly { reason }),
    }
}

/// Returns the statements that a commit of `changes` runs. This command does not run them.
#[tauri::command]
#[specta::specta]
pub fn result_edit_statements(
    target: EditTarget,
    changes: Vec<RowChange>,
) -> Result<Vec<String>, CommandError> {
    Ok(edit_statements(&target, &changes)?)
}

/// Commits `changes` in one transaction. Each change must change exactly one row,
/// else no change is committed. The commit closes the open result of the session.
#[tauri::command]
#[specta::specta]
pub async fn result_edit_apply(
    state: State<'_, AppState>,
    session_id: SessionId,
    target: EditTarget,
    changes: Vec<RowChange>,
) -> Result<EditOutcome, CommandError> {
    let entry = state.session_entry(session_id)?;
    match edit_dialect(&state, &entry)? {
        // The target comes from the check of this engine. A different dialect is an error.
        Ok(dialect) if dialect == target.dialect => {
            Ok(entry.session.apply_edits(&target, &changes).await)
        }
        Ok(_) => Err(CommandError::internal(
            "The changes do not fit the engine of the session.",
        )),
        Err(reason) => Err(CommandError::internal(reason)),
    }
}

//! The changes of the rows of a result in the grid: the check, the statements, and the commit.

use crate::error::CommandError;
use crate::state::{AppState, SessionEntry, SessionId};
use tabloxide_core::{EditCheck, EditOutcome, EditTarget, RowChange};
use tauri::State;

/// The cause that the rows of the session cannot change, or `None` if they can.
fn refusal(state: &AppState, entry: &SessionEntry) -> Result<Option<String>, CommandError> {
    if !entry.info.capabilities.row_edit {
        return Ok(Some(format!(
            "Changes in the grid are not available for {}.",
            entry.info.display_name
        )));
    }
    let is_read_only = state
        .workspace()?
        .connections()
        .iter()
        .find(|profile| profile.id == entry.connection_id)
        .is_some_and(|profile| profile.read_only);
    Ok(is_read_only.then(|| "The connection is read-only.".to_owned()))
}

/// Tells if the grid can change the rows of the result of `statement`, and how.
/// `columns` are the names of the result columns. The check can read the catalog,
/// and then it closes the open result of the session.
#[tauri::command]
#[specta::specta]
pub async fn result_edit_check(
    state: State<'_, AppState>,
    session_id: SessionId,
    statement: String,
    columns: Vec<String>,
) -> Result<EditCheck, CommandError> {
    let entry = state.session_entry(session_id)?;
    if let Some(reason) = refusal(&state, &entry)? {
        return Ok(EditCheck::ReadOnly { reason });
    }
    Ok(entry.session.check_edit(&statement, &columns).await)
}

/// Returns the statements that a commit of `changes` runs, in the language of the
/// engine. This command does not run them.
#[tauri::command]
#[specta::specta]
pub async fn result_edit_statements(
    state: State<'_, AppState>,
    session_id: SessionId,
    target: EditTarget,
    changes: Vec<RowChange>,
) -> Result<Vec<String>, CommandError> {
    let session = state.session(session_id)?;
    Ok(session.edit_statements(&target, &changes).await?)
}

/// Commits `changes`. Each change must change exactly one row. The commit closes
/// the open result of the session.
#[tauri::command]
#[specta::specta]
pub async fn result_edit_apply(
    state: State<'_, AppState>,
    session_id: SessionId,
    target: EditTarget,
    changes: Vec<RowChange>,
) -> Result<EditOutcome, CommandError> {
    let entry = state.session_entry(session_id)?;
    if let Some(reason) = refusal(&state, &entry)? {
        return Err(CommandError::internal(reason));
    }
    Ok(entry.session.apply_edits(&target, &changes).await)
}

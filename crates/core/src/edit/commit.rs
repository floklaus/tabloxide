//! The steps that need the database: the check of a result and the commit.

use super::statements::{edit_statements, quote_name, target_for};
use super::{EditCheck, EditDialect, EditOutcome, EditTarget, RowChange};
use crate::sql::{TableSource, table_source};
use crate::{Completion, QueryError, QueryErrorKind, Row, Session};

/// The number of rows of one page while the commit reads the rows of a statement.
const PAGE_ROWS: usize = 100;

/// Runs one statement to its end and returns its rows and its completion.
async fn run_to_end(
    session: &mut dyn Session,
    statement: &str,
) -> Result<(Vec<Row>, Completion), QueryError> {
    let mut stream = session.execute(statement).await?;
    let mut rows: Vec<Row> = Vec::new();
    let result = loop {
        match stream.next_page(PAGE_ROWS).await {
            Ok(page) => {
                rows.extend(page.rows);
                if let Some(end) = page.end {
                    break Ok(end);
                }
            }
            Err(error) => break Err(error),
        }
    };
    stream.close().await;
    result.map(|end| (rows, end))
}

async fn read_rows(session: &mut dyn Session, statement: &str) -> Result<Vec<Row>, QueryError> {
    run_to_end(session, statement).await.map(|(rows, _)| rows)
}

fn cell(row: &Row, index: usize) -> String {
    row.get(index).cloned().flatten().unwrap_or_default()
}

const TEMPORARY: &str =
    "The table is a temporary table. The grid does not change temporary tables.";

/// Finds the table as PostgreSQL finds it: `to_regclass` searches the temporary
/// schema and then the `search_path`, as the statement did.
async fn resolve_postgres(
    session: &mut dyn Session,
    source: &TableSource,
) -> Result<(String, String), String> {
    let table = quote_name(&source.table.folded());
    let name = match &source.schema {
        Some(schema) => format!("{}.{table}", quote_name(&schema.folded())),
        None => table,
    };
    let statement = format!(
        "SELECT n.nspname, c.relname, c.relpersistence = 't' \
         FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         WHERE c.oid = pg_catalog.to_regclass({})",
        EditDialect::Postgres.literal(Some(&name))
    );
    let rows = read_rows(session, &statement)
        .await
        .map_err(|error| error.message)?;
    let Some(row) = rows.first() else {
        return Err(format!("Tabloxide cannot find the table {name}."));
    };
    if cell(row, 2) == "t" {
        return Err(TEMPORARY.to_owned());
    }
    Ok((cell(row, 0), cell(row, 1)))
}

/// Finds the table as DuckDB finds it: names without regard to case, and a
/// temporary table before the tables of the schema.
async fn resolve_duckdb(
    session: &mut dyn Session,
    source: &TableSource,
) -> Result<(String, String), String> {
    let literal = |text: &str| EditDialect::Duckdb.literal(Some(text));
    let table = literal(&source.table.text);
    if source.schema.is_none() {
        let statement = format!(
            "SELECT table_name FROM duckdb_tables() WHERE temporary AND lower(table_name) = lower({table})"
        );
        let temporary = read_rows(session, &statement)
            .await
            .map_err(|error| error.message)?;
        if !temporary.is_empty() {
            return Err(TEMPORARY.to_owned());
        }
    }
    let schema = source.schema.as_ref().map_or_else(
        || "current_schema()".to_owned(),
        |schema| literal(&schema.text),
    );
    let statement = format!(
        "SELECT schema_name, table_name FROM duckdb_tables() \
         WHERE database_name = current_database() AND NOT temporary \
         AND lower(schema_name) = lower({schema}) AND lower(table_name) = lower({table})"
    );
    let rows = read_rows(session, &statement)
        .await
        .map_err(|error| error.message)?;
    match rows.as_slice() {
        [row] => Ok((cell(row, 0), cell(row, 1))),
        [] => Err(format!(
            "Tabloxide cannot find the table {}.",
            source.table.text
        )),
        _ => Err(format!(
            "More than one table has the name {}. Use the exact name with its schema.",
            source.table.text
        )),
    }
}

/// Finds the table and the primary key of the result of `statement`. `result_columns`
/// are the names of the columns of the result.
pub async fn check_edit(
    session: &mut dyn Session,
    dialect: EditDialect,
    statement: &str,
    result_columns: &[String],
) -> EditCheck {
    let source = match table_source(statement) {
        Ok(source) => source,
        Err(issue) => return EditCheck::read_only(issue.message()),
    };
    let resolved = match dialect {
        EditDialect::Postgres => resolve_postgres(session, &source).await,
        EditDialect::Duckdb => resolve_duckdb(session, &source).await,
    };
    let (schema, table) = match resolved {
        Ok(names) => names,
        Err(reason) => return EditCheck::read_only(reason),
    };
    let detail = match session.relation_detail(&schema, &table).await {
        Ok(detail) => detail,
        Err(error) => return EditCheck::read_only(error.message),
    };
    if detail.columns.is_empty() {
        return EditCheck::read_only(format!("Tabloxide cannot find the table {schema}.{table}."));
    }
    target_for(dialect, &schema, &table, &detail, result_columns)
}

/// `true` if the session has an open transaction block. The commit must not end
/// a transaction of the user, and a nested `BEGIN` can abort it.
async fn has_open_transaction(
    session: &mut dyn Session,
    dialect: EditDialect,
) -> Result<bool, QueryError> {
    match dialect {
        // In a transaction block, `now()` is the start of the block and the
        // statement started later. Without a block, the two times are the same.
        EditDialect::Postgres => {
            let rows = read_rows(session, "SELECT 1 WHERE now() <> statement_timestamp()").await?;
            Ok(!rows.is_empty())
        }
        // Without a block, each statement has a transaction of its own.
        EditDialect::Duckdb => {
            let first = read_rows(session, "SELECT txid_current()").await?;
            let second = read_rows(session, "SELECT txid_current()").await?;
            Ok(first == second)
        }
    }
}

/// The cause when a change did not change exactly one row.
fn count_error(count: u64) -> QueryError {
    let message = if count == 0 {
        "The row is not in the table now. A different session can have changed its key or deleted it. No change is committed.".to_owned()
    } else {
        format!("The statement changed {count} rows, not 1. No change is committed.")
    };
    QueryError::new(QueryErrorKind::Other, message)
}

fn open_transaction_error() -> QueryError {
    QueryError::new(
        QueryErrorKind::Other,
        "The tab has an open transaction. Run COMMIT or ROLLBACK, then commit the changes again.",
    )
}

async fn roll_back(session: &mut dyn Session) {
    // The cause of the failure is more important than a failure of the rollback.
    let _ = run_to_end(session, "ROLLBACK").await;
}

fn failed(change: Option<u32>, error: QueryError) -> EditOutcome {
    // A transaction keeps no change of a failed commit.
    EditOutcome::Failed {
        change,
        error,
        committed: Vec::new(),
    }
}

/// Starts the transaction of the commit. It refuses to start in an open transaction.
async fn begin(session: &mut dyn Session, dialect: EditDialect) -> Result<(), QueryError> {
    if has_open_transaction(session, dialect).await? {
        return Err(open_transaction_error());
    }
    let (_, end) = run_to_end(session, "BEGIN").await?;
    // PostgreSQL gives a warning, not an error, for a transaction in a transaction.
    if !end.messages.is_empty() {
        return Err(open_transaction_error());
    }
    Ok(())
}

/// Runs the changes in one transaction. Each change must change exactly one row,
/// else the transaction rolls back and no change is committed.
pub async fn apply_edits(
    session: &mut dyn Session,
    dialect: EditDialect,
    target: &EditTarget,
    changes: &[RowChange],
) -> EditOutcome {
    let statements = match edit_statements(dialect, target, changes) {
        Ok(statements) => statements,
        Err(error) => return failed(None, error),
    };
    if let Err(error) = begin(session, dialect).await {
        return failed(None, error);
    }
    let mut rows: Vec<Option<Row>> = Vec::with_capacity(statements.len());
    for (index, (statement, change)) in statements.iter().zip(changes).enumerate() {
        let result = run_to_end(session, statement).await;
        let checked = result.and_then(|(returned, end)| match change {
            RowChange::Update { .. } if returned.len() == 1 => Ok(returned.into_iter().next()),
            RowChange::Update { .. } => Err(count_error(returned.len() as u64)),
            RowChange::Delete { .. } if end.affected_rows == 1 => Ok(None),
            RowChange::Delete { .. } => Err(count_error(end.affected_rows)),
            RowChange::Insert { .. } if returned.len() == 1 => Ok(returned.into_iter().next()),
            RowChange::Insert { .. } => Err(count_error(returned.len() as u64)),
        });
        match checked {
            Ok(row) => rows.push(row),
            Err(error) => {
                roll_back(session).await;
                return failed(u32::try_from(index).ok(), error);
            }
        }
    }
    if let Err(error) = run_to_end(session, "COMMIT").await {
        roll_back(session).await;
        return failed(None, error);
    }
    EditOutcome::Committed { rows }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::CellChange;
    use crate::testing::{Scripted, ScriptedSession};

    fn target() -> EditTarget {
        EditTarget {
            schema: "public".to_owned(),
            table: "users".to_owned(),
            columns: vec!["id".to_owned(), "name".to_owned()],
            key: vec![0],
            read_only: Vec::new(),
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: true,
            detail: String::new(),
        }
    }

    fn update(id: &str) -> RowChange {
        RowChange::Update {
            key: vec![id.to_owned()],
            cells: vec![CellChange {
                column: 1,
                value: Some("x".to_owned()),
            }],
        }
    }

    /// No open transaction: the check of PostgreSQL returns no row.
    const NO_TRANSACTION: Scripted = Scripted::Rows(0);

    fn executed(probe: &crate::testing::Probe) -> Vec<String> {
        probe.executed.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn the_changes_run_in_one_transaction() {
        let (mut session, probe) = ScriptedSession::new([
            NO_TRANSACTION,
            Scripted::Command(0),
            Scripted::Rows(1),
            Scripted::Command(1),
            Scripted::Command(0),
        ]);
        let changes = [
            update("1"),
            RowChange::Delete {
                key: vec!["2".to_owned()],
            },
        ];

        let outcome = apply_edits(&mut session, EditDialect::Postgres, &target(), &changes).await;

        assert_eq!(
            outcome,
            EditOutcome::Committed {
                rows: vec![Some(vec![Some("1".to_owned())]), None]
            }
        );
        let executed = executed(&probe);
        assert_eq!(executed[1], "BEGIN");
        assert_eq!(executed.last().map(String::as_str), Some("COMMIT"));
        assert_eq!(executed.len(), 5);
    }

    #[tokio::test]
    async fn a_change_without_its_row_rolls_back_the_transaction() {
        let (mut session, probe) = ScriptedSession::new([
            NO_TRANSACTION,
            Scripted::Command(0),
            Scripted::Rows(1),
            Scripted::Rows(0),
            Scripted::Command(0),
        ]);

        let outcome = apply_edits(
            &mut session,
            EditDialect::Postgres,
            &target(),
            &[update("1"), update("2")],
        )
        .await;

        let EditOutcome::Failed { change, error, .. } = outcome else {
            panic!("the commit must fail");
        };
        assert_eq!(change, Some(1));
        assert!(
            error.message.contains("not in the table"),
            "{}",
            error.message
        );
        let executed = executed(&probe);
        assert_eq!(executed.last().map(String::as_str), Some("ROLLBACK"));
        assert!(!executed.iter().any(|statement| statement == "COMMIT"));
    }

    #[tokio::test]
    async fn a_failed_statement_rolls_back_the_transaction() {
        let (mut session, probe) = ScriptedSession::new([
            NO_TRANSACTION,
            Scripted::Command(0),
            Scripted::Error {
                message: "invalid input syntax for type integer".to_owned(),
                position: None,
            },
            Scripted::Command(0),
        ]);

        let outcome = apply_edits(
            &mut session,
            EditDialect::Postgres,
            &target(),
            &[update("1")],
        )
        .await;

        assert!(
            matches!(
                outcome,
                EditOutcome::Failed {
                    change: Some(0),
                    ..
                }
            ),
            "{outcome:?}"
        );
        assert_eq!(
            executed(&probe).last().map(String::as_str),
            Some("ROLLBACK")
        );
    }

    #[tokio::test]
    async fn an_open_transaction_stops_the_commit_before_begin() {
        let (mut session, probe) = ScriptedSession::new([Scripted::Rows(1)]);

        let outcome = apply_edits(
            &mut session,
            EditDialect::Postgres,
            &target(),
            &[update("1")],
        )
        .await;

        let EditOutcome::Failed {
            change: None,
            error,
            ..
        } = outcome
        else {
            panic!("the commit must stop");
        };
        assert!(
            error.message.contains("open transaction"),
            "{}",
            error.message
        );
        // The commit must not end or abort the transaction of the user.
        assert_eq!(executed(&probe).len(), 1);
    }

    #[tokio::test]
    async fn a_warning_of_begin_also_stops_the_commit() {
        let (session, probe) = ScriptedSession::new([NO_TRANSACTION, Scripted::Command(0)]);
        let mut session = session.with_messages(&["there is already a transaction in progress"]);

        let outcome = apply_edits(
            &mut session,
            EditDialect::Postgres,
            &target(),
            &[update("1")],
        )
        .await;

        assert!(
            matches!(outcome, EditOutcome::Failed { change: None, .. }),
            "{outcome:?}"
        );
        assert_eq!(executed(&probe).last().map(String::as_str), Some("BEGIN"));
    }

    #[tokio::test]
    async fn the_check_refuses_a_statement_with_a_join_without_a_database_request() {
        let (mut session, probe) = ScriptedSession::new([]);

        let check = check_edit(
            &mut session,
            EditDialect::Postgres,
            "SELECT * FROM a JOIN b ON true",
            &["id".to_owned()],
        )
        .await;

        assert!(
            matches!(&check, EditCheck::ReadOnly { reason } if reason.contains("one table")),
            "{check:?}"
        );
        assert!(executed(&probe).is_empty());
    }
}

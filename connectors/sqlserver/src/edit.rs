//! Changes of the rows of a SQL Server result in the grid.
//!
//! Each change is one batch with the statement and `SELECT @@ROWCOUNT`. An insert
//! also reads `SCOPE_IDENTITY()`, which works only in the batch of the insert. The
//! commit then reads each changed row back with its key, in the same transaction.

use crate::catalog::{self, quote};
use crate::connect::Conn;
use crate::session::SqlServerSession;
use crate::value;
use crate::worker::{self, Signal, Stopped};
use serde_json::json;
use tabloxide_core::sql::{Dialect, table_source_in};
use tabloxide_core::{
    CellChange, EditCheck, EditOutcome, EditTarget, QueryError, QueryErrorKind, Row, RowChange,
};
use tiberius::ToSql;

const OBJECT_QUERY: &str = "SELECT RTRIM(type) FROM sys.objects WHERE object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2))";

pub fn change_error(message: impl Into<String>) -> QueryError {
    QueryError::new(QueryErrorKind::Database, message)
}

fn invalid(message: &str) -> QueryError {
    QueryError::new(QueryErrorKind::Other, message)
}

/// How the commit writes the value of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    Text,
    /// A binary column: the grid shows `0x...`.
    Hex,
    /// `datetime` and `smalldatetime` read `2024-01-02 03:04:05` with the date format
    /// of the language of the session. With a `T`, the text has one meaning.
    DateTime,
}

impl Write {
    fn code(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Hex => "hex",
            Self::DateTime => "datetime",
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "hex" => Self::Hex,
            "datetime" => Self::DateTime,
            _ => Self::Text,
        }
    }
}

/// The data of the commit in [`EditTarget::detail`].
struct Detail {
    writes: Vec<Write>,
    /// The position of the identity key column, if the key has one.
    identity_key: Option<u32>,
}

impl Detail {
    fn text(&self) -> String {
        json!({
            "writes": self.writes.iter().map(|write| write.code()).collect::<Vec<_>>(),
            "identity_key": self.identity_key,
        })
        .to_string()
    }

    fn read(target: &EditTarget) -> Self {
        let value: serde_json::Value = serde_json::from_str(&target.detail).unwrap_or_default();
        let writes = value["writes"]
            .as_array()
            .map(|codes| {
                codes
                    .iter()
                    .map(|code| Write::from_code(code.as_str().unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default();
        let identity_key = value["identity_key"]
            .as_u64()
            .and_then(|position| u32::try_from(position).ok());
        Self {
            writes,
            identity_key,
        }
    }
}

/// The base type name of a type text such as `nvarchar(20) identity`.
fn base_type(data_type: &str) -> String {
    data_type
        .split(['(', ' '])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// `true` if the text of a value of the type does not give the same value back.
fn is_lossy(base: &str, is_assembly: bool) -> bool {
    is_assembly || matches!(base, "sql_variant" | "timestamp" | "rowversion")
}

/// Makes the target from the rows of the columns query.
fn target(schema: &str, table: &str, result_columns: &[String], column_rows: &[Row]) -> EditCheck {
    let read_only = |reason: String| EditCheck::ReadOnly { reason };
    let cell = |row: &Row, index: usize| row.get(index).cloned().flatten().unwrap_or_default();
    let flag = |row: &Row, index: usize| cell(row, index) == "1";
    let mut columns = Vec::with_capacity(result_columns.len());
    let mut writes = Vec::with_capacity(result_columns.len());
    let mut fixed = Vec::new();
    let mut lossy = Vec::new();
    let mut identity_name = None;
    let mut key_names = Vec::new();
    for row in column_rows {
        if flag(row, 4) {
            key_names.push(cell(row, 0));
        }
        if flag(row, 5) {
            identity_name = Some(cell(row, 0));
        }
    }
    for (index, name) in result_columns.iter().enumerate() {
        // The default collation compares names without case.
        let Some(row) = column_rows
            .iter()
            .find(|row| cell(row, 0) == *name)
            .or_else(|| {
                column_rows
                    .iter()
                    .find(|row| cell(row, 0).eq_ignore_ascii_case(name))
            })
        else {
            return read_only(format!(
                "The column {name} is not a column of the table {table}."
            ));
        };
        let column = cell(row, 0);
        if columns.contains(&column) {
            return read_only(format!("The result has the column {name} two times."));
        }
        let position = u32::try_from(index).unwrap_or(u32::MAX);
        let base = base_type(&cell(row, 1));
        writes.push(match base.as_str() {
            "binary" | "varbinary" | "image" => Write::Hex,
            "datetime" | "smalldatetime" => Write::DateTime,
            _ => Write::Text,
        });
        if is_lossy(&base, flag(row, 7)) {
            lossy.push(position);
        }
        // An identity and a computed column get their values from the server.
        if is_lossy(&base, flag(row, 7)) || flag(row, 5) || flag(row, 6) {
            fixed.push(position);
        }
        columns.push(column);
    }
    if key_names.is_empty() {
        return read_only(format!(
            "The table {table} has no primary key. Tabloxide cannot find the row of a change."
        ));
    }
    let mut key = Vec::with_capacity(key_names.len());
    for name in &key_names {
        let Some(index) = columns.iter().position(|column| column == name) else {
            return read_only(format!(
                "The result does not have the primary key column {name}."
            ));
        };
        let position = u32::try_from(index).unwrap_or(u32::MAX);
        if lossy.contains(&position) {
            return read_only(format!(
                "The grid cannot write the type of the primary key column {name}."
            ));
        }
        key.push(position);
    }
    let identity_key = identity_name.and_then(|name| {
        key.iter()
            .copied()
            .find(|position| columns[*position as usize] == name)
    });
    EditCheck::Editable {
        target: EditTarget {
            schema: schema.to_owned(),
            table: table.to_owned(),
            columns,
            key,
            read_only: fixed,
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: true,
            detail: Detail {
                writes,
                identity_key,
            }
            .text(),
        },
    }
}

/// Tells if the grid can change the rows of the result of `statement`.
pub async fn check(session: &SqlServerSession, statement: &str, columns: &[String]) -> EditCheck {
    let read_only = |reason: String| EditCheck::ReadOnly { reason };
    let source = match table_source_in(statement, Dialect::SqlServer) {
        Ok(source) => source,
        Err(issue) => return read_only(issue.message().to_owned()),
    };
    let schema = match source.schema {
        Some(schema) => schema.text,
        None => match session.rows("SELECT SCHEMA_NAME()", Vec::new()).await {
            Ok(rows) => rows
                .into_iter()
                .next()
                .and_then(|row| row.into_iter().next().flatten())
                .unwrap_or_else(|| "dbo".to_owned()),
            Err(error) => return read_only(format!("The schema is not known: {}", error.message)),
        },
    };
    let names = vec![schema.clone(), source.table.text.clone()];
    match session.rows(OBJECT_QUERY, names.clone()).await {
        Ok(rows) => match rows
            .first()
            .and_then(|row| row.first().cloned().flatten())
            .as_deref()
        {
            Some("U") => {}
            Some("V") => {
                return read_only("The rows of a view cannot change in the grid.".to_owned());
            }
            _ => {
                return read_only(format!(
                    "The table {} is not in the schema {schema}. A temporary table cannot change in the grid.",
                    source.table.text
                ));
            }
        },
        Err(error) => return read_only(format!("The table is not known: {}", error.message)),
    }
    match session.rows(catalog::COLUMNS_QUERY, names).await {
        Ok(rows) => target(&schema, &source.table.text, columns, &rows),
        Err(error) => read_only(format!(
            "The columns of the table are not known: {}",
            error.message
        )),
    }
}

/// One parameter of a statement.
#[derive(Debug, Clone, PartialEq)]
enum Param {
    Text(Option<String>),
    Bytes(Option<Vec<u8>>),
}

impl Param {
    fn to_sql(&self) -> &dyn ToSql {
        match self {
            Self::Text(text) => text,
            Self::Bytes(bytes) => bytes,
        }
    }
}

/// One value of a statement: a parameter and its text for the user.
#[derive(Debug, Clone, PartialEq)]
struct Bound {
    param: Param,
    shown: String,
}

/// A string literal for the user.
fn string_literal(text: &str) -> String {
    format!("N'{}'", text.replace('\'', "''"))
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if digits.len() % 2 != 0 {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok())
        .collect()
}

/// Puts a `T` between the date and the time: `2024-01-02T03:04:05`.
fn iso_date_time(text: &str) -> String {
    let bytes = text.as_bytes();
    let is_date = bytes.len() > 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b' '
        && bytes[..4].iter().all(u8::is_ascii_digit);
    if is_date {
        format!("{}T{}", &text[..10], text[11..].trim_start())
    } else {
        text.to_owned()
    }
}

fn bound(value: Option<&str>, write: Write, column: &str) -> Result<Bound, QueryError> {
    match (value, write) {
        (None, Write::Hex) => Ok(Bound {
            param: Param::Bytes(None),
            shown: "NULL".to_owned(),
        }),
        (None, _) => Ok(Bound {
            param: Param::Text(None),
            shown: "NULL".to_owned(),
        }),
        (Some(text), Write::Hex) => hex_bytes(text)
            .map(|bytes| Bound {
                shown: value::hex(&bytes),
                param: Param::Bytes(Some(bytes)),
            })
            .ok_or_else(|| {
                change_error(format!(
                    "The value of the column {column} must be 0x and hexadecimal digits, for example 0xBEEF."
                ))
            }),
        (Some(text), Write::DateTime) => {
            let written = iso_date_time(text);
            Ok(Bound {
                shown: string_literal(&written),
                param: Param::Text(Some(written)),
            })
        }
        (Some(text), Write::Text) => Ok(Bound {
            param: Param::Text(Some(text.to_owned())),
            shown: string_literal(text),
        }),
    }
}

/// The statement of one change with its parameters `@P1`, `@P2`, ….
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    sql: String,
    values: Vec<Bound>,
}

impl Planned {
    /// The statement with the values in it, for the user.
    #[must_use]
    pub fn display(&self) -> String {
        let mut shown = self.sql.clone();
        // From the last parameter to the first, so that `@P1` does not match `@P10`.
        for (index, value) in self.values.iter().enumerate().rev() {
            shown = shown.replace(&format!("@P{}", index + 1), &value.shown);
        }
        shown
    }
}

fn column_name(target: &EditTarget, position: u32) -> Result<&str, QueryError> {
    target
        .columns
        .get(position as usize)
        .map(String::as_str)
        .ok_or_else(|| invalid("A change names a column that is not in the result."))
}

fn write_at(detail: &Detail, position: u32) -> Write {
    detail
        .writes
        .get(position as usize)
        .copied()
        .unwrap_or(Write::Text)
}

fn table_name(target: &EditTarget) -> String {
    format!("{}.{}", quote(&target.schema), quote(&target.table))
}

/// The condition of the key, with the parameters from `first`.
fn key_condition(
    target: &EditTarget,
    detail: &Detail,
    key: &[String],
    first: usize,
) -> Result<(String, Vec<Bound>), QueryError> {
    if key.len() != target.key.len() {
        return Err(invalid("A change has the wrong number of key values."));
    }
    let mut parts = Vec::new();
    let mut values = Vec::new();
    for (index, (position, value)) in target.key.iter().zip(key).enumerate() {
        let name = column_name(target, *position)?;
        parts.push(format!("{} = @P{}", quote(name), first + index));
        values.push(bound(Some(value), write_at(detail, *position), name)?);
    }
    Ok((parts.join(" AND "), values))
}

fn check_cell(target: &EditTarget, cell: &CellChange) -> Result<(), QueryError> {
    if target.read_only.contains(&cell.column) {
        return Err(change_error(format!(
            "The column {} cannot change in the grid.",
            column_name(target, cell.column)?
        )));
    }
    Ok(())
}

/// The statement of one change.
///
/// # Errors
///
/// Returns an error if the change names a column that is not in the result, or if a
/// value does not fit its column.
pub fn plan(target: &EditTarget, change: &RowChange) -> Result<Planned, QueryError> {
    let detail = Detail::read(target);
    let table = table_name(target);
    match change {
        RowChange::Update { key, cells } => {
            if cells.is_empty() {
                return Err(invalid("An update has no changed cells."));
            }
            let mut sets = Vec::new();
            let mut values = Vec::new();
            for cell in cells {
                check_cell(target, cell)?;
                let name = column_name(target, cell.column)?;
                sets.push(format!("{} = @P{}", quote(name), values.len() + 1));
                values.push(bound(
                    cell.value.as_deref(),
                    write_at(&detail, cell.column),
                    name,
                )?);
            }
            let (condition, key_values) = key_condition(target, &detail, key, values.len() + 1)?;
            values.extend(key_values);
            Ok(Planned {
                sql: format!("UPDATE {table} SET {} WHERE {condition}", sets.join(", ")),
                values,
            })
        }
        RowChange::Delete { key } => {
            let (condition, values) = key_condition(target, &detail, key, 1)?;
            Ok(Planned {
                sql: format!("DELETE FROM {table} WHERE {condition}"),
                values,
            })
        }
        RowChange::Insert { cells } => {
            if cells.is_empty() {
                return Ok(Planned {
                    sql: format!("INSERT INTO {table} DEFAULT VALUES"),
                    values: Vec::new(),
                });
            }
            let mut names = Vec::new();
            let mut values = Vec::new();
            for cell in cells {
                check_cell(target, cell)?;
                let name = column_name(target, cell.column)?;
                names.push(quote(name));
                values.push(bound(
                    cell.value.as_deref(),
                    write_at(&detail, cell.column),
                    name,
                )?);
            }
            let marks: Vec<String> = (1..=values.len())
                .map(|index| format!("@P{index}"))
                .collect();
            Ok(Planned {
                sql: format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    names.join(", "),
                    marks.join(", ")
                ),
                values,
            })
        }
    }
}

/// The key values of the row after a change. `None` in a slot is the identity value
/// of the insert.
fn located(
    target: &EditTarget,
    detail: &Detail,
    change: &RowChange,
) -> Option<Vec<Option<String>>> {
    match change {
        RowChange::Update { key, cells } => {
            let mut values: Vec<Option<String>> = key.iter().cloned().map(Some).collect();
            for (slot, position) in values.iter_mut().zip(&target.key) {
                if let Some(cell) = cells.iter().find(|cell| cell.column == *position) {
                    *slot = Some(cell.value.clone()?);
                }
            }
            Some(values)
        }
        RowChange::Delete { .. } => None,
        RowChange::Insert { cells } => {
            let values: Vec<Option<String>> = target
                .key
                .iter()
                .map(|position| {
                    cells
                        .iter()
                        .find(|cell| cell.column == *position)
                        .and_then(|cell| cell.value.clone())
                })
                .collect();
            let missing_is_identity =
                target.key.iter().zip(&values).all(|(position, value)| {
                    value.is_some() || detail.identity_key == Some(*position)
                });
            missing_is_identity.then_some(values)
        }
    }
}

fn row_of_cells(target: &EditTarget, cells: &[CellChange]) -> Row {
    (0..target.columns.len())
        .map(|index| {
            cells
                .iter()
                .find(|cell| cell.column as usize == index)
                .and_then(|cell| cell.value.clone())
        })
        .collect()
}

/// Why a commit stopped.
struct Failure {
    change: Option<usize>,
    error: Box<QueryError>,
}

/// Runs a batch with parameters and reads all its result sets.
async fn batch(
    conn: &mut Conn,
    signal: &mut Signal,
    sql: &str,
    params: &[Param],
) -> Result<Vec<Vec<tiberius::Row>>, QueryError> {
    let refs: Vec<&dyn ToSql> = params.iter().map(Param::to_sql).collect();
    let answer = signal
        .guard(async { conn.query(sql, &refs).await?.into_results().await })
        .await;
    match answer {
        Ok(Ok(results)) => Ok(results),
        Ok(Err(error)) => Err(worker::query_error(&error, sql)),
        Err(Stopped) => Err(match worker::attention(conn).await {
            Ok(()) => signal.error(),
            Err(error) => error,
        }),
    }
}

/// Runs one change and reads its row back.
async fn apply_one(
    conn: &mut Conn,
    signal: &mut Signal,
    target: &EditTarget,
    detail: &Detail,
    change: &RowChange,
    index: usize,
) -> Result<Option<Row>, Failure> {
    let failed = |error: QueryError| Failure {
        change: Some(index),
        error: Box::new(error),
    };
    let planned = plan(target, change).map_err(failed)?;
    let tail = match change {
        RowChange::Insert { .. } => {
            "SELECT CAST(@@ROWCOUNT AS bigint), CAST(SCOPE_IDENTITY() AS nvarchar(40))"
        }
        _ => "SELECT CAST(@@ROWCOUNT AS bigint), CAST(NULL AS nvarchar(40))",
    };
    let sql = format!("{};\n{tail}", planned.sql);
    let params: Vec<Param> = planned
        .values
        .iter()
        .map(|value| value.param.clone())
        .collect();
    let results = batch(conn, signal, &sql, &params).await.map_err(failed)?;
    let counts = results.last().and_then(|rows| rows.first());
    let count: i64 = counts.and_then(|row| row.get(0)).unwrap_or(0);
    let identity: Option<String> = counts
        .and_then(|row| row.get::<&str, _>(1))
        .map(str::to_owned);
    if count != 1 {
        return Err(failed(change_error(
            "The row is not in the table any more. Another session changed or deleted it. \
             Run the statement again to read the current rows.",
        )));
    }
    if let RowChange::Delete { .. } = change {
        return Ok(None);
    }
    let fallback = || match change {
        RowChange::Insert { cells } => row_of_cells(target, cells),
        _ => Row::new(),
    };
    let Some(mut key) = located(target, detail, change) else {
        return Ok(Some(fallback()));
    };
    for slot in &mut key {
        if slot.is_none() {
            *slot = identity.clone();
        }
    }
    let Some(key) = key.into_iter().collect::<Option<Vec<String>>>() else {
        return Ok(Some(fallback()));
    };
    let (condition, values) = key_condition(target, detail, &key, 1).map_err(failed)?;
    let select = format!(
        "SELECT {} FROM {} WHERE {condition}",
        target
            .columns
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(", "),
        table_name(target)
    );
    let params: Vec<Param> = values.into_iter().map(|value| value.param).collect();
    let results = batch(conn, signal, &select, &params)
        .await
        .map_err(failed)?;
    let rows: Vec<Row> = results
        .into_iter()
        .next()
        .unwrap_or_default()
        .into_iter()
        .map(value::row_text)
        .collect();
    Ok(Some(match <[Row; 1]>::try_from(rows) {
        Ok([row]) => row,
        Err(_) => fallback(),
    }))
}

/// Runs a statement as a plain batch. A transaction statement must not run in
/// `sp_executesql`, which a query with parameters uses: the server refuses a
/// change of the transaction count in it.
async fn simple(conn: &mut Conn, signal: &mut Signal, sql: &str) -> Result<(), QueryError> {
    let answer = signal
        .guard(async { conn.simple_query(sql).await?.into_results().await })
        .await;
    match answer {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) => Err(worker::query_error(&error, sql)),
        Err(Stopped) => Err(match worker::attention(conn).await {
            Ok(()) => signal.error(),
            Err(error) => error,
        }),
    }
}

/// The job of a commit. A failure undoes each change.
async fn commit_job(
    conn: &mut Conn,
    mut signal: Signal,
    target: EditTarget,
    changes: Vec<RowChange>,
) -> EditOutcome {
    let detail = Detail::read(&target);
    let fail = |change: Option<usize>, error: QueryError| EditOutcome::Failed {
        change: change.and_then(|index| u32::try_from(index).ok()),
        error,
        committed: Vec::new(),
    };
    if let Err(error) = simple(conn, &mut signal, "BEGIN TRANSACTION").await {
        return fail(None, error);
    }
    let mut rows = Vec::with_capacity(changes.len());
    for (index, change) in changes.iter().enumerate() {
        match apply_one(conn, &mut signal, &target, &detail, change, index).await {
            Ok(row) => rows.push(row),
            Err(failure) => {
                let _ = simple(conn, &mut signal, "IF @@TRANCOUNT > 0 ROLLBACK").await;
                return fail(failure.change, *failure.error);
            }
        }
    }
    if let Err(error) = simple(conn, &mut signal, "COMMIT").await {
        let _ = simple(conn, &mut signal, "IF @@TRANCOUNT > 0 ROLLBACK").await;
        return fail(None, error);
    }
    EditOutcome::Committed { rows }
}

/// Commits the changes in one transaction.
pub async fn commit(
    session: &SqlServerSession,
    target: &EditTarget,
    changes: &[RowChange],
) -> EditOutcome {
    let (target, changes) = (target.clone(), changes.to_vec());
    let outcome = session
        .with_conn(move |conn, signal| {
            Box::pin(async move { Ok(commit_job(conn, signal, target, changes).await) })
        })
        .await;
    outcome.unwrap_or_else(|error| EditOutcome::Failed {
        change: None,
        error,
        committed: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Row {
        cells.iter().map(|cell| Some((*cell).to_owned())).collect()
    }

    /// name, type, nullable, default, key, identity, computed, assembly type
    fn columns() -> Vec<Row> {
        vec![
            row(&["Id", "int identity", "0", "", "1", "1", "0", "0"]),
            row(&["name", "nvarchar(20)", "1", "", "0", "0", "0", "0"]),
            row(&["data", "varbinary(4)", "1", "", "0", "0", "0", "0"]),
            row(&["seen", "datetime", "1", "", "0", "0", "0", "0"]),
            row(&["place", "geography", "1", "", "0", "0", "0", "1"]),
            row(&["total", "int computed", "1", "", "0", "0", "1", "0"]),
        ]
    }

    fn editable(result: &[&str]) -> EditTarget {
        let names: Vec<String> = result.iter().map(|name| (*name).to_owned()).collect();
        match target("dbo", "item", &names, &columns()) {
            EditCheck::Editable { target } => target,
            EditCheck::ReadOnly { reason } => panic!("{reason}"),
        }
    }

    fn set(column: u32, value: Option<&str>) -> CellChange {
        CellChange {
            column,
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn the_identity_key_is_fixed_but_finds_the_row() {
        let target = editable(&["id", "name", "data", "seen", "place", "total"]);

        assert_eq!(target.columns[0], "Id");
        assert_eq!(target.key, [0]);
        assert_eq!(target.read_only, [0, 4, 5]);
        let detail = Detail::read(&target);
        assert_eq!(detail.identity_key, Some(0));
        assert_eq!(detail.writes[2], Write::Hex);
        assert_eq!(detail.writes[3], Write::DateTime);
    }

    #[test]
    fn statements_have_numbered_parameters() {
        let target = editable(&["id", "name", "data", "seen"]);
        let update = plan(
            &target,
            &RowChange::Update {
                key: vec!["7".to_owned()],
                cells: vec![
                    set(1, Some("it's")),
                    set(2, None),
                    set(3, Some("2024-01-02 03:04:05.123")),
                ],
            },
        )
        .unwrap();
        assert_eq!(
            update.display(),
            "UPDATE [dbo].[item] SET [name] = N'it''s', [data] = NULL, [seen] = N'2024-01-02T03:04:05.123' WHERE [Id] = N'7'"
        );
        assert_eq!(update.values[1].param, Param::Bytes(None));
        let insert = plan(&target, &RowChange::Insert { cells: Vec::new() }).unwrap();
        assert_eq!(insert.display(), "INSERT INTO [dbo].[item] DEFAULT VALUES");
        assert!(
            plan(
                &target,
                &RowChange::Update {
                    key: vec!["7".to_owned()],
                    cells: vec![set(0, Some("8"))]
                }
            )
            .is_err()
        );
        assert!(
            plan(
                &target,
                &RowChange::Update {
                    key: vec!["7".to_owned()],
                    cells: vec![set(2, Some("xyz"))]
                }
            )
            .is_err()
        );
    }

    #[test]
    fn a_new_row_finds_its_identity() {
        let target = editable(&["id", "name"]);
        let detail = Detail::read(&target);
        let insert = RowChange::Insert {
            cells: vec![set(1, Some("a"))],
        };
        assert_eq!(located(&target, &detail, &insert), Some(vec![None]));
        assert!(matches!(
            target_without_key(),
            EditCheck::ReadOnly { reason } if reason.contains("no primary key")
        ));
    }

    fn target_without_key() -> EditCheck {
        target(
            "dbo",
            "t",
            &["a".to_owned()],
            &[row(&["a", "int", "1", "", "0", "0", "0", "0"])],
        )
    }

    #[test]
    fn many_parameters_show_in_the_right_places() {
        let planned = Planned {
            sql: "SELECT @P1, @P10".to_owned(),
            values: (1..=10)
                .map(|index| Bound {
                    param: Param::Text(None),
                    shown: format!("v{index}"),
                })
                .collect(),
        };
        assert_eq!(planned.display(), "SELECT v1, v10");
    }
}

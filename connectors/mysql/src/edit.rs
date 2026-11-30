//! Changes of the rows of a MySQL result in the grid.
//!
//! MySQL has no `RETURNING`. Thus the commit reads each changed row back with its
//! key, in the same transaction. A table of an engine without transactions, for
//! example MyISAM, gets a commit that runs the changes one by one.

use crate::catalog::{self, quote};
use crate::session::MysqlSession;
use crate::value::{self, ResultColumn};
use crate::worker::Stopper;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Params, Value};
use serde_json::json;
use std::sync::Arc;
use tabloxide_core::sql::{Dialect, table_source_in};
use tabloxide_core::{
    CellChange, EditCheck, EditOutcome, EditTarget, QueryError, QueryErrorKind, Row, RowChange,
};

/// The storage engines with transactions.
const TRANSACTIONAL_ENGINES: [&str; 5] = ["innodb", "ndbcluster", "ndb", "rocksdb", "tokudb"];

const TABLE_QUERY: &str = "SELECT ENGINE, TABLE_TYPE FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?";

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
    /// A `BIT` column: the grid shows `b'101'`.
    Bits,
}

impl Write {
    fn code(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Hex => "hex",
            Self::Bits => "bits",
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "hex" => Self::Hex,
            "bits" => Self::Bits,
            _ => Self::Text,
        }
    }
}

/// The data of the commit in [`EditTarget::detail`].
struct Detail {
    /// The write form of each result column.
    writes: Vec<Write>,
    /// The position of the `AUTO_INCREMENT` key column, if the key has one.
    auto_key: Option<u32>,
}

impl Detail {
    fn text(&self) -> String {
        json!({
            "writes": self.writes.iter().map(|write| write.code()).collect::<Vec<_>>(),
            "auto_key": self.auto_key,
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
        let auto_key = value["auto_key"]
            .as_u64()
            .and_then(|position| u32::try_from(position).ok());
        Self { writes, auto_key }
    }
}

/// The write form of a column type of `information_schema`.
fn write_of(data_type: &str) -> Option<Write> {
    let lower = data_type.to_ascii_lowercase();
    let base = lower.split(['(', ' ']).next().unwrap_or_default();
    match base {
        "bit" => Some(Write::Bits),
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => {
            Some(Write::Hex)
        }
        // The text of a geometry or a vector does not give the same value back.
        "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
        | "multipolygon" | "geometrycollection" | "geomcollection" | "vector" => None,
        _ => Some(Write::Text),
    }
}

/// Makes the target from the rows of the columns query and the table query.
fn target(
    schema: &str,
    table: &str,
    result_columns: &[String],
    column_rows: &[Row],
    table_row: Option<&Row>,
) -> EditCheck {
    let read_only = |reason: String| EditCheck::ReadOnly { reason };
    let Some(table_row) = table_row else {
        return read_only(format!(
            "The table {table} is not in the database {schema}."
        ));
    };
    if table_row.get(1).cloned().flatten().as_deref() != Some("BASE TABLE") {
        return read_only("The rows of a view cannot change in the grid.".to_owned());
    }
    let engine = table_row.first().cloned().flatten().unwrap_or_default();
    let is_atomic = TRANSACTIONAL_ENGINES.contains(&engine.to_ascii_lowercase().as_str());
    let cell = |row: &Row, index: usize| row.get(index).cloned().flatten().unwrap_or_default();
    let mut columns = Vec::with_capacity(result_columns.len());
    let mut writes = Vec::with_capacity(result_columns.len());
    let mut fixed = Vec::new();
    let mut auto_name = None;
    let mut key_names = Vec::new();
    for row in column_rows {
        if cell(row, 4) == "PRI" {
            key_names.push(cell(row, 0));
        }
        if cell(row, 5).to_ascii_lowercase().contains("auto_increment") {
            auto_name = Some(cell(row, 0));
        }
    }
    for (index, name) in result_columns.iter().enumerate() {
        // MySQL compares column names without case.
        let Some(row) = column_rows
            .iter()
            .find(|row| cell(row, 0).eq_ignore_ascii_case(name))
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
        let extra = cell(row, 5).to_ascii_lowercase();
        match write_of(&cell(row, 1)) {
            Some(write) => writes.push(write),
            None => {
                writes.push(Write::Text);
                fixed.push(position);
            }
        }
        if extra.contains("generated") {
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
        if fixed.contains(&position) {
            return read_only(format!(
                "The grid cannot write the type of the primary key column {name}."
            ));
        }
        key.push(position);
    }
    let auto_key = auto_name.and_then(|name| {
        key.iter()
            .copied()
            .find(|position| columns[*position as usize] == name)
    });
    let detail = Detail { writes, auto_key };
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
            is_atomic,
            detail: detail.text(),
        },
    }
}

/// Tells if the grid can change the rows of the result of `statement`.
pub async fn check(session: &MysqlSession, statement: &str, columns: &[String]) -> EditCheck {
    let read_only = |reason: String| EditCheck::ReadOnly { reason };
    let source = match table_source_in(statement, Dialect::Mysql) {
        Ok(source) => source,
        Err(issue) => return read_only(issue.message().to_owned()),
    };
    let schema = match source.schema {
        Some(schema) => schema.text,
        None => match session.rows("SELECT DATABASE()", Vec::new()).await {
            Ok(rows) => match rows
                .into_iter()
                .next()
                .and_then(|row| row.into_iter().next().flatten())
            {
                Some(name) => name,
                None => {
                    return read_only(
                        "The connection has no database. Name the database of the table."
                            .to_owned(),
                    );
                }
            },
            Err(error) => {
                return read_only(format!("The database is not known: {}", error.message));
            }
        },
    };
    let names = vec![schema.clone(), source.table.text.clone()];
    let tables = match session.rows(TABLE_QUERY, names.clone()).await {
        Ok(rows) => rows,
        Err(error) => return read_only(format!("The table is not known: {}", error.message)),
    };
    let column_rows = match session.rows(catalog::COLUMNS_QUERY, names).await {
        Ok(rows) => rows,
        Err(error) => {
            return read_only(format!(
                "The columns of the table are not known: {}",
                error.message
            ));
        }
    };
    target(
        &schema,
        &source.table.text,
        columns,
        &column_rows,
        tables.first(),
    )
}

/// One value of a statement: a parameter and its text for the user.
#[derive(Debug, Clone, PartialEq)]
struct Bound {
    param: Value,
    shown: String,
}

/// A string literal for the user. The display does not run.
fn string_literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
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

fn bit_number(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if let Some(digits) = trimmed
        .strip_prefix("b'")
        .or_else(|| trimmed.strip_prefix("B'"))
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return u64::from_str_radix(digits, 2).ok();
    }
    trimmed.parse().ok()
}

/// The parameter of a cell value.
fn bound(value: Option<&str>, write: Write, column: &str) -> Result<Bound, QueryError> {
    let Some(text) = value else {
        return Ok(Bound {
            param: Value::NULL,
            shown: "NULL".to_owned(),
        });
    };
    match write {
        Write::Text => Ok(Bound {
            param: Value::Bytes(text.as_bytes().to_vec()),
            shown: string_literal(text),
        }),
        Write::Hex => match hex_bytes(text) {
            Some(bytes) => Ok(Bound {
                shown: value::hex(&bytes),
                param: Value::Bytes(bytes),
            }),
            None => Ok(Bound {
                param: Value::Bytes(text.as_bytes().to_vec()),
                shown: string_literal(text),
            }),
        },
        Write::Bits => bit_number(text)
            .map(|number| Bound {
                param: Value::UInt(number),
                shown: format!("b'{number:b}'"),
            })
            .ok_or_else(|| {
                change_error(format!(
                    "The value of the column {column} must be bits, for example b'101', or a number."
                ))
            }),
    }
}

/// A statement of one change with its parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    sql: String,
    values: Vec<Bound>,
}

impl Planned {
    /// The statement with the values in it, for the user.
    #[must_use]
    pub fn display(&self) -> String {
        let mut shown = String::new();
        let mut values = self.values.iter();
        for (index, part) in self.sql.split('?').enumerate() {
            if index > 0 {
                shown.push_str(values.next().map_or("?", |value| value.shown.as_str()));
            }
            shown.push_str(part);
        }
        shown
    }

    fn params(&self) -> Params {
        if self.values.is_empty() {
            Params::Empty
        } else {
            Params::Positional(
                self.values
                    .iter()
                    .map(|value| value.param.clone())
                    .collect(),
            )
        }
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

/// The condition of the key, and its values.
fn key_condition(
    target: &EditTarget,
    detail: &Detail,
    key: &[String],
) -> Result<(String, Vec<Bound>), QueryError> {
    if key.len() != target.key.len() {
        return Err(invalid("A change has the wrong number of key values."));
    }
    let mut parts = Vec::new();
    let mut values = Vec::new();
    for (position, value) in target.key.iter().zip(key) {
        let name = column_name(target, *position)?;
        parts.push(format!("{} = ?", quote(name)));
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
                sets.push(format!("{} = ?", quote(name)));
                values.push(bound(
                    cell.value.as_deref(),
                    write_at(&detail, cell.column),
                    name,
                )?);
            }
            let (condition, key_values) = key_condition(target, &detail, key)?;
            values.extend(key_values);
            Ok(Planned {
                sql: format!("UPDATE {table} SET {} WHERE {condition}", sets.join(", ")),
                values,
            })
        }
        RowChange::Delete { key } => {
            let (condition, values) = key_condition(target, &detail, key)?;
            Ok(Planned {
                sql: format!("DELETE FROM {table} WHERE {condition}"),
                values,
            })
        }
        RowChange::Insert { cells } => {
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
            let marks = vec!["?"; names.len()].join(", ");
            Ok(Planned {
                sql: format!(
                    "INSERT INTO {table} ({}) VALUES ({marks})",
                    names.join(", ")
                ),
                values,
            })
        }
    }
}

/// How the commit finds a row after its change.
enum Locate {
    /// The key values after the change.
    Key(Vec<String>),
    /// The `AUTO_INCREMENT` value of the insert, and the other key values.
    LastInsert(Vec<Option<String>>),
    /// The key of a new row is not known.
    Unknown,
}

/// The key of the row after a change.
fn located(target: &EditTarget, detail: &Detail, change: &RowChange) -> Locate {
    match change {
        RowChange::Update { key, cells } => {
            let mut values = key.clone();
            for (slot, position) in values.iter_mut().zip(&target.key) {
                if let Some(cell) = cells.iter().find(|cell| cell.column == *position) {
                    match &cell.value {
                        Some(value) => *slot = value.clone(),
                        None => return Locate::Unknown,
                    }
                }
            }
            Locate::Key(values)
        }
        RowChange::Delete { .. } => Locate::Unknown,
        RowChange::Insert { cells } => {
            let given: Vec<Option<String>> = target
                .key
                .iter()
                .map(|position| {
                    cells
                        .iter()
                        .find(|cell| cell.column == *position)
                        .and_then(|cell| cell.value.clone())
                })
                .collect();
            if given.iter().all(Option::is_some) {
                return Locate::Key(given.into_iter().flatten().collect());
            }
            let auto_missing = target
                .key
                .iter()
                .zip(&given)
                .all(|(position, value)| value.is_some() || detail.auto_key == Some(*position));
            if auto_missing && detail.auto_key.is_some() {
                Locate::LastInsert(given)
            } else {
                Locate::Unknown
            }
        }
    }
}

/// The row of the new cells, for a new row whose key is not known.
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

/// Reads one row with its key in the text protocol, in the forms of the grid.
async fn read_back(
    conn: &mut Conn,
    target: &EditTarget,
    detail: &Detail,
    locate: &Locate,
) -> Result<Option<Row>, mysql_async::Error> {
    let mut conditions = Vec::new();
    let mut variables: Vec<Value> = Vec::new();
    for (index, position) in target.key.iter().enumerate() {
        let name = quote(&target.columns[*position as usize]);
        let value = match locate {
            Locate::Key(values) => values.get(index).cloned(),
            Locate::LastInsert(values) => values.get(index).cloned().flatten(),
            Locate::Unknown => return Ok(None),
        };
        match value {
            Some(text) => {
                let write = write_at(detail, *position);
                let param = bound(Some(&text), write, &name)
                    .map(|bound| bound.param)
                    .unwrap_or(Value::Bytes(text.into_bytes()));
                conditions.push(format!("{name} = @tabloxide_key{index}"));
                variables.push(param);
            }
            None => conditions.push(format!("{name} = LAST_INSERT_ID()")),
        }
    }
    if !variables.is_empty() {
        let names: Vec<String> = (0..variables.len())
            .map(|index| format!("@tabloxide_key{index} = ?"))
            .collect();
        // The variables keep the parameters. The read uses the text protocol, as the
        // grid does, thus the row has the same text as the grid.
        conn.exec_drop(
            format!("SET {}", names.join(", ")),
            Params::Positional(variables),
        )
        .await?;
    }
    let select = format!(
        "SELECT {} FROM {} WHERE {}",
        target
            .columns
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(", "),
        table_name(target),
        conditions.join(" AND ")
    );
    let mut result = conn.query_iter(select).await?;
    let columns: Vec<ResultColumn> = result
        .columns_ref()
        .iter()
        .map(value::result_column)
        .collect();
    let mut rows = Vec::new();
    while let Some(row) = result.next().await? {
        rows.push(value::row_text(row, &columns));
    }
    result.drop_result().await?;
    Ok((rows.len() == 1).then(|| rows.remove(0)))
}

/// Why a commit stopped.
struct Failure {
    change: Option<usize>,
    error: Box<QueryError>,
}

/// Runs one change and reads its row back.
async fn apply_one(
    conn: &mut Conn,
    stopper: &Stopper,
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
    conn.exec_drop(planned.sql.as_str(), planned.params())
        .await
        .map_err(|error| failed(stopper.query_error(&error, &planned.sql)))?;
    if conn.affected_rows() != 1 {
        return Err(failed(change_error(
            "The row is not in the table any more. Another session changed or deleted it. \
             Run the statement again to read the current rows.",
        )));
    }
    if let RowChange::Delete { .. } = change {
        return Ok(None);
    }
    let locate = located(target, detail, change);
    let row = read_back(conn, target, detail, &locate)
        .await
        .map_err(|error| failed(stopper.query_error(&error, "SELECT")))?;
    Ok(Some(row.unwrap_or_else(|| match change {
        RowChange::Insert { cells } => row_of_cells(target, cells),
        _ => Row::new(),
    })))
}

/// The job of a commit. In a transaction, a failure undoes each change.
async fn commit_job(
    conn: &mut Conn,
    stopper: Arc<Stopper>,
    target: EditTarget,
    changes: Vec<RowChange>,
) -> EditOutcome {
    let detail = Detail::read(&target);
    let fail = |failure: Failure, committed: Vec<Option<Row>>| EditOutcome::Failed {
        change: failure.change.and_then(|index| u32::try_from(index).ok()),
        error: *failure.error,
        committed,
    };
    if target.is_atomic
        && let Err(error) = conn.query_drop("START TRANSACTION").await
    {
        return fail(
            Failure {
                change: None,
                error: Box::new(stopper.query_error(&error, "START TRANSACTION")),
            },
            Vec::new(),
        );
    }
    let mut rows = Vec::with_capacity(changes.len());
    for (index, change) in changes.iter().enumerate() {
        match apply_one(conn, &stopper, &target, &detail, change, index).await {
            Ok(row) => rows.push(row),
            Err(failure) => {
                if target.is_atomic {
                    let _ = conn.query_drop("ROLLBACK").await;
                    return fail(failure, Vec::new());
                }
                return fail(failure, rows);
            }
        }
    }
    if target.is_atomic
        && let Err(error) = conn.query_drop("COMMIT").await
    {
        let _ = conn.query_drop("ROLLBACK").await;
        return fail(
            Failure {
                change: None,
                error: Box::new(stopper.query_error(&error, "COMMIT")),
            },
            Vec::new(),
        );
    }
    EditOutcome::Committed { rows }
}

/// Commits the changes.
pub async fn commit(
    session: &MysqlSession,
    target: &EditTarget,
    changes: &[RowChange],
) -> EditOutcome {
    let (target, changes) = (target.clone(), changes.to_vec());
    let outcome = session
        .with_conn(move |conn, stopper| {
            Box::pin(async move { Ok(commit_job(conn, stopper, target, changes).await) })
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

    fn columns() -> Vec<Row> {
        vec![
            row(&["id", "int unsigned", "NO", "", "PRI", "auto_increment"]),
            row(&["Name", "varchar(20)", "YES", "", "", ""]),
            row(&["data", "varbinary(4)", "YES", "", "", ""]),
            row(&["flags", "bit(3)", "YES", "", "", ""]),
            row(&["shape", "point", "YES", "", "", ""]),
            row(&["total", "int", "YES", "", "", "VIRTUAL GENERATED"]),
        ]
    }

    fn editable(result: &[&str]) -> EditTarget {
        let names: Vec<String> = result.iter().map(|name| (*name).to_owned()).collect();
        match target(
            "shop",
            "item",
            &names,
            &columns(),
            Some(&row(&["InnoDB", "BASE TABLE"])),
        ) {
            EditCheck::Editable { target } => target,
            EditCheck::ReadOnly { reason } => panic!("{reason}"),
        }
    }

    #[test]
    fn the_target_finds_the_key_and_the_columns_that_cannot_change() {
        let target = editable(&["id", "name", "data", "flags", "shape", "total"]);

        assert_eq!(target.columns[1], "Name");
        assert_eq!(target.key, [0]);
        assert_eq!(target.read_only, [4, 5]);
        assert!(target.is_atomic);
        let detail = Detail::read(&target);
        assert_eq!(detail.auto_key, Some(0));
        assert_eq!(detail.writes[2], Write::Hex);
        assert_eq!(detail.writes[3], Write::Bits);
    }

    #[test]
    fn views_tables_without_a_key_and_myisam() {
        let names = vec!["id".to_owned()];
        let view = target("shop", "v", &names, &columns(), Some(&row(&["", "VIEW"])));
        assert!(matches!(view, EditCheck::ReadOnly { .. }));
        let no_key = target(
            "shop",
            "t",
            &names,
            &[row(&["id", "int", "NO", "", "", ""])],
            Some(&row(&["InnoDB", "BASE TABLE"])),
        );
        assert!(
            matches!(no_key, EditCheck::ReadOnly { reason } if reason.contains("no primary key"))
        );
        let myisam = target(
            "shop",
            "item",
            &names,
            &columns(),
            Some(&row(&["MyISAM", "BASE TABLE"])),
        );
        assert!(matches!(myisam, EditCheck::Editable { target } if !target.is_atomic));
        let missing_key = target(
            "shop",
            "item",
            &["name".to_owned()],
            &columns(),
            Some(&row(&["InnoDB", "BASE TABLE"])),
        );
        assert!(
            matches!(missing_key, EditCheck::ReadOnly { reason } if reason.contains("primary key column id"))
        );
    }

    fn set(column: u32, value: Option<&str>) -> CellChange {
        CellChange {
            column,
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn statements_have_parameters_and_a_display_with_literals() {
        let target = editable(&["id", "name", "data", "flags"]);
        let update = plan(
            &target,
            &RowChange::Update {
                key: vec!["7".to_owned()],
                cells: vec![
                    set(1, Some("it's \\ x")),
                    set(2, Some("0xBEEF")),
                    set(3, Some("b'101'")),
                ],
            },
        )
        .unwrap();
        assert_eq!(
            update.display(),
            "UPDATE `shop`.`item` SET `Name` = 'it''s \\\\ x', `data` = 0xBEEF, `flags` = b'101' WHERE `id` = '7'"
        );
        assert_eq!(update.values[1].param, Value::Bytes(vec![0xBE, 0xEF]));
        assert_eq!(update.values[2].param, Value::UInt(5));

        let insert = plan(
            &target,
            &RowChange::Insert {
                cells: vec![set(1, None)],
            },
        )
        .unwrap();
        assert_eq!(
            insert.display(),
            "INSERT INTO `shop`.`item` (`Name`) VALUES (NULL)"
        );
        let empty = plan(&target, &RowChange::Insert { cells: Vec::new() }).unwrap();
        assert_eq!(empty.display(), "INSERT INTO `shop`.`item` () VALUES ()");
        let delete = plan(
            &target,
            &RowChange::Delete {
                key: vec!["7".to_owned()],
            },
        )
        .unwrap();
        assert_eq!(
            delete.display(),
            "DELETE FROM `shop`.`item` WHERE `id` = '7'"
        );
        assert!(
            plan(
                &target,
                &RowChange::Update {
                    key: vec!["7".to_owned()],
                    cells: vec![set(3, Some("x"))]
                }
            )
            .is_err()
        );
    }

    #[test]
    fn a_new_row_without_its_key_uses_the_auto_increment_value() {
        let target = editable(&["id", "name"]);
        let detail = Detail::read(&target);
        let insert = RowChange::Insert {
            cells: vec![set(1, Some("a"))],
        };
        assert!(matches!(
            located(&target, &detail, &insert),
            Locate::LastInsert(_)
        ));
        let with_key = RowChange::Insert {
            cells: vec![set(0, Some("9"))],
        };
        assert!(
            matches!(located(&target, &detail, &with_key), Locate::Key(values) if values == ["9"])
        );
        let new_key = RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![set(0, Some("2"))],
        };
        assert!(
            matches!(located(&target, &detail, &new_key), Locate::Key(values) if values == ["2"])
        );
    }
}

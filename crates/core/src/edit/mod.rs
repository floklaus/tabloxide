//! Changes of the rows of a result in the grid: the check that finds the table and
//! its primary key, the statements of the changes, and the commit in one transaction.

mod commit;
mod statements;

pub use commit::{apply_edits, check_edit};
pub use statements::{edit_statements, target_for};

use crate::{QueryError, Row};
use serde::{Deserialize, Serialize};

/// The SQL rules of a built-in engine that can change rows in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "kebab-case")]
pub enum EditDialect {
    Postgres,
    Duckdb,
}

/// The table of an editable result and the position of its key in the result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct EditTarget {
    /// The schema and the table as the database stores their names. For an
    /// engine without tables, the names of its containers, for example the
    /// database and the collection of MongoDB.
    pub schema: String,
    pub table: String,
    /// The name of the table column of each result column, in the sequence of the result.
    pub columns: Vec<String>,
    /// The positions of the result columns of the primary key.
    pub key: Vec<u32>,
    /// The positions of the result columns that cannot change, because their text
    /// in the grid does not give the same value back.
    pub read_only: Vec<u32>,
    /// What the grid can do with the rows of the result.
    pub can_update: bool,
    pub can_delete: bool,
    pub can_insert: bool,
    /// `true` if a commit is one transaction. Else the changes run one by one and
    /// stop at the first failure, and the changes before it stay.
    pub is_atomic: bool,
    /// Data of the engine for its own commit, for example the label of a Neo4j
    /// node. The UI does not read it.
    pub detail: String,
}

/// Tells if the grid can change the rows of a result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum EditCheck {
    Editable {
        target: EditTarget,
    },
    /// The rows cannot change. `reason` is the cause for the user.
    ReadOnly {
        reason: String,
    },
}

impl EditCheck {
    pub(crate) fn read_only(reason: impl Into<String>) -> Self {
        Self::ReadOnly {
            reason: reason.into(),
        }
    }
}

/// The new value of one cell. `None` is NULL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CellChange {
    /// The position of the column in the result.
    pub column: u32,
    pub value: Option<String>,
}

/// A change of one row. `key` has the values of the key columns before the change,
/// in the sequence of [`EditTarget::key`]. A new row has only the cells that the
/// user set. The other columns get their default values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum RowChange {
    Update {
        key: Vec<String>,
        cells: Vec<CellChange>,
    },
    Delete {
        key: Vec<String>,
    },
    Insert {
        cells: Vec<CellChange>,
    },
}

/// The result of a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum EditOutcome {
    /// The transaction is committed. `rows` has the row after the change for each
    /// update and each insert, in the sequence of the result columns, and `null`
    /// for each delete.
    Committed { rows: Vec<Option<Row>> },
    /// The commit failed. `change` is the position of the change that failed, or
    /// `null` if the transaction failed. In a commit that is not one transaction,
    /// `committed` has the rows of the changes before `change`, as `rows` of
    /// `Committed` has them. These changes stay in the database. In a transaction,
    /// `committed` is empty.
    Failed {
        change: Option<u32>,
        error: QueryError,
        committed: Vec<Option<Row>>,
    },
}

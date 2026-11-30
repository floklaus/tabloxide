//! The SQL dialects that the lexer knows.

/// A dialect of SQL. Each dialect has its own quotes, comments, and statement ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Dialect {
    /// PostgreSQL, DuckDB, and InfluxDB 3: dollar quotes and `E''` strings.
    #[default]
    Standard,
    /// MySQL and MariaDB: backticks, `#` comments, backslash escapes, and `DELIMITER`.
    Mysql,
    /// Microsoft SQL Server (T-SQL): `[ ]` names and `GO` lines.
    SqlServer,
    /// Oracle Database: `q'[ ]'` strings, PL/SQL blocks, and `/` lines.
    Oracle,
}

//! SQL text functions that do not need a database: the lexer, the statement splitter,
//! the statement classifier, and the position conversions.

mod classify;
mod lexer;
mod source;
mod splitter;
mod text;

pub use classify::{
    Risk, can_contain_password, classify_risk, first_keyword, has_word, is_pageable,
};
pub use source::{SourceIssue, SqlName, TableSource, table_source};
pub use splitter::{Span, span_at, split_statements, statement_at};
pub use text::{Location, byte_to_utf16, char_to_byte, locate, utf16_to_byte};

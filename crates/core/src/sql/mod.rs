//! SQL text functions that do not need a database: the lexer, the statement splitter,
//! the statement classifier, and the position conversions.

mod classify;
mod dialect;
mod lexer;
mod source;
mod splitter;
mod text;

pub use classify::{
    Risk, can_contain_password, can_contain_password_in, classify_risk, classify_risk_in,
    first_keyword, first_keyword_in, has_word, has_word_in, is_pageable, is_pageable_in,
};
pub use dialect::Dialect;
pub use source::{SourceIssue, SqlName, TableSource, table_source, table_source_in};
pub use splitter::{Span, span_at, split_statements, split_statements_in, statement_at};
pub use text::{Location, byte_to_utf16, char_to_byte, locate, utf16_to_byte};

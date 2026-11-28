//! The Cypher language of graph databases such as Neo4j: the lexer, the statement
//! splitter, and the risk check.
//!
//! The check reads the tokens of a statement. It does not parse Cypher, and it does
//! not know what a procedure does.

mod classify;
mod lexer;
mod split;

pub use classify::{can_contain_password, classify_risk, is_pageable};
pub use split::split_statements;

//! Tells if the grid can change the nodes of a result. Section 13.4 of
//! `docs/Connector Design.md`.
//!
//! The grid changes the rows of a statement of this form only:
//!
//! ```text
//! MATCH (v:Label) [WHERE …] RETURN item, … [ORDER BY …] [SKIP …] [LIMIT …]
//! ```
//!
//! An item is the node `v`, a property `v.name`, or `elementId(v)`, each with an
//! optional `AS` name. Each row is then one node. Its element id is the key.

use crate::catalog::NODES;
use tabloxide_core::{EditCheck, EditTarget};

/// The column of the whole node: its JSON.
pub const NODE: &str = "node";
/// The column of `elementId(v)`.
pub const ID: &str = "id";
/// The prefix of the column of a property. The property name follows it.
pub const PROPERTY: &str = "property:";

/// The words that start a clause. A statement with one of them at its top level
/// after MATCH does more than read one node pattern.
const CLAUSES: [&str; 17] = [
    "MATCH", "OPTIONAL", "WITH", "UNWIND", "CALL", "CREATE", "MERGE", "SET", "DELETE", "DETACH",
    "REMOVE", "FOREACH", "UNION", "RETURN", "USE", "LOAD", "FINISH",
];

/// The words that end the items of RETURN.
const AFTER_ITEMS: [&str; 4] = ["ORDER", "SKIP", "OFFSET", "LIMIT"];

#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// A name or a keyword, as the statement writes it.
    Word(String),
    /// A name in backticks, without the backticks.
    Quoted(String),
    /// A string, a number, or a parameter. The check does not need its value.
    Value,
    Symbol(char),
}

impl Token {
    fn is_word(&self, word: &str) -> bool {
        matches!(self, Self::Word(text) if text.eq_ignore_ascii_case(word))
    }

    /// The name of a word or of a name in backticks.
    fn name(&self) -> Option<&str> {
        match self {
            Self::Word(text) | Self::Quoted(text) => Some(text),
            _ => None,
        }
    }
}

/// Splits a statement into tokens. `None` if a string, a name, or a comment does
/// not end.
fn tokens(statement: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = statement.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while let Some(&char) = chars.get(index) {
        let next = chars.get(index + 1).copied();
        if char.is_whitespace() {
            index += 1;
        } else if char == '/' && next == Some('/') {
            while chars.get(index).is_some_and(|char| *char != '\n') {
                index += 1;
            }
        } else if char == '/' && next == Some('*') {
            let end = (index + 2..chars.len().saturating_sub(1))
                .find(|at| chars[*at] == '*' && chars[*at + 1] == '/')?;
            index = end + 2;
        } else if char == '\'' || char == '"' {
            index = string_end(&chars, index)?;
            found.push(Token::Value);
        } else if char == '`' {
            let (name, end) = quoted_name(&chars, index)?;
            found.push(Token::Quoted(name));
            index = end;
        } else if char.is_alphabetic() || char == '_' {
            let start = index;
            while chars
                .get(index)
                .is_some_and(|char| char.is_alphanumeric() || *char == '_')
            {
                index += 1;
            }
            found.push(Token::Word(chars[start..index].iter().collect()));
        } else if char.is_ascii_digit() || char == '$' {
            index += 1;
            while chars
                .get(index)
                .is_some_and(|char| char.is_alphanumeric() || *char == '_' || *char == '.')
            {
                index += 1;
            }
            found.push(Token::Value);
        } else {
            found.push(Token::Symbol(char));
            index += 1;
        }
    }
    Some(found)
}

/// The position after the string that starts at `start`.
fn string_end(chars: &[char], start: usize) -> Option<usize> {
    let quote = chars[start];
    let mut index = start + 1;
    loop {
        match chars.get(index)? {
            '\\' => index += 2,
            char if *char == quote => return Some(index + 1),
            _ => index += 1,
        }
    }
}

/// The name in the backticks that start at `start`, and the position after it. Two
/// backticks are one backtick of the name.
fn quoted_name(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut index = start + 1;
    loop {
        match chars.get(index)? {
            '`' if chars.get(index + 1) == Some(&'`') => {
                name.push('`');
                index += 2;
            }
            '`' => return Some((name, index + 1)),
            char => {
                name.push(*char);
                index += 1;
            }
        }
    }
}

/// The parts of the tokens at the top level, split at `separator`.
fn split_top(tokens: &[Token], separator: char) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Symbol('(' | '[' | '{') => depth += 1,
            Token::Symbol(')' | ']' | '}') => depth -= 1,
            Token::Symbol(char) if *char == separator && depth == 0 => {
                parts.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts
}

/// The position of the first top-level token that is one of `words`.
fn find_top(tokens: &[Token], words: &[&str]) -> Option<usize> {
    let mut depth = 0_i32;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Symbol('(' | '[' | '{') => depth += 1,
            Token::Symbol(')' | ']' | '}') => depth -= 1,
            _ if depth == 0 && words.iter().any(|word| token.is_word(word)) => {
                return Some(index);
            }
            _ => {}
        }
    }
    None
}

/// The position of the first top-level clause word. `WITH` after `STARTS` or `ENDS`
/// is an operator, not a clause.
fn find_clause(tokens: &[Token]) -> Option<usize> {
    let mut start = 0;
    while let Some(found) = find_top(&tokens[start..], &CLAUSES) {
        let at = start + found;
        let is_operator = tokens[at].is_word("WITH")
            && at > 0
            && (tokens[at - 1].is_word("STARTS") || tokens[at - 1].is_word("ENDS"));
        if !is_operator {
            return Some(at);
        }
        start = at + 1;
    }
    None
}

/// The node pattern `(v:Label:…)` or `(v:Label {…})`: the variable and the labels.
/// Returns the tokens after the pattern.
fn node_pattern(tokens: &[Token]) -> Result<(String, Vec<String>, &[Token]), &'static str> {
    const ONE_NODE: &str = "The MATCH clause must have one node pattern, for example (v:Person).";
    let [Token::Symbol('('), rest @ ..] = tokens else {
        return Err(ONE_NODE);
    };
    let Some(Token::Word(variable)) = rest.first() else {
        return Err("The node pattern needs a variable, for example (v:Person).");
    };
    let mut labels = Vec::new();
    let mut index = 1;
    while rest.get(index) == Some(&Token::Symbol(':')) {
        let label = rest.get(index + 1).and_then(Token::name).ok_or(ONE_NODE)?;
        labels.push(label.to_owned());
        index += 2;
    }
    if rest.get(index) == Some(&Token::Symbol('{')) {
        let close = rest[index..]
            .iter()
            .position(|token| *token == Token::Symbol('}'))
            .ok_or(ONE_NODE)?;
        index += close + 1;
    }
    if rest.get(index) != Some(&Token::Symbol(')')) {
        return Err(ONE_NODE);
    }
    Ok((variable.clone(), labels, &rest[index + 1..]))
}

/// The column of one RETURN item, or `None` if the item is something else.
fn item_column(item: &[Token], variable: &str) -> Option<String> {
    let item = match item {
        [expression @ .., as_word, alias] if as_word.is_word("AS") && alias.name().is_some() => {
            expression
        }
        other => other,
    };
    let is_variable = |token: &Token| matches!(token, Token::Word(name) if name == variable);
    match item {
        [single] if is_variable(single) => Some(NODE.to_owned()),
        [single, Token::Symbol('.'), property] if is_variable(single) => {
            Some(format!("{PROPERTY}{}", property.name()?))
        }
        [function, Token::Symbol('('), single, Token::Symbol(')')]
            if function.is_word("elementId") && is_variable(single) =>
        {
            Some(ID.to_owned())
        }
        _ => None,
    }
}

fn read_only(reason: &str) -> EditCheck {
    EditCheck::ReadOnly {
        reason: reason.to_owned(),
    }
}

/// Reads the statement. Returns the labels of the pattern and the column of each
/// RETURN item, or the cause for the user.
fn analyze(statement: &str) -> Result<(Vec<String>, Vec<String>), &'static str> {
    const FORM: &str = "Only the result of MATCH (v:Label) … RETURN v can change.";
    let statement = statement.trim().trim_end_matches(';');
    let tokens = tokens(statement).ok_or(FORM)?;
    let [first, rest @ ..] = tokens.as_slice() else {
        return Err(FORM);
    };
    if !first.is_word("MATCH") {
        return Err(FORM);
    }
    let (variable, labels, rest) = node_pattern(rest)?;
    let return_at = find_top(rest, &["RETURN"]).ok_or(FORM)?;
    let (before, after) = (&rest[..return_at], &rest[return_at + 1..]);
    const CLAUSE: &str =
        "The statement can have only WHERE, ORDER BY, SKIP, and LIMIT after MATCH.";
    if before.first().is_some_and(|token| !token.is_word("WHERE")) {
        return Err(if find_clause(&before[..1]).is_some() {
            CLAUSE
        } else {
            "The MATCH clause must have one node pattern, for example (v:Person)."
        });
    }
    if find_clause(before.get(1..).unwrap_or_default()).is_some() || find_clause(after).is_some() {
        return Err(CLAUSE);
    }
    if after.first().is_some_and(|token| token.is_word("DISTINCT")) {
        return Err("A result of RETURN DISTINCT cannot change.");
    }
    let items = &after[..find_top(after, &AFTER_ITEMS).unwrap_or(after.len())];
    let columns = split_top(items, ',')
        .into_iter()
        .map(|item| item_column(item, &variable))
        .collect::<Option<Vec<_>>>()
        .ok_or("The RETURN items can be only the node, its properties, and elementId() of it.")?;
    if columns.iter().any(|column| column.contains('\\'))
        || labels.iter().any(|label| label.contains('\\'))
    {
        return Err("The grid cannot change a label or a property with a backslash in its name.");
    }
    Ok((labels, columns))
}

/// Tells if the grid can change the nodes of the result of `statement`. `names` are
/// the column names of the result.
#[must_use]
pub fn check(statement: &str, names: &[String]) -> EditCheck {
    let (labels, columns) = match analyze(statement) {
        Ok(found) => found,
        Err(reason) => return read_only(reason),
    };
    if columns.len() != names.len() {
        return read_only("Only the result of MATCH (v:Label) … RETURN v can change.");
    }
    let position = |index: usize| u32::try_from(index).unwrap_or(u32::MAX);
    let Some(key) = columns
        .iter()
        .position(|column| column == NODE)
        .or_else(|| columns.iter().position(|column| column == ID))
    else {
        return read_only("The result needs the node or elementId() of it to find each node.");
    };
    let read_only_columns = columns
        .iter()
        .enumerate()
        .filter(|(_, column)| *column == ID)
        .map(|(index, _)| position(index))
        .collect();
    EditCheck::Editable {
        target: EditTarget {
            schema: NODES.to_owned(),
            table: labels.join(":"),
            columns,
            key: vec![position(key)],
            read_only: read_only_columns,
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: true,
            detail: serde_json::to_string(&labels).unwrap_or_default(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(count: usize) -> Vec<String> {
        (0..count).map(|index| format!("c{index}")).collect()
    }

    fn target(statement: &str, count: usize) -> EditTarget {
        match check(statement, &names(count)) {
            EditCheck::Editable { target } => target,
            EditCheck::ReadOnly { reason } => panic!("read-only: {reason}"),
        }
    }

    fn reason(statement: &str, count: usize) -> String {
        match check(statement, &names(count)) {
            EditCheck::ReadOnly { reason } => reason,
            EditCheck::Editable { .. } => panic!("editable: {statement}"),
        }
    }

    #[test]
    fn the_sample_statement_of_a_label_is_editable() {
        let target = target("MATCH (n:`Person`) RETURN n LIMIT 100", 1);

        assert_eq!(target.schema, "nodes");
        assert_eq!(target.table, "Person");
        assert_eq!(target.columns, ["node"]);
        assert_eq!(target.key, [0]);
        assert!(target.read_only.is_empty());
        assert_eq!(target.detail, r#"["Person"]"#);
        assert!(target.is_atomic && target.can_insert);
    }

    #[test]
    fn properties_and_the_element_id_are_columns() {
        let target = target(
            "match (p:Person:Actor {born: 1964}) where p.name starts with 'K' \
             return elementId(p) as id, p.name, p.`full name` AS full \
             order by p.name skip 2 limit 10;",
            3,
        );

        assert_eq!(target.table, "Person:Actor");
        assert_eq!(
            target.columns,
            ["id", "property:name", "property:full name"]
        );
        assert_eq!(target.key, [0]);
        assert_eq!(target.read_only, [0]);
    }

    #[test]
    fn the_node_is_the_key_before_the_element_id() {
        let target = target("MATCH (v) RETURN elementId(v), v.age, v", 3);

        assert_eq!(target.key, [2]);
        assert_eq!(target.table, "");
        assert_eq!(target.detail, "[]");
    }

    #[test]
    fn a_clause_in_a_string_or_a_comment_does_not_count() {
        target(
            "MATCH (v:Note) // DELETE v\nWHERE v.text = 'SET x; RETURN y' /* MERGE */ RETURN v",
            1,
        );
        target(
            "MATCH (v:Note) WHERE EXISTS { MATCH (v)-->(w) } RETURN v",
            1,
        );
    }

    #[test]
    fn other_statements_are_read_only() {
        assert!(reason("RETURN 1", 1).contains("MATCH (v:Label)"));
        assert!(reason("MATCH (a)-[r]->(b) RETURN a, r, b", 3).contains("one node pattern"));
        assert!(reason("MATCH (a), (b) RETURN a", 1).contains("one node pattern"));
        assert!(reason("MATCH (:Person) RETURN 1", 1).contains("variable"));
        assert!(reason("MATCH (v) WITH v RETURN v", 1).contains("WHERE, ORDER BY"));
        assert!(reason("MATCH (v) SET v.a = 1 RETURN v", 1).contains("WHERE, ORDER BY"));
        assert!(reason("MATCH (v) RETURN v UNION MATCH (v) RETURN v", 1).contains("WHERE"));
        assert!(reason("MATCH (v) RETURN DISTINCT v", 1).contains("DISTINCT"));
        assert!(reason("MATCH (v) RETURN count(v)", 1).contains("RETURN items"));
        assert!(reason("MATCH (v) RETURN v.age * 2", 1).contains("RETURN items"));
        assert!(reason("MATCH (v) RETURN *", 1).contains("RETURN items"));
        assert!(reason("MATCH (v) RETURN v.name", 1).contains("elementId()"));
        assert!(reason("MATCH (v) RETURN v, v.a", 1).contains("MATCH (v:Label)"));
        assert!(reason("MATCH (v:`a\\b`) RETURN v", 1).contains("backslash"));
        assert!(reason("MATCH (v) WHERE v.a = 'open RETURN v", 1).contains("MATCH"));
    }
}

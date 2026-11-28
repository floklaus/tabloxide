//! Classifies Cypher statements: the risk of a statement, if it only reads data, and
//! if it can contain a password.

use super::lexer::{Token, TokenKind, tokenize};
use crate::sql::Risk;

/// The clauses and the commands that change data, the structure, or the server.
const WRITE_WORDS: [&str; 20] = [
    "create",
    "merge",
    "delete",
    "set",
    "remove",
    "drop",
    "foreach",
    "load",
    "insert",
    "alter",
    "rename",
    "grant",
    "deny",
    "revoke",
    "start",
    "stop",
    "terminate",
    "enable",
    "deallocate",
    "reallocate",
];

/// The commands that change the settings of a database, a user, or the server. They
/// count in each part of a statement, for example `SHOW TRANSACTIONS … TERMINATE`.
const ALTER_WORDS: [&str; 9] = [
    "alter",
    "rename",
    "stop",
    "terminate",
    "grant",
    "deny",
    "revoke",
    "deallocate",
    "reallocate",
];

/// The clauses that bind the variables of a pattern.
const PATTERN_CLAUSES: [&str; 4] = ["match", "optional", "merge", "create"];

/// The words that start a clause. They end the list of the targets of DELETE, SET,
/// and REMOVE.
const CLAUSE_WORDS: [&str; 22] = [
    "match", "optional", "merge", "create", "where", "with", "return", "delete", "detach", "set",
    "remove", "unwind", "call", "foreach", "union", "order", "skip", "limit", "yield", "load",
    "use", "on",
];

/// Procedures that only read. The names are in lower case. The application does not
/// know what a different procedure does.
const READ_PROCEDURES: [&str; 22] = [
    "db.labels",
    "db.relationshiptypes",
    "db.propertykeys",
    "db.schema.visualization",
    "db.schema.nodetypeproperties",
    "db.schema.reltypeproperties",
    "db.info",
    "db.ping",
    "db.awaitindex",
    "db.awaitindexes",
    "db.index.fulltext.querynodes",
    "db.index.fulltext.queryrelationships",
    "db.index.vector.querynodes",
    "db.index.vector.queryrelationships",
    "dbms.components",
    "dbms.info",
    "dbms.showcurrentuser",
    "apoc.meta.schema",
    "apoc.meta.data",
    "apoc.meta.stats",
    "apoc.help",
    "apoc.version",
];

/// What the classifier needs from one statement.
struct Reading {
    /// The words that can be keywords, in lower case and in sequence. A label, a
    /// property, a map key, and a part of a procedure name are not in this list.
    words: Vec<String>,
    /// The names of the procedures of `CALL`, in lower case, for example `db.labels`.
    procedures: Vec<String>,
}

impl Reading {
    fn has(&self, word: &str) -> bool {
        self.words.iter().any(|candidate| candidate == word)
    }

    /// `true` if `first` and `second` are next to each other, for example `LOAD CSV`.
    fn has_pair(&self, first: &str, second: &str) -> bool {
        self.words
            .windows(2)
            .any(|pair| pair[0] == first && pair[1] == second)
    }

    fn has_write(&self) -> bool {
        self.words
            .iter()
            .any(|word| WRITE_WORDS.contains(&word.as_str()))
    }

    fn unknown_procedures(&self) -> impl Iterator<Item = &String> {
        self.procedures
            .iter()
            .filter(|name| !READ_PROCEDURES.contains(&name.as_str()))
    }
}

fn text<'a>(statement: &'a str, token: &Token) -> &'a str {
    &statement[token.start..token.end]
}

/// Reads the dotted name that starts at `tokens[start]`, for example `db.labels`.
/// Returns the name in lower case and the index after it.
fn dotted_name(statement: &str, tokens: &[Token], start: usize) -> (String, usize) {
    let mut name = String::new();
    let mut index = start;
    while let Some(token) = tokens.get(index) {
        match token.kind {
            TokenKind::Word => name.push_str(&text(statement, token).to_ascii_lowercase()),
            TokenKind::Quoted => {
                name.push_str(
                    &text(statement, token)
                        .trim_matches('`')
                        .to_ascii_lowercase(),
                );
            }
            _ => break,
        }
        match tokens.get(index + 1) {
            Some(dot) if dot.kind == TokenKind::Dot => {
                name.push('.');
                index += 2;
            }
            _ => {
                index += 1;
                break;
            }
        }
    }
    (name, index)
}

fn read(statement: &str) -> Reading {
    let tokens: Vec<Token> = tokenize(statement)
        .into_iter()
        .filter(|token| token.kind != TokenKind::Comment)
        .collect();
    let mut reading = Reading {
        words: Vec::new(),
        procedures: Vec::new(),
    };
    let kind = |index: usize| tokens.get(index).map(|token| token.kind);
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        let previous = index.checked_sub(1).and_then(kind);
        let is_name = matches!(previous, Some(TokenKind::Colon | TokenKind::Dot))
            || kind(index + 1) == Some(TokenKind::Colon);
        if token.kind == TokenKind::Word && !is_name {
            let word = text(statement, token).to_ascii_lowercase();
            let is_call = word == "call";
            reading.words.push(word);
            // `CALL {` and `CALL (` start a subquery. A name starts a procedure.
            if is_call && matches!(kind(index + 1), Some(TokenKind::Word | TokenKind::Quoted)) {
                let (name, after) = dotted_name(statement, &tokens, index + 1);
                reading.procedures.push(name);
                index = after;
                continue;
            }
        }
        index += 1;
    }
    reading
}

/// The kind of an open bracket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bracket {
    /// The parentheses of a node in a pattern.
    Node,
    /// The brackets of a relationship in a pattern.
    Relationship,
    /// Other parentheses, for example of a function call or of an expression.
    Paren,
    /// A list, or a list comprehension.
    List,
    /// A map, a map projection, or a subquery.
    Brace,
}

/// One path of a pattern: the variables that it binds, and if a condition selects
/// its nodes or relationships.
#[derive(Debug, Default)]
struct Path {
    is_filtered: bool,
}

/// Finds the targets of DELETE, SET, and REMOVE that no condition selects.
///
/// A target is a variable. Its path has a condition if a node or a relationship of
/// the path has properties or an inline WHERE, or if a WHERE refers to a variable of
/// the path. A path of CREATE is new, thus it counts as selected. A target that no
/// path binds, for example the variable of FOREACH or UNWIND, has no condition.
#[derive(Debug, Default)]
struct Scope {
    paths: Vec<Path>,
    /// The path of each variable. The first binding counts.
    bindings: std::collections::HashMap<String, usize>,
    /// The variables that a WHERE refers to.
    filtered_names: Vec<String>,
    delete_targets: Vec<String>,
    update_targets: Vec<String>,
}

impl Scope {
    fn is_selected(&self, name: &str) -> bool {
        self.filtered_names.iter().any(|filtered| filtered == name)
            || self.bindings.get(name).is_some_and(|path| {
                self.paths[*path].is_filtered
                    || self.bindings.iter().any(|(other, other_path)| {
                        other_path == path && self.filtered_names.contains(other)
                    })
            })
    }

    fn has_unselected(&self, targets: &[String]) -> bool {
        targets.iter().any(|target| !self.is_selected(target))
    }
}

/// The name of a variable token: a word, or a name in backticks.
fn variable_name(statement: &str, token: &Token) -> Option<String> {
    match token.kind {
        TokenKind::Word => Some(text(statement, token).to_owned()),
        TokenKind::Quoted if text(statement, token).starts_with('`') => {
            Some(text(statement, token).trim_matches('`').replace("``", "`"))
        }
        _ => None,
    }
}

/// Reads the patterns, the conditions, and the targets of a statement.
#[allow(clippy::too_many_lines)]
fn scope(statement: &str) -> Scope {
    let tokens: Vec<Token> = tokenize(statement)
        .into_iter()
        .filter(|token| token.kind != TokenKind::Comment)
        .collect();
    let mut scope = Scope::default();
    let mut stack: Vec<Bracket> = Vec::new();
    let mut clause = String::new();
    let mut path: Option<usize> = None;
    // The depth and the kind of the target list of DELETE, SET, or REMOVE, and if
    // the next word is a target.
    let mut targets: Option<(usize, bool)> = None;
    let mut expects_target = false;
    let mut where_depth: Option<usize> = None;
    let is_other = |index: usize, value: &str| {
        tokens
            .get(index)
            .is_some_and(|token| token.kind == TokenKind::Other && text(statement, token) == value)
    };
    let new_path = |scope: &mut Scope, clause: &str| {
        scope.paths.push(Path {
            is_filtered: clause == "create",
        });
        scope.paths.len() - 1
    };
    for (index, token) in tokens.iter().enumerate() {
        let previous = index.checked_sub(1).map(|before| &tokens[before]);
        let depth = stack.len();
        let in_pattern_clause = PATTERN_CLAUSES.contains(&clause.as_str());
        match token.kind {
            TokenKind::Word | TokenKind::Quoted => {
                let is_name = matches!(
                    previous.map(|token| token.kind),
                    Some(TokenKind::Colon | TokenKind::Dot)
                ) || tokens.get(index + 1).map(|token| token.kind)
                    == Some(TokenKind::Colon)
                    && !matches!(stack.last(), Some(Bracket::Node | Bracket::Relationship));
                let word = text(statement, token).to_ascii_lowercase();
                let is_keyword = token.kind == TokenKind::Word && !is_name;
                if is_keyword && CLAUSE_WORDS.contains(&word.as_str()) {
                    if depth == 0 || targets.is_some_and(|(at, _)| at == depth) {
                        if depth == 0 {
                            clause.clone_from(&word);
                            path = None;
                            where_depth = (word == "where").then_some(0);
                        }
                        targets = None;
                    }
                    match word.as_str() {
                        "delete" => {
                            targets = Some((depth, true));
                            expects_target = true;
                        }
                        "set" | "remove" => {
                            targets = Some((depth, false));
                            expects_target = true;
                        }
                        "where"
                            if matches!(
                                stack.last(),
                                Some(Bracket::Node | Bracket::Relationship)
                            ) =>
                        {
                            if let Some(path) = path {
                                scope.paths[path].is_filtered = true;
                            }
                        }
                        "where" if depth > 0 => where_depth = where_depth.or(Some(depth)),
                        _ => {}
                    }
                    continue;
                }
                let Some(name) = variable_name(statement, token) else {
                    continue;
                };
                if expects_target && let Some((_, is_delete)) = targets {
                    if is_delete {
                        scope.delete_targets.push(name.clone());
                    } else {
                        scope.update_targets.push(name.clone());
                    }
                    expects_target = false;
                }
                if where_depth.is_some_and(|at| depth >= at) && !is_name {
                    scope.filtered_names.push(name.clone());
                }
                // The variable of a node or a relationship of a pattern.
                let is_first_in_bracket = matches!(
                    previous.map(|token| token.kind),
                    Some(TokenKind::OpenParen | TokenKind::OpenBracket)
                );
                if in_pattern_clause
                    && is_first_in_bracket
                    && matches!(stack.last(), Some(Bracket::Node | Bracket::Relationship))
                {
                    let current = *path.get_or_insert_with(|| new_path(&mut scope, &clause));
                    scope.bindings.entry(name.clone()).or_insert(current);
                }
                // `p = (a)-->(b)` names a path.
                if in_pattern_clause && depth == 0 && is_other(index + 1, "=") {
                    let current = new_path(&mut scope, &clause);
                    path = Some(current);
                    scope.bindings.entry(name.clone()).or_insert(current);
                }
                // `WITH a AS b` gives `b` the path of `a`.
                if word == "as"
                    && let (Some(before), Some(after)) = (previous, tokens.get(index + 1))
                    && let (Some(source), Some(alias)) = (
                        variable_name(statement, before),
                        variable_name(statement, after),
                    )
                    && let Some(source_path) = scope.bindings.get(&source).copied()
                {
                    scope.bindings.entry(alias).or_insert(source_path);
                }
            }
            TokenKind::OpenParen => {
                let is_call = previous.is_some_and(|before| {
                    before.kind == TokenKind::Word && before.end == token.start
                });
                stack.push(if in_pattern_clause && depth == 0 && !is_call {
                    Bracket::Node
                } else {
                    Bracket::Paren
                });
            }
            TokenKind::OpenBracket => {
                let follows_arrow = index
                    .checked_sub(1)
                    .is_some_and(|before| is_other(before, "-") || is_other(before, "<"));
                stack.push(if in_pattern_clause && depth == 0 && follows_arrow {
                    Bracket::Relationship
                } else {
                    Bracket::List
                });
            }
            TokenKind::OpenBrace => {
                if matches!(stack.last(), Some(Bracket::Node | Bracket::Relationship))
                    && let Some(path) = path
                {
                    scope.paths[path].is_filtered = true;
                }
                stack.push(Bracket::Brace);
            }
            TokenKind::CloseParen | TokenKind::CloseBracket | TokenKind::CloseBrace => {
                stack.pop();
                if targets.is_some_and(|(at, _)| at > stack.len()) {
                    targets = None;
                }
                if where_depth.is_some_and(|at| at > stack.len()) {
                    where_depth = None;
                }
            }
            TokenKind::Other if text(statement, token) == "," => {
                if targets.is_some_and(|(at, _)| at == depth) {
                    expects_target = true;
                }
                if in_pattern_clause && depth == 0 {
                    path = None;
                }
            }
            _ => {}
        }
    }
    scope
}

/// The risk of the procedures of a statement.
fn procedure_risk(reading: &Reading) -> Option<Risk> {
    let mut risk = None;
    for name in reading.unknown_procedures() {
        if name.starts_with("apoc.export.") {
            return Some(Risk::WriteFile);
        }
        risk = Some(match risk {
            Some(Risk::LoadFile) => Risk::LoadFile,
            _ if name.starts_with("apoc.load.") || name.starts_with("apoc.import.") => {
                Risk::LoadFile
            }
            _ => Risk::Unchecked,
        });
    }
    risk
}

/// Returns the risk of a destructive statement, or `None` for a different statement.
///
/// The function reads keywords only. It finds a `DELETE` in a subquery or in
/// `FOREACH`, but it does not know what a procedure does. A procedure that the
/// application does not know gives [`Risk::Unchecked`].
#[must_use]
pub fn classify_risk(statement: &str) -> Option<Risk> {
    let reading = read(statement);
    if reading.has("drop") {
        return Some(Risk::Drop);
    }
    if reading
        .words
        .windows(3)
        .any(|words| words == ["create", "or", "replace"])
    {
        return Some(Risk::Overwrite);
    }
    // An administration command at the start: its SET is not a change of nodes.
    let first = reading.words.first().map(String::as_str);
    if first.is_some_and(|word| ALTER_WORDS.contains(&word)) {
        return Some(Risk::Alter);
    }
    let scope = scope(statement);
    if reading.has("delete")
        && (scope.delete_targets.is_empty() || scope.has_unselected(&scope.delete_targets))
    {
        return Some(Risk::DeleteWithoutWhere);
    }
    let changes = reading.has("set") || reading.has("remove");
    if changes && scope.has_unselected(&scope.update_targets) {
        return Some(Risk::UpdateWithoutWhere);
    }
    if reading
        .words
        .iter()
        .any(|word| ALTER_WORDS.contains(&word.as_str()))
    {
        return Some(Risk::Alter);
    }
    if reading.has_pair("load", "csv") {
        return Some(Risk::LoadFile);
    }
    procedure_risk(&reading)
}

/// Returns `true` if the backend can read the result of `statement` in pages and
/// cancel the statement to close the result early.
///
/// This is correct only for a statement that reads data. Thus the function refuses a
/// statement with a clause that changes data, and a procedure that the application
/// does not know.
#[must_use]
pub fn is_pageable(statement: &str) -> bool {
    let reading = read(statement);
    let gives_rows = reading.has("return")
        || reading.words.first().is_some_and(|word| word == "show")
        || !reading.procedures.is_empty();
    gives_rows && !reading.has_write() && reading.unknown_procedures().next().is_none()
}

/// Returns `true` if `statement` can contain a password.
///
/// The query history does not record the text of such a statement. The function finds
/// the keyword `PASSWORD`, for example in `CREATE USER` and `ALTER USER`, and the
/// word in a string.
#[must_use]
pub fn can_contain_password(statement: &str) -> bool {
    tokenize(statement).iter().any(|token| match token.kind {
        TokenKind::Word => text(statement, token).eq_ignore_ascii_case("password"),
        TokenKind::Quoted => text(statement, token)
            .to_ascii_lowercase()
            .contains("password"),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_that_only_reads_has_no_risk() {
        for statement in [
            "MATCH (n) RETURN n LIMIT 25",
            "MATCH (p:Person)-[r:ACTED_IN]->(m:Movie) WHERE m.released > 2000 RETURN p, r, m",
            "SHOW INDEXES",
            "CALL db.labels()",
            "CALL db.schema.nodeTypeProperties() YIELD nodeType RETURN nodeType",
            "EXPLAIN MATCH (n) RETURN count(n)",
            "CREATE (n:Person {name: 'Ann'}) RETURN n",
            "MERGE (n:Person {name: 'Ann'}) ON CREATE SET n.created = timestamp()",
            "MATCH (n:Person {name: 'Ann'}) SET n.age = 31",
            "MATCH (n:Person) WHERE n.name = 'Ann' DETACH DELETE n",
            "",
        ] {
            assert_eq!(classify_risk(statement), None, "{statement}");
        }
    }

    #[test]
    fn a_delete_without_a_condition_deletes_each_match() {
        for statement in [
            "MATCH (n) DETACH DELETE n",
            "match (n:Person) delete n",
            "MATCH ()-[r:KNOWS]->() DELETE r",
            "PROFILE MATCH (n) DETACH DELETE n",
            "MATCH (n) CALL { WITH n DETACH DELETE n } IN TRANSACTIONS OF 1000 ROWS",
            "MATCH (n) CALL (n) { DETACH DELETE n } IN TRANSACTIONS",
            "MATCH (n) WITH collect(n) AS all FOREACH (x IN all | DETACH DELETE x)",
        ] {
            assert_eq!(
                classify_risk(statement),
                Some(Risk::DeleteWithoutWhere),
                "{statement}"
            );
        }
    }

    #[test]
    fn a_map_or_a_condition_on_a_different_node_does_not_select_the_target() {
        let cases = [
            (
                "MATCH (p:Person) SET p.active = false RETURN p {.name, .active}",
                Risk::UpdateWithoutWhere,
            ),
            (
                "MATCH (n) WITH n, n {.*} AS snap DETACH DELETE n RETURN snap",
                Risk::DeleteWithoutWhere,
            ),
            (
                "WITH {batch: 1} AS cfg MATCH (n) DETACH DELETE n",
                Risk::DeleteWithoutWhere,
            ),
            (
                "MATCH (t:Tenant {id: 1}), (n) DETACH DELETE n",
                Risk::DeleteWithoutWhere,
            ),
            (
                "MATCH (a) WHERE a.id = 1 MATCH (n) DETACH DELETE n",
                Risk::DeleteWithoutWhere,
            ),
            (
                "MATCH (n) DETACH DELETE n RETURN [x IN [1, 2] WHERE x > 0]",
                Risk::DeleteWithoutWhere,
            ),
            (
                "MERGE (n:Person) SET n.active = false",
                Risk::UpdateWithoutWhere,
            ),
            (
                "UNWIND [(n:Person) | n] AS p SET p.x = 1",
                Risk::UpdateWithoutWhere,
            ),
            ("MATCH (n) DETACH\u{a0}DELETE n", Risk::DeleteWithoutWhere),
            ("DROP\u{a0}DATABASE x", Risk::Drop),
            (
                "SHOW TRANSACTIONS YIELD transactionId AS t WHERE t <> '' TERMINATE TRANSACTIONS t",
                Risk::Alter,
            ),
        ];
        for (statement, risk) in cases {
            assert_eq!(classify_risk(statement), Some(risk), "{statement}");
        }
    }

    #[test]
    fn a_condition_on_the_path_of_the_target_selects_it() {
        for statement in [
            "MATCH (n)-[:WORKS_FOR]->(t:Tenant {id: 1}) DETACH DELETE n",
            "MATCH (n:Person) WITH n WHERE n.age > 100 DETACH DELETE n",
            "MATCH (n:Person WHERE n.name = 'Ann') SET n.x = 1",
            "MATCH p = (a {id: 1})-[:R]->(b) DELETE p",
            "MATCH (n {id: 1}) WITH n AS m SET m.x = 1",
            "MATCH ()-[r:KNOWS {since: 2020}]->() DELETE r",
            "MERGE (n:Person {name: 'Ann'}) ON MATCH SET n.seen = true",
            "UNWIND $rows AS row MATCH (n {id: row.id}) SET n += row.props",
            "MATCH (`my node` {id: 1}) DELETE `my node`",
        ] {
            assert_eq!(classify_risk(statement), None, "{statement}");
        }
        assert!(!is_pageable("MATCH (n)\u{a0}CREATE (m) RETURN m"));
    }

    #[test]
    fn a_change_of_each_match_without_a_condition_is_a_risk() {
        assert_eq!(
            classify_risk("MATCH (n:Person) SET n.active = false"),
            Some(Risk::UpdateWithoutWhere)
        );
        assert_eq!(
            classify_risk("MATCH (n) REMOVE n:Person"),
            Some(Risk::UpdateWithoutWhere)
        );
        // A new node is not a match.
        assert_eq!(classify_risk("CREATE (n) SET n.name = 'Ann'"), None);
    }

    #[test]
    fn a_name_that_looks_like_a_keyword_is_not_a_keyword() {
        for statement in [
            "MATCH (n:Delete) RETURN n.set, n.remove",
            "MATCH (n)-[:DROP]->(m) RETURN m",
            "RETURN {delete: 1, drop: 2} AS map",
            "MATCH (n) RETURN n.`DETACH DELETE` AS x, 'DROP INDEX' AS y // DELETE",
            "RETURN $delete, $drop",
        ] {
            assert_eq!(classify_risk(statement), None, "{statement}");
            assert!(is_pageable(statement), "{statement}");
        }
    }

    #[test]
    fn a_variable_with_the_name_of_a_keyword_counts_as_the_keyword() {
        // The check does not parse Cypher. Thus it asks for a confirmation that is
        // not necessary. This is the safe direction.
        let statement = "MATCH (delete:Person) RETURN delete";

        assert_eq!(classify_risk(statement), Some(Risk::DeleteWithoutWhere));
        assert!(!is_pageable(statement));
    }

    #[test]
    fn commands_that_remove_or_change_objects_are_risks() {
        let cases = [
            ("DROP INDEX person_name", Risk::Drop),
            ("DROP CONSTRAINT movie_title IF EXISTS", Risk::Drop),
            ("DROP DATABASE movies", Risk::Drop),
            ("drop user ann", Risk::Drop),
            ("CREATE OR REPLACE DATABASE movies", Risk::Overwrite),
            ("ALTER DATABASE movies SET ACCESS READ ONLY", Risk::Alter),
            ("ALTER USER ann SET PASSWORD 's3cret'", Risk::Alter),
            ("STOP DATABASE movies", Risk::Alter),
            ("RENAME ROLE reader TO viewer", Risk::Alter),
            ("GRANT ROLE admin TO ann", Risk::Alter),
            ("REVOKE ROLE admin FROM ann", Risk::Alter),
            ("TERMINATE TRANSACTIONS 'neo4j-transaction-1'", Risk::Alter),
        ];
        for (statement, risk) in cases {
            assert_eq!(classify_risk(statement), Some(risk), "{statement}");
        }
        assert_eq!(
            classify_risk("CREATE INDEX person_name FOR (p:Person) ON (p.name)"),
            None
        );
        assert_eq!(classify_risk("START DATABASE movies"), None);
    }

    #[test]
    fn a_file_read_and_a_procedure_are_risks() {
        let cases = [
            (
                "LOAD CSV WITH HEADERS FROM 'file:///people.csv' AS row CREATE (:Person {name: row.name})",
                Risk::LoadFile,
            ),
            ("CALL apoc.export.csv.all('all.csv', {})", Risk::WriteFile),
            (
                "CALL apoc.load.json('https://example.com/a.json')",
                Risk::LoadFile,
            ),
            (
                "CALL apoc.periodic.iterate('MATCH (n) RETURN n', 'DETACH DELETE n', {})",
                Risk::Unchecked,
            ),
            ("CALL dbms.setConfigValue('a', 'b')", Risk::Unchecked),
            ("CALL `my`.procedure()", Risk::Unchecked),
            (
                "MATCH (n) CALL custom.touch(n) YIELD value RETURN value",
                Risk::Unchecked,
            ),
        ];
        for (statement, risk) in cases {
            assert_eq!(classify_risk(statement), Some(risk), "{statement}");
        }
        // A procedure that only reads, with other letter case.
        assert_eq!(
            classify_risk("call DB.Labels() yield label return label"),
            None
        );
    }

    #[test]
    fn the_most_destructive_risk_of_a_statement_counts() {
        assert_eq!(
            classify_risk("MATCH (n) DETACH DELETE n WITH 1 AS x CALL custom.thing()"),
            Some(Risk::DeleteWithoutWhere)
        );
        assert_eq!(
            classify_risk("CALL apoc.load.json('a') YIELD value CALL apoc.export.csv.all('b', {})"),
            Some(Risk::WriteFile)
        );
    }

    #[test]
    fn only_a_statement_that_reads_can_stay_open_for_pages() {
        for statement in [
            "MATCH (n) RETURN n",
            "  // newest\n match (m:Movie) return m.title order by m.released desc",
            "UNWIND range(1, 10) AS x RETURN x",
            "WITH 1 AS x RETURN x",
            "RETURN 1",
            "SHOW CONSTRAINTS YIELD name, createStatement",
            "CALL db.labels()",
            "USE movies MATCH (n) RETURN n",
            "CYPHER 5 MATCH (n) RETURN n",
            "MATCH (n) WHERE EXISTS { (n)-[:KNOWS]->() } RETURN n",
        ] {
            assert!(is_pageable(statement), "{statement}");
        }
        for statement in [
            "CREATE (n) RETURN n",
            "MATCH (n) SET n.x = 1 RETURN n",
            "MERGE (n:Person {name: 'Ann'}) RETURN n",
            "MATCH (n) DETACH DELETE n",
            "MATCH (n) CALL { WITH n CREATE (:Copy) } RETURN n",
            "CALL custom.thing() YIELD x RETURN x",
            "LOAD CSV FROM 'file:///a.csv' AS row RETURN row",
            "DROP INDEX a",
            "MATCH (n)",
            "",
        ] {
            assert!(!is_pageable(statement), "{statement}");
        }
    }

    #[test]
    fn a_statement_with_a_password_does_not_go_into_the_history() {
        assert!(can_contain_password(
            "CREATE USER ann SET PASSWORD 's3cret'"
        ));
        assert!(can_contain_password(
            "alter current user set password from 'a' to 'b'"
        ));
        assert!(can_contain_password(
            "CALL custom.connect('password=s3cret')"
        ));
        assert!(!can_contain_password(
            "MATCH (u:User) RETURN u.name // password"
        ));
        assert!(!can_contain_password(
            "MATCH (u:User) RETURN u.passwordHint"
        ));
    }
}

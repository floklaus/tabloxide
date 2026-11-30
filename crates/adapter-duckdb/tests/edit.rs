//! Tests of the row changes of the grid against a real DuckDB database.

mod common;

use common::{connect, profile};
use tabloxide_adapter_duckdb::DuckDbAdapter;
use tabloxide_core::{
    CellChange, EditCheck, EditDialect, EditOutcome, EditTarget, MEMORY_DATABASE, Outcome,
    QueryLanguage, QuerySession, Row, RowChange, RunLimits, RunTarget,
};

const DIALECT: EditDialect = EditDialect::Duckdb;

const LIMITS: RunLimits = RunLimits {
    page_rows: 100,
    buffered_rows: 1000,
};

const TABLE: &str = "CREATE TABLE item (\
    id INTEGER PRIMARY KEY, name VARCHAR, price DECIMAL(10, 2), weight DOUBLE, \
    made DATE, seen TIMESTAMP, active BOOLEAN, tags VARCHAR[]);\
    INSERT INTO item VALUES \
    (1, 'lamp', 19.90, 1.25, '2024-02-29', '2024-03-01 10:00:00', true, ['a', 'b']), \
    (2, 'desk', 120.00, 30.5, NULL, NULL, false, NULL), \
    (3, 'it''s', 1.00, 0.1, '2020-01-01', '2020-01-01 00:00:00.5', NULL, []);";

async fn session() -> QuerySession {
    let adapter = DuckDbAdapter::default();
    let session = connect(
        &adapter,
        &profile(MEMORY_DATABASE),
        std::path::Path::new("."),
    )
    .await;
    let session = QuerySession::new(session, QueryLanguage::Sql);
    let report = session.run(TABLE, RunTarget::All, LIMITS).await;
    assert!(
        report
            .statements
            .iter()
            .all(|statement| !matches!(statement.outcome, Outcome::Failed { .. })),
        "{report:?}"
    );
    session
}

async fn rows(session: &QuerySession, sql: &str) -> (Vec<String>, Vec<Row>) {
    let report = session.run(sql, RunTarget::All, LIMITS).await;
    match &report.statements[0].outcome {
        Outcome::Rows { columns, rows, .. } => (
            columns.iter().map(|column| column.name.clone()).collect(),
            rows.clone(),
        ),
        other => panic!("{other:?}"),
    }
}

async fn target(session: &QuerySession, sql: &str) -> EditTarget {
    let (columns, _) = rows(session, sql).await;
    match session.check_edit(DIALECT, sql, &columns).await {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    }
}

fn text(value: &str) -> Option<String> {
    Some(value.to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_check_finds_the_table_and_its_key() {
    let session = session().await;

    let target = target(&session, "SELECT name, id FROM item ORDER BY id").await;

    assert_eq!(target.schema, "main");
    assert_eq!(target.table, "item");
    assert_eq!(target.columns, ["name", "id"]);
    assert_eq!(target.key, [1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_without_a_key_is_read_only() {
    let session = session().await;
    session
        .run(
            "CREATE TABLE plain AS SELECT 1 AS a",
            RunTarget::All,
            LIMITS,
        )
        .await;

    let check = session
        .check_edit(DIALECT, "SELECT * FROM plain", &["a".to_owned()])
        .await;

    assert!(
        matches!(&check, EditCheck::ReadOnly { reason } if reason.contains("no primary key")),
        "{check:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_and_deletes_commit_and_give_the_new_rows() {
    let session = session().await;
    let target = target(&session, "SELECT * FROM item").await;
    let changes = [
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![
                CellChange {
                    column: 1,
                    value: text("O'Brien lamp"),
                },
                CellChange {
                    column: 2,
                    value: text("21.5"),
                },
                CellChange {
                    column: 4,
                    value: None,
                },
            ],
        },
        RowChange::Delete {
            key: vec!["2".to_owned()],
        },
    ];

    let outcome = session.apply_edits(&target, &changes).await;

    let EditOutcome::Committed { rows: changed } = outcome else {
        panic!("{outcome:?}");
    };
    let new_row = changed[0].clone().unwrap();
    assert_eq!(new_row[1], text("O'Brien lamp"));
    assert_eq!(new_row[2], text("21.50"));
    assert_eq!(new_row[4], None);
    assert_eq!(changed[1], None);
    let (_, after) = rows(&session, "SELECT id, name FROM item ORDER BY id").await;
    assert_eq!(
        after,
        [
            vec![text("1"), text("O'Brien lamp")],
            vec![text("3"), text("it's")]
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn each_value_goes_back_in_its_own_text_form() {
    let session = session().await;
    let target = target(&session, "SELECT * FROM item ORDER BY id").await;
    let (_, before) = rows(&session, "SELECT * FROM item ORDER BY id").await;
    // Each cell gets the text that the grid shows. The rows must not change.
    let changes: Vec<RowChange> = before
        .iter()
        .map(|row| RowChange::Update {
            key: vec![row[0].clone().unwrap()],
            cells: (1..row.len())
                .map(|column| CellChange {
                    column: u32::try_from(column).unwrap(),
                    value: row[column].clone(),
                })
                .collect(),
        })
        .collect();

    let outcome = session.apply_edits(&target, &changes).await;

    assert!(
        matches!(outcome, EditOutcome::Committed { .. }),
        "{outcome:?}"
    );
    let (_, after) = rows(&session, "SELECT * FROM item ORDER BY id").await;
    assert_eq!(after, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_row_rolls_back_each_change() {
    let session = session().await;
    let target = target(&session, "SELECT * FROM item").await;
    let changes = [
        RowChange::Delete {
            key: vec!["1".to_owned()],
        },
        RowChange::Update {
            key: vec!["99".to_owned()],
            cells: vec![CellChange {
                column: 1,
                value: text("ghost"),
            }],
        },
    ];

    let outcome = session.apply_edits(&target, &changes).await;

    assert!(
        matches!(
            outcome,
            EditOutcome::Failed {
                change: Some(1),
                ..
            }
        ),
        "{outcome:?}"
    );
    let (_, after) = rows(&session, "SELECT count(*) FROM item").await;
    assert_eq!(after, [vec![text("3")]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_of_the_wrong_type_fails_and_changes_nothing() {
    let session = session().await;
    let target = target(&session, "SELECT * FROM item").await;
    let change = RowChange::Update {
        key: vec!["1".to_owned()],
        cells: vec![CellChange {
            column: 3,
            value: text("heavy"),
        }],
    };

    let outcome = session.apply_edits(&target, &[change]).await;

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
    let (_, after) = rows(&session, "SELECT weight FROM item WHERE id = 1").await;
    assert_eq!(after, [vec![text("1.25")]]);
    // The session works after the rollback.
    let (_, count) = rows(&session, "SELECT count(*) FROM item").await;
    assert_eq!(count, [vec![text("3")]]);
}

async fn run_ok(session: &QuerySession, sql: &str) {
    let report = session.run(sql, RunTarget::All, LIMITS).await;
    assert!(
        report
            .statements
            .iter()
            .all(|statement| !matches!(statement.outcome, Outcome::Failed { .. })),
        "{report:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_transaction_stops_the_commit_and_stays_usable() {
    let session = session().await;
    let target = target(&session, "SELECT * FROM item").await;
    run_ok(
        &session,
        "BEGIN; UPDATE item SET name = 'mine' WHERE id = 1",
    )
    .await;

    let outcome = session
        .apply_edits(
            &target,
            &[RowChange::Delete {
                key: vec!["2".to_owned()],
            }],
        )
        .await;

    assert!(
        matches!(&outcome, EditOutcome::Failed { change: None, error } if error.message.contains("open transaction")),
        "{outcome:?}"
    );
    // The transaction of the user is not aborted. Its COMMIT keeps its change.
    run_ok(&session, "COMMIT").await;
    let (_, after) = rows(&session, "SELECT name FROM item WHERE id = 1").await;
    assert_eq!(after, [vec![text("mine")]]);
    let (_, count) = rows(&session, "SELECT count(*) FROM item").await;
    assert_eq!(count, [vec![text("3")]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temporary_table_with_the_name_of_a_table_is_read_only() {
    let session = session().await;
    run_ok(
        &session,
        "CREATE TEMP TABLE item AS SELECT * FROM main.item",
    )
    .await;

    let check = session
        .check_edit(DIALECT, "SELECT * FROM item", &["id".to_owned()])
        .await;

    assert!(
        matches!(&check, EditCheck::ReadOnly { reason } if reason.contains("temporary")),
        "{check:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn names_match_without_regard_to_case() {
    let session = session().await;
    run_ok(
        &session,
        "CREATE TABLE \"Users\" (\"Id\" INTEGER PRIMARY KEY, data BLOB)",
    )
    .await;
    run_ok(
        &session,
        "INSERT INTO \"Users\" VALUES (1, '\\x01\\xFF'::BLOB)",
    )
    .await;

    let target = target(&session, "SELECT * FROM users").await;

    assert_eq!(target.table, "Users");
    assert_eq!(target.columns, ["Id", "data"]);
    // A BLOB shows as hexadecimal text. That text does not give the same value back.
    assert_eq!(target.read_only, [1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_row_gets_its_defaults_and_comes_back_as_stored() {
    let session = session().await;
    run_ok(
        &session,
        "CREATE SEQUENCE note_id START 10; \
         CREATE TABLE note (id INTEGER PRIMARY KEY DEFAULT nextval('note_id'), body VARCHAR DEFAULT 'empty', done BOOLEAN DEFAULT false)",
    )
    .await;
    let target = target(&session, "SELECT * FROM note").await;
    let changes = [
        RowChange::Insert {
            cells: vec![CellChange {
                column: 1,
                value: text("it's new"),
            }],
        },
        RowChange::Insert { cells: vec![] },
    ];

    let outcome = session.apply_edits(&target, &changes).await;

    let EditOutcome::Committed { rows: new_rows } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        new_rows[0],
        Some(vec![text("10"), text("it's new"), text("false")])
    );
    assert_eq!(
        new_rows[1],
        Some(vec![text("11"), text("empty"), text("false")])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_new_row_rolls_back_the_other_changes() {
    let session = session().await;
    let target = target(&session, "SELECT * FROM item").await;
    // The key of `item` has no default. A new row without it fails.
    let changes = [
        RowChange::Delete {
            key: vec!["1".to_owned()],
        },
        RowChange::Insert {
            cells: vec![CellChange {
                column: 1,
                value: text("chair"),
            }],
        },
    ];

    let outcome = session.apply_edits(&target, &changes).await;

    assert!(
        matches!(
            outcome,
            EditOutcome::Failed {
                change: Some(1),
                ..
            }
        ),
        "{outcome:?}"
    );
    let (_, count) = rows(&session, "SELECT count(*) FROM item").await;
    assert_eq!(count, [vec![text("3")]]);
}

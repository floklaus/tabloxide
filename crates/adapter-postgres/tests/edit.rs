//! Tests of the row changes of the grid against a real PostgreSQL server.

mod common;

use common::{PASSWORD, start_server};
use tabloxide_adapter_postgres::PostgresAdapter;
use tabloxide_core::{
    CellChange, ConnectionProfile, DbAdapter, EditCheck, EditDialect, EditOutcome, EditTarget,
    Outcome, QueryLanguage, QuerySession, Row, RowChange, RunLimits, RunTarget, Secret,
};

const DIALECT: EditDialect = EditDialect::Postgres;

const LIMITS: RunLimits = RunLimits {
    page_rows: 100,
    buffered_rows: 1000,
};

const TABLES: &str = "CREATE SCHEMA shop;\
    CREATE TABLE shop.item (\
    id serial PRIMARY KEY, name text, price numeric(10, 2), weight float8, made date, \
    seen timestamptz, active boolean, data jsonb, raw json, sizes int[], ref uuid, blob bytea);\
    INSERT INTO shop.item (name, price, weight, made, seen, active, data, raw, sizes, ref, blob) VALUES \
    ('lamp', 19.90, 0.1, '2024-02-29', '2024-03-01 10:00:00.123456+02', true, \
     '{\"a\": [1, 2]}', '{ \"b\" : 1 }', '{1,2}', 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '\\x00ff'), \
    ('desk', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL), \
    ('it''s \\ \"odd\"', 1, 1e-300, '0001-01-01 BC', 'infinity', false, '[]', '[]', '{}', NULL, '\\x');\
    CREATE TABLE public.line (order_id int, line int, qty int, PRIMARY KEY (order_id, line));\
    INSERT INTO public.line VALUES (1, 1, 5), (1, 2, 6);";

async fn open(profile: &ConnectionProfile) -> QuerySession {
    let session = PostgresAdapter
        .connect(
            profile,
            Some(&Secret::new(PASSWORD)),
            std::path::Path::new("."),
        )
        .await
        .expect("the session must open");
    QuerySession::new(session, QueryLanguage::Sql)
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
#[ignore = "needs Docker"]
async fn row_changes_on_postgresql() {
    let (_container, profile) = start_server(false).await;
    let session = open(&profile).await;
    run_ok(&session, TABLES).await;

    // The check finds the schema of a table without a schema name, and a key of two columns.
    let line = target(&session, "SELECT qty, line, order_id FROM line").await;
    assert_eq!(line.schema, "public");
    assert_eq!(line.key, [2, 1]);

    // Each value goes back in its own text form, and the rows do not change.
    let select = "SELECT * FROM shop.item ORDER BY id";
    let item = target(&session, select).await;
    let (_, before) = rows(&session, select).await;
    let same: Vec<RowChange> = before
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
    let outcome = session.apply_edits(&item, &same).await;
    assert!(
        matches!(outcome, EditOutcome::Committed { .. }),
        "{outcome:?}"
    );
    let (_, after) = rows(&session, select).await;
    assert_eq!(after, before);

    // An update gives the row as the server writes it. A delete removes its row.
    let changes = [
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![
                CellChange {
                    column: 2,
                    value: text("21.5"),
                },
                CellChange {
                    column: 7,
                    value: text("{\"c\":true}"),
                },
                CellChange {
                    column: 1,
                    value: None,
                },
            ],
        },
        RowChange::Delete {
            key: vec!["2".to_owned()],
        },
    ];
    let EditOutcome::Committed { rows: changed } = session.apply_edits(&item, &changes).await
    else {
        panic!("the commit must succeed");
    };
    let new_row = changed[0].clone().unwrap();
    assert_eq!(new_row[1], None);
    assert_eq!(new_row[2], text("21.50"));
    assert_eq!(new_row[7], text("{\"c\": true}"));
    let (_, ids) = rows(&session, "SELECT id FROM shop.item ORDER BY id").await;
    assert_eq!(ids, [vec![text("1")], vec![text("3")]]);

    // A wrong value fails, and the change before it does not stay.
    let failing = [
        RowChange::Delete {
            key: vec!["1".to_owned()],
        },
        RowChange::Update {
            key: vec!["3".to_owned()],
            cells: vec![CellChange {
                column: 3,
                value: text("heavy"),
            }],
        },
    ];
    let outcome = session.apply_edits(&item, &failing).await;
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
    let (_, ids) = rows(&session, "SELECT id FROM shop.item ORDER BY id").await;
    assert_eq!(ids, [vec![text("1")], vec![text("3")]]);

    // An open transaction of the tab stops the commit and stays open.
    run_ok(&session, "BEGIN; UPDATE line SET qty = 50 WHERE line = 1").await;
    let delete = [RowChange::Delete {
        key: vec!["1".to_owned(), "2".to_owned()],
    }];
    let outcome = session.apply_edits(&line, &delete).await;
    assert!(
        matches!(&outcome, EditOutcome::Failed { change: None, error } if error.message.contains("open transaction")),
        "{outcome:?}"
    );
    let (_, qty) = rows(&session, "SELECT qty FROM line WHERE line = 1").await;
    assert_eq!(qty, [vec![text("50")]]);
    run_ok(&session, "ROLLBACK").await;
    let (_, count) = rows(&session, "SELECT count(*) FROM line").await;
    assert_eq!(count, [vec![text("2")]]);

    // A new row gets the defaults of the other columns, and the serial key.
    let new_rows = [
        RowChange::Insert {
            cells: vec![
                CellChange {
                    column: 1,
                    value: text("shelf"),
                },
                CellChange {
                    column: 7,
                    value: text("{\"x\":1}"),
                },
            ],
        },
        RowChange::Insert { cells: vec![] },
    ];
    let EditOutcome::Committed { rows: added } = session.apply_edits(&item, &new_rows).await else {
        panic!("the new rows must commit");
    };
    let first = added[0].clone().unwrap();
    assert_eq!(first[0], text("4"));
    assert_eq!(first[1], text("shelf"));
    assert_eq!(first[7], text("{\"x\": 1}"));
    assert_eq!(added[1].clone().unwrap()[0], text("5"));

    // A read-only connection refuses the change.
    let read_only = open(&ConnectionProfile {
        read_only: true,
        ..profile.clone()
    })
    .await;
    let outcome = read_only.apply_edits(&line, &delete).await;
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
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn row_changes_are_safe_on_postgresql() {
    let (_container, profile) = start_server(false).await;
    let session = open(&profile).await;
    run_ok(&session, TABLES).await;
    let select = "SELECT * FROM shop.item ORDER BY id";
    let item = target(&session, select).await;

    // With standard_conforming_strings off, a backslash cannot end the literal.
    run_ok(&session, "SET standard_conforming_strings = off").await;
    let attack = "x\\'; DELETE FROM shop.item; --";
    let change = RowChange::Update {
        key: vec!["1".to_owned()],
        cells: vec![CellChange {
            column: 1,
            value: text(attack),
        }],
    };
    let outcome = session.apply_edits(&item, &[change]).await;
    assert!(
        matches!(outcome, EditOutcome::Committed { .. }),
        "{outcome:?}"
    );
    let (_, stored) = rows(
        &session,
        "SELECT name, (SELECT count(*) FROM shop.item) FROM shop.item WHERE id = 1",
    )
    .await;
    assert_eq!(stored, [vec![text(attack), text("3")]]);
    run_ok(&session, "SET standard_conforming_strings = on").await;

    // Without the warning of BEGIN, the check still finds the open transaction.
    run_ok(
        &session,
        "SET client_min_messages = error; BEGIN; UPDATE shop.item SET weight = 5 WHERE id = 2",
    )
    .await;
    let delete = [RowChange::Delete {
        key: vec!["3".to_owned()],
    }];
    let outcome = session.apply_edits(&item, &delete).await;
    assert!(
        matches!(&outcome, EditOutcome::Failed { change: None, error } if error.message.contains("open transaction")),
        "{outcome:?}"
    );
    run_ok(&session, "COMMIT").await;
    let (_, weight) = rows(
        &session,
        "SELECT weight, (SELECT count(*) FROM shop.item) FROM shop.item WHERE id = 2",
    )
    .await;
    assert_eq!(weight, [vec![text("5"), text("3")]]);

    // A temporary table hides the table of the search path. The grid refuses it.
    run_ok(
        &session,
        "CREATE TEMP TABLE line (order_id int, line int, qty int, PRIMARY KEY (order_id, line))",
    )
    .await;
    let check = session
        .check_edit(
            DIALECT,
            "SELECT * FROM line",
            &["order_id".to_owned(), "line".to_owned(), "qty".to_owned()],
        )
        .await;
    assert!(
        matches!(&check, EditCheck::ReadOnly { reason } if reason.contains("temporary")),
        "{check:?}"
    );
    // With its schema, the table of the search path stays editable.
    let public = target(&session, "SELECT * FROM public.line").await;
    assert_eq!(public.schema, "public");
}
